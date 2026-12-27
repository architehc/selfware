//! Top-level harness runner: ties together dataset loading, llama-server
//! lifecycle, selfware subprocess invocation, patch capture, trial aggregation,
//! and `patches.json` collation.

use std::collections::{BTreeMap, HashMap};
use std::path::{Path, PathBuf};
use std::time::{Duration, Instant};

use anyhow::{bail, Context, Result};
use chrono::Utc;
use serde::{Deserialize, Serialize};
use serde_json::json;

use super::catalog::{quant_catalog, QuantSpec};
use super::dataset::{load_instances, Instance};
use super::harness::{capture_patch, clone_instance, run_selfware, LlamaServer, LlamaServerOpts};
use super::manifest::{
    write_json_atomic, SwebenchProOptsSnapshot, SweepManifest, TrialManifest, TrialState,
};
use super::trace::{RunTrace, TraceEvent};
use crate::config::PromptProfile;
use crate::safety::process_env::SanitizedEnvExt;

/// Caller-supplied configuration for `run_swebench_pro`.
///
/// All fields are required so the CLI layer is the single source of defaults.
#[derive(Clone, Debug)]
pub struct SwebenchProOpts {
    pub quants: Vec<String>,
    /// When non-empty, overrides `instances` and pins the run to specific IDs.
    pub instance_ids: Vec<String>,
    pub instances: usize,
    pub scenario_timeout: Duration,
    pub ctx: u32,
    pub parallel: u32,
    /// Reserved for future llama-server `--concurrency` tuning; today the only
    /// effect is that we surface it in `plan.json` for traceability.
    pub concurrency: u32,
    pub trials: u32,
    pub candidates: u32,
    pub output: PathBuf,
    pub selfware_bin: PathBuf,
    pub skip_existing: bool,
    pub llama_opts: LlamaServerOpts,
    /// When set, use this already-running OpenAI-compatible endpoint instead of
    /// booting a llama-server per quant (skips spawn/teardown).
    pub endpoint: Option<String>,
    /// When set, load the dataset from this local JSONL file instead of pulling
    /// it from HuggingFace.
    pub instances_jsonl: Option<PathBuf>,
    pub prompt_mode: String,    // "diagnostic" or "official"
    pub prompt_profile: String, // "default" or "swebench_pro"
    pub official_eval: bool,    // run Docker eval after patches
    pub official_eval_script: PathBuf,
    pub official_eval_raw_sample_path: PathBuf,
    pub official_eval_scripts_dir: PathBuf,
    pub official_eval_dockerhub_username: String,
    pub official_eval_num_workers: u32,
    pub official_eval_use_local_docker: bool,
    pub official_eval_redo: bool,
    pub official_eval_block_network: bool,
    /// Resume from an existing manifest.json in the output directory.
    pub resume: bool,
    /// Re-run trials that are already Evaluated (requires --resume or auto-detect).
    pub force_rerun: bool,
}

fn is_false(b: &bool) -> bool {
    !b
}

fn is_zero(n: &u32) -> bool {
    *n == 0
}

fn ensure_verified_dir(dir: &Path) -> Result<()> {
    crate::session::checkpoint::validate_no_symlink_dir_and_ancestors(dir)
        .with_context(|| format!("validating directory {}", dir.display()))?;
    std::fs::create_dir_all(dir).with_context(|| format!("creating {}", dir.display()))?;
    crate::session::checkpoint::validate_no_symlink_dir_and_ancestors(dir)
        .with_context(|| format!("re-validating directory {}", dir.display()))?;
    Ok(())
}

fn write_file_atomic_checked(path: &Path, bytes: &[u8]) -> Result<()> {
    let parent = path
        .parent()
        .filter(|p| !p.as_os_str().is_empty())
        .unwrap_or_else(|| Path::new("."));
    crate::session::checkpoint::validate_no_symlink_dir_and_ancestors(parent)
        .with_context(|| format!("validating parent directory for {}", path.display()))?;
    crate::session::checkpoint::write_bytes_atomically(path, bytes, 0o644)
        .with_context(|| format!("atomically writing {}", path.display()))?;
    crate::session::checkpoint::validate_no_symlink_dir_and_ancestors(parent)
        .with_context(|| format!("re-validating parent directory for {}", path.display()))?;
    Ok(())
}

fn reject_non_regular_pred_if_present(pred_path: &Path) -> Result<bool> {
    match std::fs::symlink_metadata(pred_path) {
        Ok(meta) => {
            if meta.file_type().is_symlink() || !meta.file_type().is_file() {
                bail!(
                    "refusing symlink or non-regular pred path: {}",
                    pred_path.display()
                );
            }
            Ok(true)
        }
        Err(e) if e.kind() == std::io::ErrorKind::NotFound => Ok(false),
        Err(e) => Err(e).with_context(|| format!("inspecting {}", pred_path.display())),
    }
}

fn ensure_empty_pred_checked(pred_path: &Path) -> Result<()> {
    if !reject_non_regular_pred_if_present(pred_path)? {
        write_file_atomic_checked(pred_path, b"")?;
    }
    Ok(())
}

/// Remove a pre-existing official evaluation output file before spawning the
/// evaluator so a script that exits 0 without writing fresh output cannot
/// silently reuse stale results from an earlier run. Fails closed if `path`
/// is a directory or cannot be removed.
fn purge_stale_eval_output_file(path: &Path) -> Result<()> {
    match std::fs::symlink_metadata(path) {
        Ok(meta) => {
            if meta.file_type().is_dir() {
                bail!(
                    "refusing to run official eval with directory at output path: {}",
                    path.display()
                );
            }
            std::fs::remove_file(path).with_context(|| {
                format!(
                    "removing stale official eval output file before invocation: {}",
                    path.display()
                )
            })?;
            Ok(())
        }
        Err(e) if e.kind() == std::io::ErrorKind::NotFound => Ok(()),
        Err(e) => Err(e).with_context(|| {
            format!(
                "inspecting official eval output path before invocation: {}",
                path.display()
            )
        }),
    }
}

/// Recursively remove a stale directory subtree inside `eval_dir` (such as
/// `{instance}/workspace`) without ever following symlinks. Any symlink encountered
/// inside the stale eval output hierarchy fails closed.
fn purge_stale_eval_subtree_no_symlinks(dir_path: &Path) -> Result<()> {
    match std::fs::symlink_metadata(dir_path) {
        Ok(meta) => {
            if meta.file_type().is_symlink() {
                bail!(
                    "refusing symlink inside official eval output directory: {}",
                    dir_path.display()
                );
            }
            if !meta.file_type().is_dir() {
                bail!(
                    "expected directory at official eval workspace path: {}",
                    dir_path.display()
                );
            }
        }
        Err(e) if e.kind() == std::io::ErrorKind::NotFound => return Ok(()),
        Err(e) => {
            return Err(e).with_context(|| format!("inspecting {}", dir_path.display()));
        }
    }

    let entries = std::fs::read_dir(dir_path)
        .with_context(|| format!("reading stale eval directory {}", dir_path.display()))?;
    for entry_res in entries {
        let entry = entry_res.with_context(|| format!("iterating {}", dir_path.display()))?;
        let child_path = entry.path();
        let meta = std::fs::symlink_metadata(&child_path)
            .with_context(|| format!("inspecting {}", child_path.display()))?;
        if meta.file_type().is_symlink() {
            bail!(
                "refusing symlink inside official eval output directory: {}",
                child_path.display()
            );
        }
        if meta.file_type().is_dir() {
            purge_stale_eval_subtree_no_symlinks(&child_path)?;
        } else {
            std::fs::remove_file(&child_path).with_context(|| {
                format!(
                    "removing stale official eval workspace artifact: {}",
                    child_path.display()
                )
            })?;
        }
    }

    std::fs::remove_dir(dir_path).with_context(|| {
        format!(
            "removing stale official eval workspace directory: {}",
            dir_path.display()
        )
    })?;
    Ok(())
}

/// Recursively purge all pre-existing `{instance}/workspace/**`, `output.json`, and
/// `*_output.json` artifacts inside an instance eval directory without following symlinks.
fn purge_outputs_in_instance_dir_recursive(dir_path: &Path, is_instance_root: bool) -> Result<()> {
    if is_instance_root {
        purge_stale_eval_subtree_no_symlinks(&dir_path.join("workspace"))?;
    }

    let entries = std::fs::read_dir(dir_path)
        .with_context(|| format!("reading instance eval output dir {}", dir_path.display()))?;
    for entry_res in entries {
        let entry = entry_res.with_context(|| format!("iterating {}", dir_path.display()))?;
        let child_path = entry.path();
        let name = entry.file_name();
        let name_str = name.to_string_lossy();
        let is_output_json = name_str == "output.json" || name_str.ends_with("_output.json");
        let meta = std::fs::symlink_metadata(&child_path)
            .with_context(|| format!("inspecting {}", child_path.display()))?;
        if meta.file_type().is_symlink() {
            bail!(
                "refusing symlink inside official eval output directory: {}",
                child_path.display()
            );
        }
        if is_output_json {
            purge_stale_eval_output_file(&child_path)?;
        } else if meta.file_type().is_dir() {
            purge_outputs_in_instance_dir_recursive(&child_path, false)?;
        }
    }
    Ok(())
}

/// Purge `eval_results.json`, `{instance}/workspace/**` (including
/// `{instance}/workspace/output.json`), `{instance}/output.json`, and every
/// pre-existing `{instance}/{prefix}_output.json` / `*_output.json` file under
/// `eval_dir` before spawning the official evaluator so a cached output file from
/// an earlier run can never be reloaded to fabricate `DONE` / exit 0.
fn purge_stale_eval_directory_outputs(
    eval_dir: &Path,
    expected_instances_and_prefixes: &[(String, String)],
) -> Result<()> {
    purge_stale_eval_output_file(&eval_dir.join("eval_results.json"))?;

    for (instance_id, prefix) in expected_instances_and_prefixes {
        let inst_dir = eval_dir.join(instance_id);
        match std::fs::symlink_metadata(&inst_dir) {
            Ok(meta) => {
                if meta.file_type().is_symlink() || !meta.file_type().is_dir() {
                    bail!(
                        "refusing symlink or non-directory instance eval output path: {}",
                        inst_dir.display()
                    );
                }
                purge_stale_eval_output_file(&inst_dir.join(format!("{prefix}_output.json")))?;
                purge_outputs_in_instance_dir_recursive(&inst_dir, true)?;
            }
            Err(e) if e.kind() == std::io::ErrorKind::NotFound => {}
            Err(e) => {
                return Err(e).with_context(|| format!("inspecting {}", inst_dir.display()));
            }
        }
    }

    if let Ok(top_entries) = std::fs::read_dir(eval_dir) {
        for entry_res in top_entries {
            let entry = entry_res
                .with_context(|| format!("iterating eval output dir {}", eval_dir.display()))?;
            let path = entry.path();
            let meta = std::fs::symlink_metadata(&path)
                .with_context(|| format!("inspecting {}", path.display()))?;
            if meta.file_type().is_symlink() {
                bail!(
                    "refusing symlink inside official eval output directory: {}",
                    path.display()
                );
            }
            if meta.file_type().is_dir() {
                purge_outputs_in_instance_dir_recursive(&path, true)?;
            }
        }
    }

    Ok(())
}

/// Verify that the current official-evaluator invocation produced a fresh, non-empty,
/// structurally valid per-instance output file (`{eval_dir}/{instance_id}/{prefix}_output.json`
/// or `{eval_dir}/{instance_id}/workspace/output.json`) after all stale outputs were purged.
///
/// Without this check, an official evaluator run whose container failed to produce any test
/// output can record `false` in `eval_results.json` and exit `0`, tricking the harness into
/// stamping `eval_completed: true` and printing `DONE`.
fn verify_fresh_instance_eval_output(
    eval_dir: &Path,
    instance_id: &str,
    prefix: &str,
) -> Result<PathBuf> {
    let inst_dir = eval_dir.join(instance_id);
    match std::fs::symlink_metadata(&inst_dir) {
        Ok(meta) => {
            if meta.file_type().is_symlink() || !meta.file_type().is_dir() {
                bail!(
                    "instance eval output path is not a regular directory: {}",
                    inst_dir.display()
                );
            }
        }
        Err(e) if e.kind() == std::io::ErrorKind::NotFound => {
            bail!(
                "missing fresh per-instance official eval output directory for '{}': {}",
                instance_id,
                inst_dir.display()
            );
        }
        Err(e) => {
            return Err(e).with_context(|| format!("inspecting {}", inst_dir.display()));
        }
    }

    let prefix_output = inst_dir.join(format!("{prefix}_output.json"));
    let workspace_dir = inst_dir.join("workspace");
    let workspace_output = workspace_dir.join("output.json");

    if let Ok(ws_meta) = std::fs::symlink_metadata(&workspace_dir) {
        if ws_meta.file_type().is_symlink() || !ws_meta.file_type().is_dir() {
            bail!(
                "instance workspace eval path is not a regular directory: {}",
                workspace_dir.display()
            );
        }
    }

    let candidate_path = match std::fs::symlink_metadata(&prefix_output) {
        Ok(meta) => {
            if meta.file_type().is_symlink() || !meta.file_type().is_file() {
                bail!(
                    "per-instance official eval output is not a regular file: {}",
                    prefix_output.display()
                );
            }
            prefix_output
        }
        Err(e) if e.kind() == std::io::ErrorKind::NotFound => {
            match std::fs::symlink_metadata(&workspace_output) {
                Ok(meta) => {
                    if meta.file_type().is_symlink() || !meta.file_type().is_file() {
                        bail!(
                            "workspace official eval output is not a regular file: {}",
                            workspace_output.display()
                        );
                    }
                    workspace_output
                }
                Err(e2) if e2.kind() == std::io::ErrorKind::NotFound => {
                    bail!(
                        "missing fresh per-instance official eval output for '{}' (expected {} or {})",
                        instance_id,
                        prefix_output.display(),
                        workspace_output.display()
                    );
                }
                Err(e2) => {
                    return Err(e2)
                        .with_context(|| format!("inspecting {}", workspace_output.display()));
                }
            }
        }
        Err(e) => {
            return Err(e).with_context(|| format!("inspecting {}", prefix_output.display()));
        }
    };

    let content = std::fs::read_to_string(&candidate_path).with_context(|| {
        format!(
            "reading per-instance official eval output {}",
            candidate_path.display()
        )
    })?;
    if content.trim().is_empty() {
        bail!(
            "per-instance official eval output is empty: {}",
            candidate_path.display()
        );
    }
    let value: serde_json::Value = serde_json::from_str(&content).with_context(|| {
        format!(
            "parsing per-instance official eval output JSON {}",
            candidate_path.display()
        )
    })?;
    validate_official_eval_output_json_value(&value, &candidate_path)?;

    Ok(candidate_path)
}

/// Validate that a per-instance official SWE-bench output JSON document records
/// at least one genuinely evaluated test — rejecting empty `"tests": []` arrays,
/// malformed test entries without non-empty `"name"` / `"status"`, all-zero
/// direct score keys (`fail_to_pass_total == 0` or zero total tests), and
/// impossible `passed > total` counts (`AGENTS.md` Rule 3).
fn validate_official_eval_output_json_value(
    value: &serde_json::Value,
    output_path: &Path,
) -> Result<()> {
    let direct_scores = match (
        value.get("fail_to_pass_passed").and_then(|v| v.as_u64()),
        value.get("fail_to_pass_total").and_then(|v| v.as_u64()),
        value.get("pass_to_pass_passed").and_then(|v| v.as_u64()),
        value.get("pass_to_pass_total").and_then(|v| v.as_u64()),
    ) {
        (Some(f2p_p), Some(f2p_t), Some(p2p_p), Some(p2p_t)) => {
            if f2p_t == 0 || f2p_t.saturating_add(p2p_t) == 0 {
                bail!(
                    "official eval output recorded zero evaluated target tests (fail_to_pass_total={}, pass_to_pass_total={}): {}",
                    f2p_t,
                    p2p_t,
                    output_path.display()
                );
            }
            if f2p_p > f2p_t || p2p_p > p2p_t {
                bail!(
                    "official eval output has invalid score counts (fail_to_pass={}/{}, pass_to_pass={}/{}): {}",
                    f2p_p,
                    f2p_t,
                    p2p_p,
                    p2p_t,
                    output_path.display()
                );
            }
            true
        }
        _ => false,
    };

    let valid_tests_array = match value.get("tests") {
        Some(raw_tests) => {
            let Some(tests) = raw_tests.as_array() else {
                bail!(
                    "official eval output 'tests' field is not an array: {}",
                    output_path.display()
                );
            };
            if tests.is_empty() {
                bail!(
                    "official eval output 'tests' array is empty (0 tests executed): {}",
                    output_path.display()
                );
            }
            let valid_entries = tests
                .iter()
                .filter(|t| {
                    let has_name = t
                        .get("name")
                        .and_then(|v| v.as_str())
                        .is_some_and(|s| !s.trim().is_empty());
                    let has_status = t
                        .get("status")
                        .and_then(|v| v.as_str())
                        .is_some_and(|s| !s.trim().is_empty());
                    has_name && has_status
                })
                .count();
            if valid_entries == 0 || valid_entries != tests.len() {
                bail!(
                    "official eval output 'tests' array contains malformed test entries ({} valid of {}): {}",
                    valid_entries,
                    tests.len(),
                    output_path.display()
                );
            }
            true
        }
        None => false,
    };

    if !direct_scores && !valid_tests_array {
        bail!(
            "per-instance official eval output missing non-zero scored metrics and non-empty 'tests' array: {}",
            output_path.display()
        );
    }

    Ok(())
}

fn opts_to_snapshot(opts: &SwebenchProOpts) -> SwebenchProOptsSnapshot {
    SwebenchProOptsSnapshot {
        quants: opts.quants.clone(),
        instance_ids: opts.instance_ids.clone(),
        instances: opts.instances,
        scenario_timeout_secs: opts.scenario_timeout.as_secs(),
        ctx: opts.ctx,
        parallel: opts.parallel,
        concurrency: opts.concurrency,
        trials: opts.trials,
        candidates: opts.candidates,
        prompt_mode: opts.prompt_mode.clone(),
        prompt_profile: opts.prompt_profile.clone(),
        official_eval: opts.official_eval,
        llama_server_binary: opts.llama_opts.binary.clone(),
    }
}

/// Determine whether a trial should be skipped based on its manifest state.
fn should_skip_trial(opts: &SwebenchProOpts, trial: Option<&TrialManifest>) -> bool {
    let Some(t) = trial else {
        return false;
    };
    let skip = match t.state {
        TrialState::Evaluated => !opts.force_rerun,
        TrialState::PatchCaptured => true, // agent already ran; eval runs at end if needed
        TrialState::Planned
        | TrialState::BootFailed
        | TrialState::CloneFailed
        | TrialState::AgentFailed
        | TrialState::Running => false,
    };
    // Lean BH1 formal invariant (`formal/HarnessAndTwinBounds.lean`):
    // Only PatchCaptured or Evaluated (when !force_rerun) may be skipped.
    debug_assert!(
        !skip || matches!(t.state, TrialState::PatchCaptured | TrialState::Evaluated),
        "BH1 invariant violated: non-terminal trial state {:?} skipped",
        t.state
    );
    skip
}

/// Derive the manifest state from a completed run result.
fn trial_state_from_result(result: &PerRunResult) -> (TrialState, Option<String>) {
    let (state, err) = if !result.error.is_empty() {
        if result.error.contains("boot failed") {
            (TrialState::BootFailed, Some(result.error.clone()))
        } else if result.error.contains("clone failed") {
            (TrialState::CloneFailed, Some(result.error.clone()))
        } else {
            (TrialState::AgentFailed, Some(result.error.clone()))
        }
    } else if result.patch_bytes > 0 {
        // A nonzero agent exit can still leave an evaluable patch. Treat it as
        // captured so resume/eval do not rerun and double-count the trial.
        (TrialState::PatchCaptured, None)
    } else if result.exit_code == 0 && !result.timed_out {
        (TrialState::PatchCaptured, None)
    } else {
        (TrialState::AgentFailed, None)
    };
    // Lean BH2 formal invariants (`formal/HarnessAndTwinBounds.lean`):
    // - `error_never_patch_captured`: non-empty error never maps to PatchCaptured.
    // - `nonempty_patch_without_error_captured`: error.is_empty() && patch_bytes > 0 maps to PatchCaptured.
    debug_assert!(
        result.error.is_empty() || state != TrialState::PatchCaptured,
        "BH2 invariant violated: result with non-empty error mapped to PatchCaptured"
    );
    debug_assert!(
        !result.error.is_empty() || result.patch_bytes == 0 || state == TrialState::PatchCaptured,
        "BH2 invariant violated: non-empty patch without error failed to map to PatchCaptured"
    );
    (state, err)
}

/// Reconstruct a `PerRunResult` from disk for a trial that is being skipped
/// during resume. Missing `result.json` is treated as an unknown failed run:
/// a stale `.pred` proves only that a patch file exists, not that the agent
/// completed successfully.
fn reconstruct_result_from_disk(
    opts: &SwebenchProOpts,
    spec: &QuantSpec,
    inst: &Instance,
    trial: u32,
) -> Result<PerRunResult> {
    let trial_dir = trial_dir_for(&opts.output, &spec.label, &inst.instance_id, trial);
    let result_path = trial_dir.join("result.json");
    if result_path.exists() {
        let bytes = std::fs::read(&result_path)?;
        let result: PerRunResult = serde_json::from_slice(&bytes)?;
        return Ok(result);
    }

    let pred_path = trial_dir.join(format!("{}.pred", inst.instance_id));
    let (bytes, lines) = if pred_path.exists() {
        let bytes = std::fs::metadata(&pred_path)
            .map(|m| m.len() as usize)
            .unwrap_or(0);
        let lines = std::fs::read_to_string(&pred_path)
            .map(|s| s.lines().count())
            .unwrap_or(0);
        (bytes, lines)
    } else {
        (0, 0)
    };

    let error = if pred_path.exists() {
        format!(
            "resume skipped stale patch without result.json: {}",
            result_path.display()
        )
    } else {
        format!(
            "resume skipped trial without result.json: {}",
            result_path.display()
        )
    };

    Ok(PerRunResult {
        instance_id: inst.instance_id.clone(),
        quant: spec.label.clone(),
        trial,
        exit_code: 1,
        timed_out: false,
        wall_secs: 0.0,
        patch_lines: lines,
        patch_bytes: bytes,
        pred_path,
        error,
        empty_diff: lines == 0 && bytes == 0,
        test_only_patch: false,
        has_source_edit: false,
        has_test_edit: false,
        syntax_check_passed: false,
        candidate_num: 0,
        official_resolved: None,
    })
}

/// Reconstruct EVERY result a completed trial contributed to `all_runs`: the
/// trial-level result (candidate_num 0) plus each `candidate_N/result.json`.
///
/// A multi-candidate live run appends the promoted trial result AND all N
/// per-candidate results, so `write_aggregate`'s candidate pool (pass@k) sees
/// N+1 samples. On resume the old skip path reconstructed only the trial-level
/// result, collapsing the pool to a single sample and degrading pass@k. This
/// recovers the candidate subdirs so a resumed sweep matches a fresh one.
fn reconstruct_candidate_results_from_dir(trial_dir: &Path) -> Vec<PerRunResult> {
    let mut out = Vec::new();
    if let Ok(entries) = std::fs::read_dir(trial_dir) {
        let mut candidate_dirs: Vec<PathBuf> = entries
            .flatten()
            .map(|e| e.path())
            .filter(|p| {
                p.is_dir()
                    && p.file_name()
                        .and_then(|n| n.to_str())
                        .is_some_and(|n| n.starts_with("candidate_"))
            })
            .collect();
        candidate_dirs.sort();
        for c_dir in candidate_dirs {
            if let Ok(bytes) = std::fs::read(c_dir.join("result.json")) {
                if let Ok(res) = serde_json::from_slice::<PerRunResult>(&bytes) {
                    out.push(res);
                }
            }
        }
    }
    out
}

fn reconstruct_trial_pool_from_disk(
    opts: &SwebenchProOpts,
    spec: &QuantSpec,
    inst: &Instance,
    trial: u32,
) -> Result<Vec<PerRunResult>> {
    // Trial-level result first (existing single-result logic, incl. synthesis
    // when result.json is absent).
    let mut pool = vec![reconstruct_result_from_disk(opts, spec, inst, trial)?];

    // Then every candidate_N/result.json, in deterministic candidate order.
    let trial_dir = trial_dir_for(&opts.output, &spec.label, &inst.instance_id, trial);
    pool.extend(reconstruct_candidate_results_from_dir(&trial_dir));
    Ok(pool)
}

#[derive(Serialize, Deserialize, Clone)]
struct PerRunResult {
    instance_id: String,
    quant: String,
    trial: u32,
    exit_code: i32,
    timed_out: bool,
    wall_secs: f64,
    patch_lines: usize,
    patch_bytes: usize,
    pred_path: PathBuf,
    /// When the run never reached the agent (e.g. clone or boot failed),
    /// this string explains why.  Empty for successful or agent-failed runs.
    #[serde(default, skip_serializing_if = "String::is_empty")]
    error: String,
    #[serde(default, skip_serializing_if = "is_false")]
    empty_diff: bool,
    #[serde(default, skip_serializing_if = "is_false")]
    test_only_patch: bool,
    #[serde(default, skip_serializing_if = "is_false")]
    has_source_edit: bool,
    #[serde(default, skip_serializing_if = "is_false")]
    has_test_edit: bool,
    #[serde(default, skip_serializing_if = "is_false")]
    syntax_check_passed: bool,
    #[serde(default, skip_serializing_if = "is_zero")]
    candidate_num: u32,
    /// Official Docker eval outcome for THIS run's own patch, when the
    /// per-candidate official evaluation ran.  Recorded for every candidate
    /// (not just the promoted one) so reporting can separate first-sample,
    /// frozen-selection, and oracle-best-of-k resolution.  `None` = not
    /// officially evaluated.
    #[serde(default, skip_serializing_if = "Option::is_none")]
    official_resolved: Option<bool>,
}

impl PerRunResult {
    fn reconciled_task_status(&self) -> crate::errors::TaskExecutionStatus {
        use crate::errors::TaskExecutionStatus;
        if self.timed_out || crate::errors::is_timeout_error_text(&self.error) {
            TaskExecutionStatus::TaskTimedOut
        } else if !self.error.is_empty() {
            TaskExecutionStatus::TaskFailed
        } else if self.exit_code == 0 {
            TaskExecutionStatus::TaskSucceeded
        } else if self.patch_bytes > 0 {
            TaskExecutionStatus::TaskPartial
        } else {
            TaskExecutionStatus::TaskFailed
        }
    }
}

/// On-disk `result.json` payload combining [`PerRunResult`] with orthogonal
/// filesystem vs Git telemetry and disambiguated [`crate::errors::TaskExecutionStatus`] (`P1.4`).
#[derive(Serialize)]
struct PerRunResultArtifact<'a> {
    #[serde(flatten)]
    base: &'a PerRunResult,
    runner_process_finished: bool,
    task_status: crate::errors::TaskExecutionStatus,
    filesystem_mutations_observed: usize,
    files_changed_by_hash: Vec<String>,
    git_diff_available: bool,
    git_baseline_status: String,
    git_patch_bytes: Option<usize>,
    git_patch_lines: Option<(usize, usize)>,
    verification_actually_performed: Vec<String>,
    token_accounting_complete: bool,
}

/// Create a fresh manifest pre-populated with every trial in `Planned` state.
fn create_manifest(
    opts: &SwebenchProOpts,
    quants: &[String],
    instances: &[Instance],
    trials: u32,
) -> Result<SweepManifest> {
    let mut trial_manifests = Vec::with_capacity(quants.len() * instances.len() * trials as usize);
    for quant in quants {
        for inst in instances {
            for trial in 1..=trials {
                trial_manifests.push(TrialManifest {
                    quant: quant.clone(),
                    instance_id: inst.instance_id.clone(),
                    trial,
                    state: TrialState::Planned,
                    started_at: None,
                    completed_at: None,
                    error: None,
                    pred_path: None,
                    result_path: None,
                });
            }
        }
    }
    Ok(SweepManifest {
        created_at: Utc::now().to_rfc3339(),
        opts: opts_to_snapshot(opts),
        trials: trial_manifests,
    })
}

/// Update a single trial entry in the manifest (in-memory only).
fn update_manifest_entry(
    manifest: &mut SweepManifest,
    quant: &str,
    instance_id: &str,
    trial: u32,
    state: TrialState,
    error: Option<String>,
    pred_path: Option<PathBuf>,
    result_path: Option<PathBuf>,
) {
    let now = Utc::now().to_rfc3339();
    if let Some(t) = manifest.find_trial_mut(quant, instance_id, trial) {
        t.state = state;
        t.completed_at = Some(now);
        t.error = error;
        t.pred_path = pred_path;
        t.result_path = result_path;
    }
}

/// Run the SWE-bench Pro harness end-to-end.
///
/// Persists failure telemetry (`result.json`, `manifest.json`, `patches.json`,
/// `aggregate.json`) on disk before failing closed with `Err` if `llama-server`
/// failed to boot, zero runs completed, or `--official-eval` failed / lacked a
/// valid official evaluation output file.
pub fn run_swebench_pro(opts: SwebenchProOpts) -> Result<()> {
    run_swebench_pro_with_writer(opts, &mut std::io::stderr())
}

fn run_swebench_pro_with_writer(
    opts: SwebenchProOpts,
    status_writer: &mut dyn std::io::Write,
) -> Result<()> {
    if let Some(ref ep) = opts.endpoint {
        crate::boot::offline_fallback::ensure_endpoint_allowed_in_offline_mode(ep)?;
    }
    if opts.official_eval && opts.prompt_mode != "official" {
        bail!(
            "--official-eval requires --prompt-mode official; diagnostic prompts include oracle test fields"
        );
    }

    let catalog = quant_catalog();
    let valid_quants: Vec<String> = opts
        .quants
        .iter()
        .filter(|q| {
            if catalog.contains_key(*q) {
                true
            } else {
                eprintln!("  ⚠ unknown quant: {} — skipping", q);
                false
            }
        })
        .cloned()
        .collect();
    if valid_quants.is_empty() {
        bail!("no valid quants supplied");
    }

    ensure_verified_dir(&opts.output)?;

    eprintln!("loading SWE-bench Pro dataset...");
    let instances = load_instances(
        &opts.instance_ids,
        opts.instances,
        opts.instances_jsonl.as_deref(),
    )?;
    if instances.is_empty() {
        bail!("dataset loader returned 0 instances (filters too strict?)");
    }

    eprintln!("selected {} instance(s):", instances.len());
    for inst in &instances {
        eprintln!(
            "  • {}  ({}, {}, {} chars)",
            inst.instance_id,
            inst.repo,
            inst.repo_language.as_deref().unwrap_or("?"),
            inst.problem_statement.len()
        );
    }
    eprintln!("selected {} quant(s):", valid_quants.len());
    for q in &valid_quants {
        eprintln!("  • {}", q);
    }

    let plan_path = opts.output.join("plan.json");
    let llama_server_argv = {
        let dummy_gguf = std::path::Path::new("/dev/null/dummy.gguf");
        super::harness::build_llama_server_args(
            &super::catalog::QuantSpec {
                label: "plan-dummy".into(),
                gguf: "dummy.gguf".into(),
                alias: "plan-dummy".into(),
                mmproj: "dummy.mmproj.gguf".into(),
                name: "plan-dummy".into(),
                ctx: opts.ctx,
                max_parallel: opts.parallel,
                kv_cache_type: "q8_0".into(),
                tensor_split: opts.llama_opts.tensor_split.clone(),
                temperature: 1.0,
                thinking_policy: super::catalog::ThinkingPolicy::Disable,
                backend: super::catalog::BackendProfile::LlamaCpp,
            },
            &opts.llama_opts,
            dummy_gguf,
            None,
        )
    };
    write_file_atomic_checked(
        &plan_path,
        &serde_json::to_vec_pretty(&json!({
            "started_at": Utc::now().to_rfc3339(),
            "quants": valid_quants,
            "instance_ids": instances.iter().map(|i| &i.instance_id).collect::<Vec<_>>(),
            "scenario_timeout_secs": opts.scenario_timeout.as_secs(),
            "ctx": opts.ctx,
            "parallel": opts.parallel,
            "concurrency": opts.concurrency,
            "trials": opts.trials,
            "selfware_bin": opts.selfware_bin,
            "prompt_mode": opts.prompt_mode,
            "prompt_profile": opts.prompt_profile,
            "leaky_oracle_prompt": opts.prompt_mode != "official",
            "llama_server_binary": opts.llama_opts.binary,
            "llama_server_argv": llama_server_argv,
            "official_eval": opts.official_eval,
            "official_eval_script": opts.official_eval_script,
            "official_eval_raw_sample_path": opts.official_eval_raw_sample_path,
            "official_eval_scripts_dir": opts.official_eval_scripts_dir,
            "official_eval_dockerhub_username": opts.official_eval_dockerhub_username,
            "official_eval_num_workers": opts.official_eval_num_workers,
            "official_eval_use_local_docker": opts.official_eval_use_local_docker,
        }))?,
    )?;

    let trials = opts.trials.max(1);
    let mut all_runs: Vec<PerRunResult> = Vec::new();
    let overall_started = Instant::now();

    // ── Manifest lifecycle ──
    let manifest_path = opts.output.join("manifest.json");
    let manifest = if manifest_path.exists() && (opts.resume || opts.force_rerun) {
        let existing = SweepManifest::load(&manifest_path)?;
        let snapshot = opts_to_snapshot(&opts);
        if existing.opts != snapshot {
            bail!(
                "manifest opts mismatch: existing manifest was created with different options. \
                 Use a different --output directory or delete {} to start fresh.",
                manifest_path.display()
            );
        }
        eprintln!(
            "Resuming from existing manifest ({} trials)",
            existing.trials.len()
        );
        existing
    } else if manifest_path.exists() {
        // Auto-detect resume when manifest exists and opts match.
        let existing = SweepManifest::load(&manifest_path)?;
        let snapshot = opts_to_snapshot(&opts);
        if existing.opts == snapshot {
            eprintln!(
                "Auto-resuming from existing manifest ({} trials)",
                existing.trials.len()
            );
            existing
        } else {
            eprintln!("Warning: existing manifest has different opts; starting fresh sweep.");
            create_manifest(&opts, &valid_quants, &instances, trials)?
        }
    } else {
        create_manifest(&opts, &valid_quants, &instances, trials)?
    };

    // Seed all_runs with results from previously-completed trials so aggregate
    // and patches.json reflect the full sweep even when resuming.
    //
    // Seed ONLY trials that will be SKIPPED this run — the exact complement of
    // the run/skip gate (`should_skip_trial`, checked before each execution).
    // A trial that will be re-executed (a failed trial on resume, or ANY
    // Evaluated trial under --force-rerun) must not be seeded here, or its
    // result lands in `all_runs` twice — once from this seed, once from the
    // re-run — inflating aggregate.json counts and letting patches.json keep
    // the stale patch. Partitioning by `should_skip_trial` guarantees each
    // trial is either seeded XOR re-run, never both.
    for t in &manifest.trials {
        if should_skip_trial(&opts, Some(t)) {
            // Recover the trial's FULL result pool (trial-level + every
            // candidate_N/result.json), so a resumed sweep's aggregate/pass@k
            // matches a fresh run instead of collapsing multi-candidate trials.
            if let Some(inst) = instances.iter().find(|i| i.instance_id == t.instance_id) {
                if let Some(spec) = catalog.get(&t.quant) {
                    if let Ok(pool) =
                        reconstruct_trial_pool_from_disk(&opts, &spec.clone(), inst, t.trial)
                    {
                        all_runs.extend(pool);
                    }
                }
            }
        }
    }

    let manifest_arc = std::sync::Arc::new(std::sync::Mutex::new(manifest));
    let mut boot_failures: Vec<String> = Vec::new();

    // Per-quant outer loop matches Python — boot once, drive every instance × trial,
    // tear down before next quant.
    for quant in &valid_quants {
        let spec = catalog.get(quant).expect("validated above").clone();

        eprintln!("{}", "=".repeat(70));
        eprintln!("QUANT: {}", quant);
        eprintln!("{}", "=".repeat(70));

        // Apply per-quant scheduling overrides.
        let mut quant_llama_opts = opts.llama_opts.clone();
        if spec.ctx > 0 {
            quant_llama_opts.ctx = spec.ctx;
        }
        if spec.max_parallel > 0 {
            quant_llama_opts.parallel = spec.max_parallel;
        }
        if let Some(ref ts) = spec.tensor_split {
            quant_llama_opts.tensor_split = Some(ts.clone());
        }

        // Concurrency clamping: never exceed the quant's max_parallel.
        let effective_concurrency = if opts.concurrency > spec.max_parallel {
            eprintln!(
                "  ⚠ concurrency {} exceeds max_parallel {} for quant {} — clamping to {}",
                opts.concurrency, spec.max_parallel, spec.label, spec.max_parallel
            );
            spec.max_parallel
        } else {
            opts.concurrency
        };
        let concurrency = effective_concurrency.max(1) as usize;

        // With a user-supplied --endpoint we don't manage a llama-server at all;
        // otherwise boot one for this quant (holding the RAII handle in `server`).
        let server = if opts.endpoint.is_some() {
            None
        } else {
            LlamaServer::stop_existing(opts.llama_opts.port);
            match LlamaServer::boot(&spec, &quant_llama_opts) {
                Ok(s) => Some(s),
                Err(e) => {
                    let boot_reason = e.to_string();
                    eprintln!(
                        "  ❌ boot failed: {} — recording failures and skipping",
                        boot_reason
                    );
                    boot_failures.push(format!("{}: {}", spec.label, boot_reason));
                    // Each (instance × trial) is "attempted" from the harness's
                    // point of view, even if the server never came up.
                    let mut m = manifest_arc.lock().unwrap_or_else(|e| e.into_inner());
                    for trial in 1..=trials {
                        for inst in &instances {
                            match record_boot_failure(&opts, &spec, inst, trial, &boot_reason) {
                                Ok(res) => {
                                    all_runs.push(res.clone());
                                    update_manifest_entry(
                                        &mut m,
                                        &spec.label,
                                        &inst.instance_id,
                                        trial,
                                        TrialState::BootFailed,
                                        Some(res.error),
                                        Some(res.pred_path),
                                        Some(
                                            trial_dir_for(
                                                &opts.output,
                                                &spec.label,
                                                &inst.instance_id,
                                                trial,
                                            )
                                            .join("result.json"),
                                        ),
                                    );
                                }
                                Err(rec_err) => {
                                    eprintln!(
                                        "    failed to record boot failure for {} trial {}: {}",
                                        inst.instance_id, trial, rec_err
                                    );
                                    update_manifest_entry(
                                        &mut m,
                                        &spec.label,
                                        &inst.instance_id,
                                        trial,
                                        TrialState::BootFailed,
                                        Some(format!(
                                            "boot failed: {boot_reason} (record error: {rec_err})"
                                        )),
                                        None,
                                        None,
                                    );
                                }
                            }
                        }
                    }
                    if let Err(we) = m.write_atomic(&manifest_path) {
                        eprintln!("    failed to write manifest after boot failure: {}", we);
                    }
                    continue;
                }
            }
        };

        // Detect backend after successful boot and annotate plan.json.
        let endpoint = opts
            .endpoint
            .clone()
            .unwrap_or_else(|| format!("http://127.0.0.1:{}/v1", opts.llama_opts.port));
        match crate::api::client::detect_backend(&endpoint) {
            Ok(backend) => {
                if let Ok(bytes) = std::fs::read(&plan_path) {
                    if let Ok(mut plan) = serde_json::from_slice::<serde_json::Value>(&bytes) {
                        if let Some(obj) = plan.as_object_mut() {
                            obj.insert("detected_backend".into(), backend.into());
                            let _ = write_file_atomic_checked(
                                &plan_path,
                                &serde_json::to_vec_pretty(&plan).unwrap_or_default(),
                            );
                        }
                    }
                }
            }
            Err(e) => {
                eprintln!("  ⚠ backend detection failed: {}", e);
            }
        }

        for trial in 1..=trials {
            let trial_results = run_trial(
                &opts,
                &spec,
                &instances,
                trial,
                concurrency,
                &manifest_arc,
                &manifest_path,
            );
            all_runs.extend(trial_results);
        }

        // Drop server explicitly so subsequent quant boot has a clean GPU.
        // (None when using an external --endpoint — nothing to drop.)
        drop(server);
    }

    if opts.endpoint.is_none() {
        LlamaServer::stop_existing(opts.llama_opts.port);
    }

    // Always collate patches even if some quants failed.
    write_patches_json(&opts, &all_runs)?;
    let official_eval = if opts.official_eval {
        match run_official_eval(&opts, &all_runs) {
            Ok(map) => {
                if let Err(eval_err) = ensure_official_eval_completed_for_submitted_runs(
                    &opts,
                    &all_runs,
                    Some(&map),
                    &manifest_arc,
                ) {
                    // Retain aggregate.json failure telemetry on disk before bailing (AGENTS.md Rule 3).
                    let _ = write_aggregate(&opts.output, &all_runs, Some(&map));
                    let _ = writeln!(
                        status_writer,
                        "FAILED in {:.0}s (official evaluation incomplete: {}). Output: {}",
                        overall_started.elapsed().as_secs_f64(),
                        eval_err,
                        opts.output.display()
                    );
                    return Err(eval_err);
                }

                // Stamp `official_resolved` on the evaluated trial-level best runs
                // ONLY when official evaluation actually completed for that pair.
                // Empty patches (never sent to the evaluator) keep `official_resolved: None`.
                let evaluated_trials: BTreeMap<(String, String), u32> =
                    best_runs_by_quant_instance(&all_runs)
                        .into_iter()
                        .map(|(k, r)| (k, r.trial))
                        .collect();
                for r in &mut all_runs {
                    if r.candidate_num == 0
                        && !r.empty_diff
                        && r.official_resolved.is_none()
                        && evaluated_trials.get(&(r.quant.clone(), r.instance_id.clone()))
                            == Some(&r.trial)
                    {
                        if let Some(status) = map
                            .by_pair
                            .get(&(r.quant.clone(), r.instance_id.clone()))
                            .filter(|s| s.eval_completed)
                        {
                            r.official_resolved = Some(status.resolved);
                            let res_path =
                                trial_dir_for(&opts.output, &r.quant, &r.instance_id, r.trial)
                                    .join("result.json");
                            if res_path.is_file() {
                                let _ = write_json_atomic(&res_path, r);
                            }
                        }
                    }
                }

                // Mark PatchCaptured trials as Evaluated ONLY for pairs that
                // actually completed official evaluation with valid results.
                let mut m = manifest_arc.lock().unwrap_or_else(|e| e.into_inner());
                let mut changed = false;
                for t in &mut m.trials {
                    if t.state == TrialState::PatchCaptured
                        && map
                            .by_pair
                            .get(&(t.quant.clone(), t.instance_id.clone()))
                            .is_some_and(|s| s.eval_completed)
                    {
                        t.state = TrialState::Evaluated;
                        t.completed_at = Some(Utc::now().to_rfc3339());
                        changed = true;
                    }
                }
                if changed {
                    if let Err(we) = m.write_atomic(&manifest_path) {
                        eprintln!("    failed to write manifest after eval: {}", we);
                    }
                }
                Some(map)
            }
            Err(eval_err) => {
                // Retain aggregate.json failure telemetry on disk before bailing (AGENTS.md Rule 3).
                let _ = write_aggregate(&opts.output, &all_runs, None);
                let _ = writeln!(
                    status_writer,
                    "FAILED in {:.0}s (official evaluation failed: {}). Output: {}",
                    overall_started.elapsed().as_secs_f64(),
                    eval_err,
                    opts.output.display()
                );
                return Err(eval_err);
            }
        }
    } else {
        None
    };

    write_aggregate(&opts.output, &all_runs, official_eval.as_ref())?;

    if let Err(eval_err) = ensure_official_eval_completed_for_submitted_runs(
        &opts,
        &all_runs,
        official_eval.as_ref(),
        &manifest_arc,
    ) {
        let _ = writeln!(
            status_writer,
            "FAILED in {:.0}s (official evaluation incomplete: {}). Output: {}",
            overall_started.elapsed().as_secs_f64(),
            eval_err,
            opts.output.display()
        );
        return Err(eval_err);
    }

    if let Err(infra_err) =
        ensure_no_boot_or_infra_failures(&opts.output, &all_runs, &boot_failures, &manifest_arc)
    {
        let _ = writeln!(
            status_writer,
            "FAILED in {:.0}s ({}). Output: {}",
            overall_started.elapsed().as_secs_f64(),
            infra_err,
            opts.output.display()
        );
        return Err(infra_err);
    }

    let _ = write_completion_banner(
        status_writer,
        &opts,
        official_eval.as_ref(),
        overall_started.elapsed(),
    );
    Ok(())
}

fn ensure_official_eval_completed_for_submitted_runs(
    opts: &SwebenchProOpts,
    all_runs: &[PerRunResult],
    official_eval: Option<&OfficialEvalMap>,
    manifest: &std::sync::Arc<std::sync::Mutex<SweepManifest>>,
) -> Result<()> {
    if !opts.official_eval {
        return Ok(());
    }

    let manifest_eval_errors: Vec<String> = {
        let m = manifest.lock().unwrap_or_else(|e| e.into_inner());
        m.trials
            .iter()
            .filter_map(|t| {
                let err = t.error.as_deref()?;
                if err.starts_with("run_one error:") {
                    Some(format!(
                        "{}/{}/trial-{}: {}",
                        t.quant, t.instance_id, t.trial, err
                    ))
                } else {
                    None
                }
            })
            .collect()
    };
    if !manifest_eval_errors.is_empty() {
        bail!(
            "official evaluation sweep recorded {} trial execution/eval error(s): {}",
            manifest_eval_errors.len(),
            manifest_eval_errors.join("; ")
        );
    }

    let submitted = best_runs_by_quant_instance(all_runs);
    let has_any_non_empty_run = all_runs
        .iter()
        .any(|r| r.candidate_num == 0 && r.error.is_empty() && !r.empty_diff && r.patch_bytes > 0);
    if submitted.is_empty() && !has_any_non_empty_run {
        return Ok(());
    }

    let Some(map) = official_eval else {
        bail!(
            "official evaluation did not produce results for {} submitted prediction(s)",
            submitted.len().max(1)
        );
    };

    let mut incomplete: Vec<String> = Vec::new();
    for (quant, instance_id) in submitted.keys() {
        match map.by_pair.get(&(quant.clone(), instance_id.clone())) {
            Some(status) if status.eval_completed => {}
            Some(status) if !status.eval_error.is_empty() => {
                incomplete.push(format!("{quant}/{instance_id} ({})", status.eval_error));
            }
            _ => {
                incomplete.push(format!("{quant}/{instance_id}"));
            }
        }
    }

    for r in all_runs {
        if r.candidate_num == 0 && r.error.is_empty() && !r.empty_diff && r.patch_bytes > 0 {
            let key = (r.quant.clone(), r.instance_id.clone());
            if !map.by_pair.get(&key).is_some_and(|s| s.eval_completed) {
                let label = format!("{}/{}", r.quant, r.instance_id);
                if !incomplete
                    .iter()
                    .any(|entry| entry == &label || entry.starts_with(&format!("{label} (")))
                {
                    incomplete.push(label);
                }
            }
        }
    }

    if !incomplete.is_empty() || !official_eval_actually_completed(Some(map)) {
        if incomplete.is_empty() {
            bail!(
                "official evaluation incomplete across {} recorded pair(s)",
                map.by_pair.len()
            );
        }
        bail!(
            "official evaluation incomplete for {} submitted prediction(s): {}",
            incomplete.len(),
            incomplete.join(", ")
        );
    }

    Ok(())
}

fn official_eval_actually_completed(official_eval: Option<&OfficialEvalMap>) -> bool {
    official_eval
        .is_some_and(|m| !m.by_pair.is_empty() && m.by_pair.values().all(|s| s.eval_completed))
}

fn write_completion_banner(
    w: &mut dyn std::io::Write,
    opts: &SwebenchProOpts,
    official_eval: Option<&OfficialEvalMap>,
    elapsed: Duration,
) -> std::io::Result<()> {
    let secs = elapsed.as_secs_f64();
    if opts.official_eval && official_eval_actually_completed(official_eval) {
        writeln!(w, "DONE in {:.0}s. Output: {}", secs, opts.output.display())?;
    } else if !opts.official_eval {
        writeln!(
            w,
            "PATCHES CAPTURED (official evaluation not run — unverified) in {:.0}s. Output: {}",
            secs,
            opts.output.display()
        )?;
        writeln!(w, "Next steps:")?;
        writeln!(
            w,
            "  python /home/ivo/SWE-bench_Pro-os/swe_bench_pro_eval.py --predictions {} ...",
            opts.output.join("patches.json").display()
        )?;
    } else {
        writeln!(
            w,
            "PATCHES CAPTURED (no non-empty patches evaluated — official evaluation not run) in {:.0}s. Output: {}",
            secs,
            opts.output.display()
        )?;
    }
    Ok(())
}

fn ensure_no_boot_or_infra_failures(
    output: &Path,
    all_runs: &[PerRunResult],
    boot_failures: &[String],
    manifest: &std::sync::Arc<std::sync::Mutex<SweepManifest>>,
) -> Result<()> {
    let manifest_guard = manifest.lock().unwrap_or_else(|e| e.into_inner());
    let manifest_boot_failed: Vec<String> = manifest_guard
        .trials
        .iter()
        .filter(|t| t.state == TrialState::BootFailed)
        .map(|t| {
            format!(
                "{}/{}/trial-{}: {}",
                t.quant,
                t.instance_id,
                t.trial,
                t.error.as_deref().unwrap_or("boot failed")
            )
        })
        .collect();
    drop(manifest_guard);

    let infra_failed_runs: Vec<String> = all_runs
        .iter()
        .filter(|r| r.exit_code == -2 || r.error.starts_with("boot failed"))
        .map(|r| {
            let reason = if r.error.is_empty() {
                "infrastructure failure (exit_code=-2)"
            } else {
                r.error.as_str()
            };
            format!(
                "{}/{}/trial-{}: {}",
                r.quant, r.instance_id, r.trial, reason
            )
        })
        .collect();

    if !boot_failures.is_empty()
        || !manifest_boot_failed.is_empty()
        || !infra_failed_runs.is_empty()
    {
        let detail = boot_failures
            .first()
            .or_else(|| infra_failed_runs.first())
            .or_else(|| manifest_boot_failed.first())
            .cloned()
            .unwrap_or_else(|| "boot/infrastructure failure".to_string());
        let count = infra_failed_runs
            .len()
            .max(manifest_boot_failed.len())
            .max(boot_failures.len());
        bail!(
            "swebench-pro sweep recorded {} boot/infrastructure failure(s) (first: {}; telemetry retained in {})",
            count,
            detail,
            output.display()
        );
    }

    if all_runs.is_empty() {
        bail!(
            "swebench-pro sweep produced 0 completed trial runs (telemetry retained in {})",
            output.display()
        );
    }

    Ok(())
}

/// Drive every (instance) for one `trial`, optionally fanning out to
/// `concurrency` worker threads against the same llama-server (which is
/// configured via `--parallel` to accept N concurrent slots).
///
/// Sequential when `concurrency <= 1` to preserve existing log ordering.
fn run_trial(
    opts: &SwebenchProOpts,
    spec: &QuantSpec,
    instances: &[Instance],
    trial: u32,
    concurrency: usize,
    manifest: &std::sync::Arc<std::sync::Mutex<SweepManifest>>,
    manifest_path: &Path,
) -> Vec<PerRunResult> {
    if concurrency <= 1 {
        let mut out = Vec::new();
        for inst in instances {
            // Check manifest state before running.
            {
                let m = manifest.lock().unwrap_or_else(|e| e.into_inner());
                if let Some(t) = m.find_trial(&spec.label, &inst.instance_id, trial) {
                    if should_skip_trial(opts, Some(t)) {
                        eprintln!(
                            "  → {} (trial {}): SKIP (manifest: {:?})",
                            inst.instance_id, trial, t.state
                        );
                        match reconstruct_trial_pool_from_disk(opts, spec, inst, trial) {
                            Ok(pool) => out.extend(pool),
                            Err(e) => {
                                eprintln!(
                                    "    {} trial {}: failed to reconstruct skipped result: {}",
                                    inst.instance_id, trial, e
                                );
                            }
                        }
                        continue;
                    }
                }
            }

            match run_one(opts, spec, inst, trial) {
                Ok((selected, mut candidates)) => {
                    let (state, error) = trial_state_from_result(&selected);
                    {
                        let mut m = manifest.lock().unwrap_or_else(|e| e.into_inner());
                        update_manifest_entry(
                            &mut m,
                            &spec.label,
                            &inst.instance_id,
                            trial,
                            state,
                            error,
                            Some(selected.pred_path.clone()),
                            Some(
                                trial_dir_for(&opts.output, &spec.label, &inst.instance_id, trial)
                                    .join("result.json"),
                            ),
                        );
                        if let Err(we) = m.write_atomic(manifest_path) {
                            eprintln!("    failed to write manifest: {}", we);
                        }
                    }
                    out.push(selected);
                    out.append(&mut candidates);
                }
                Err(e) => {
                    eprintln!("    {} trial {}: error: {}", inst.instance_id, trial, e);
                    // Record the failure so the trial isn't left at `Planned`
                    // (which reads as "never attempted"). It will still be
                    // re-run on a later resume, but the manifest now reflects
                    // reality and persists the error.
                    let mut m = manifest.lock().unwrap_or_else(|e| e.into_inner());
                    update_manifest_entry(
                        &mut m,
                        &spec.label,
                        &inst.instance_id,
                        trial,
                        TrialState::AgentFailed,
                        Some(format!("run_one error: {e}")),
                        None,
                        None,
                    );
                    if let Err(we) = m.write_atomic(manifest_path) {
                        eprintln!("    failed to write manifest: {}", we);
                    }
                }
            }
        }
        return out;
    }

    // Real parallelism: a tiny work-stealing pool of OS threads.  Each thread
    // dequeues an instance index from a Mutex<Vec<usize>>, runs `run_one`, and
    // appends to a shared results vec.
    use std::sync::{Arc, Mutex};

    let queue: Arc<Mutex<Vec<usize>>> = Arc::new(Mutex::new((0..instances.len()).rev().collect()));
    let results: Arc<Mutex<Vec<PerRunResult>>> = Arc::new(Mutex::new(Vec::new()));
    let opts_arc = Arc::new(opts.clone());
    let spec_arc = Arc::new(spec.clone());
    let instances_arc = Arc::new(instances.to_vec());
    let manifest_arc = Arc::clone(manifest);
    let manifest_path_buf = manifest_path.to_path_buf();
    let output_arc = Arc::new(opts.output.clone());

    std::thread::scope(|scope| {
        let n = concurrency.min(instances.len()).max(1);
        let mut handles = Vec::with_capacity(n);
        for _ in 0..n {
            let queue = Arc::clone(&queue);
            let results = Arc::clone(&results);
            let opts_c = Arc::clone(&opts_arc);
            let spec_c = Arc::clone(&spec_arc);
            let instances_c = Arc::clone(&instances_arc);
            let manifest_c = Arc::clone(&manifest_arc);
            let manifest_path_c = manifest_path_buf.clone();
            let output_c = Arc::clone(&output_arc);
            handles.push(scope.spawn(move || loop {
                let idx = {
                    let mut q = queue.lock().unwrap_or_else(|e| e.into_inner());
                    q.pop()
                };
                let Some(idx) = idx else { return };
                let inst = &instances_c[idx];

                // Check manifest state before running.
                {
                    let m = manifest_c.lock().unwrap_or_else(|e| e.into_inner());
                    if let Some(t) = m.find_trial(&spec_c.label, &inst.instance_id, trial) {
                        if should_skip_trial(&opts_c, Some(t)) {
                            eprintln!(
                                "  → {} (trial {}): SKIP (manifest: {:?})",
                                inst.instance_id, trial, t.state
                            );
                            if let Ok(pool) =
                                reconstruct_trial_pool_from_disk(&opts_c, &spec_c, inst, trial)
                            {
                                results
                                    .lock()
                                    .unwrap_or_else(|e| e.into_inner())
                                    .extend(pool);
                            }
                            continue;
                        }
                    }
                }

                match run_one(&opts_c, &spec_c, inst, trial) {
                    Ok((selected, mut candidates)) => {
                        let (state, error) = trial_state_from_result(&selected);
                        {
                            let mut m = manifest_c.lock().unwrap_or_else(|e| e.into_inner());
                            update_manifest_entry(
                                &mut m,
                                &spec_c.label,
                                &inst.instance_id,
                                trial,
                                state,
                                error,
                                Some(selected.pred_path.clone()),
                                Some(
                                    trial_dir_for(
                                        &output_c,
                                        &spec_c.label,
                                        &inst.instance_id,
                                        trial,
                                    )
                                    .join("result.json"),
                                ),
                            );
                            if let Err(we) = m.write_atomic(&manifest_path_c) {
                                eprintln!("    failed to write manifest: {}", we);
                            }
                        }
                        let mut r = results.lock().unwrap_or_else(|e| e.into_inner());
                        r.push(selected);
                        r.append(&mut candidates);
                    }
                    Err(e) => {
                        eprintln!("    {} trial {}: error: {}", inst.instance_id, trial, e);
                        // Record the failure instead of leaving the trial at
                        // `Planned` (see the sequential path). Re-run on resume.
                        let mut m = manifest_c.lock().unwrap_or_else(|e| e.into_inner());
                        update_manifest_entry(
                            &mut m,
                            &spec_c.label,
                            &inst.instance_id,
                            trial,
                            TrialState::AgentFailed,
                            Some(format!("run_one error: {e}")),
                            None,
                            None,
                        );
                        if let Err(we) = m.write_atomic(&manifest_path_c) {
                            eprintln!("    failed to write manifest: {}", we);
                        }
                    }
                }
            }));
        }
        for h in handles {
            let _ = h.join();
        }
    });

    let mut out = results.lock().unwrap_or_else(|e| e.into_inner()).clone();
    // Stable order: by (instance_id, trial) so logs/aggregate are deterministic.
    out.sort_by(|a, b| a.instance_id.cmp(&b.instance_id));
    out
}

/// Compute the per-(quant, instance, trial) directory under `output/trials/...`.
fn trial_dir_for(output: &Path, spec_label: &str, instance_id: &str, trial: u32) -> PathBuf {
    output
        .join("trials")
        .join(trial.to_string())
        .join("runs")
        .join(spec_label)
        .join(instance_id)
}

/// Persist a synthetic result.json for an (instance, trial) we never got to
/// run because the llama-server failed to boot.  exit_code=-2 marks
/// "infrastructure failure"; the aggregate counter still includes it as
/// attempted-and-failed.
fn record_boot_failure(
    opts: &SwebenchProOpts,
    spec: &QuantSpec,
    inst: &Instance,
    trial: u32,
    reason: &str,
) -> Result<PerRunResult> {
    let trial_dir = trial_dir_for(&opts.output, &spec.label, &inst.instance_id, trial);
    ensure_verified_dir(&trial_dir)?;
    let pred_path = trial_dir.join(format!("{}.pred", inst.instance_id));
    // Touch an empty pred so downstream tooling expecting the file finds it.
    ensure_empty_pred_checked(&pred_path)?;
    let result = PerRunResult {
        instance_id: inst.instance_id.clone(),
        quant: spec.label.clone(),
        trial,
        exit_code: -2,
        timed_out: false,
        wall_secs: 0.0,
        patch_lines: 0,
        patch_bytes: 0,
        pred_path,
        error: format!("boot failed: {}", reason),
        empty_diff: true,
        test_only_patch: false,
        has_source_edit: false,
        has_test_edit: false,
        syntax_check_passed: false,
        candidate_num: 0,
        official_resolved: None,
    };
    write_json_atomic(&trial_dir.join("result.json"), &result)?;
    Ok(result)
}

/// Run a single candidate in `candidate_dir`.  When `candidate == 0` this is
/// the legacy single-candidate path and `candidate_dir` is the trial dir.
fn run_one_candidate(
    opts: &SwebenchProOpts,
    spec: &QuantSpec,
    inst: &Instance,
    trial: u32,
    candidate: u32,
    candidate_dir: &Path,
) -> Result<PerRunResult> {
    ensure_verified_dir(candidate_dir)?;
    let pred_path = candidate_dir.join(format!("{}.pred", inst.instance_id));
    let pred_exists = reject_non_regular_pred_if_present(&pred_path)?;

    let run_id = if candidate > 0 {
        format!(
            "{}-{}-{}-c{}",
            spec.label, inst.instance_id, trial, candidate
        )
    } else {
        format!("{}-{}-{}", spec.label, inst.instance_id, trial)
    };
    let mut run_trace = RunTrace::new(run_id, inst.instance_id.clone(), spec.label.clone(), trial);

    if opts.skip_existing && pred_exists {
        eprintln!(
            "  → {} (trial {} candidate {}): SKIP (pred exists)",
            inst.instance_id, trial, candidate
        );
        let result_path = candidate_dir.join("result.json");
        if result_path.exists() {
            let bytes = std::fs::read(&result_path)?;
            let result: PerRunResult = serde_json::from_slice(&bytes)?;
            return Ok(result);
        }
        let bytes = std::fs::metadata(&pred_path)
            .map(|m| m.len() as usize)
            .unwrap_or(0);
        let lines = std::fs::read_to_string(&pred_path)
            .map(|s| s.lines().count())
            .unwrap_or(0);
        return Ok(PerRunResult {
            instance_id: inst.instance_id.clone(),
            quant: spec.label.clone(),
            trial,
            exit_code: 1,
            timed_out: false,
            wall_secs: 0.0,
            patch_lines: lines,
            patch_bytes: bytes,
            pred_path,
            error: format!(
                "skip-existing found .pred without result.json: {}",
                result_path.display()
            ),
            empty_diff: lines == 0 && bytes == 0,
            test_only_patch: false,
            has_source_edit: false,
            has_test_edit: false,
            syntax_check_passed: false,
            candidate_num: candidate,
            official_resolved: None,
        });
    }

    if candidate > 0 {
        eprintln!(
            "  → {} (trial {} candidate {})",
            inst.instance_id, trial, candidate
        );
    } else {
        eprintln!("  → {} (trial {})", inst.instance_id, trial);
    }

    let workdir = candidate_dir.join("repo");
    if let Err(e) = clone_instance(&inst.repo, &inst.base_commit, &workdir) {
        eprintln!("    clone failed: {}", e);
        let pred_path = candidate_dir.join(format!("{}.pred", inst.instance_id));
        ensure_empty_pred_checked(&pred_path)?;
        let result = PerRunResult {
            instance_id: inst.instance_id.clone(),
            quant: spec.label.clone(),
            trial,
            exit_code: -2,
            timed_out: false,
            wall_secs: 0.0,
            patch_lines: 0,
            patch_bytes: 0,
            pred_path,
            error: format!("clone failed: {}", e),
            empty_diff: true,
            test_only_patch: false,
            has_source_edit: false,
            has_test_edit: false,
            syntax_check_passed: false,
            candidate_num: candidate,
            official_resolved: None,
        };
        write_json_atomic(&candidate_dir.join("result.json"), &result)?;
        return Ok(result);
    }

    let profile = match opts.prompt_profile.as_str() {
        "swebench_pro" => PromptProfile::SwebenchPro,
        _ => PromptProfile::Default,
    };
    let mut prompt = profile.task_prompt(inst, &opts.prompt_mode);

    // In diagnostic mode, run localize_issue and inject top candidates.
    if opts.prompt_mode == "diagnostic" {
        match crate::tools::localize_issue::localize_issue_sync(
            &inst.problem_statement,
            workdir.to_str().unwrap_or("."),
            None,
        ) {
            Ok(candidates) if !candidates.is_empty() => {
                let top: Vec<String> = candidates
                    .iter()
                    .take(3)
                    .map(|c| {
                        if c.function.is_empty() {
                            format!("- {} (score: {:.1}, {})", c.file, c.score, c.reason)
                        } else {
                            format!(
                                "- {}::{} (score: {:.1}, {})",
                                c.file, c.function, c.score, c.reason
                            )
                        }
                    })
                    .collect();
                prompt.push_str("\n\nSuggested files to investigate:\n");
                prompt.push_str(&top.join("\n"));
                prompt.push('\n');
            }
            Ok(_) => {}
            Err(e) => {
                eprintln!("    localize_issue failed: {}", e);
            }
        }
    }

    write_file_atomic_checked(&candidate_dir.join("prompt.txt"), prompt.as_bytes())?;
    write_file_atomic_checked(
        &candidate_dir.join("instance.json"),
        &serde_json::to_vec_pretty(inst)?,
    )?;

    let log_path = candidate_dir.join("agent.log");
    let endpoint = opts
        .endpoint
        .clone()
        .unwrap_or_else(|| format!("http://127.0.0.1:{}/v1", opts.llama_opts.port));
    let fs_baseline_key = crate::agent::Agent::capture_external_workspace_baseline(&workdir);
    let outcome = run_selfware(
        &opts.selfware_bin,
        &workdir,
        &prompt,
        &spec.alias,
        &endpoint,
        opts.scenario_timeout,
        &log_path,
        candidate_dir,
    )?;
    eprintln!(
        "    agent exit={} after {:.1}s{}",
        outcome.exit_code,
        outcome.wall_secs,
        if outcome.timed_out { " (timeout)" } else { "" }
    );

    let patch = capture_patch(&workdir).unwrap_or_else(|e| {
        eprintln!("    git diff failed: {}", e);
        String::new()
    });
    write_file_atomic_checked(&pred_path, patch.as_bytes())?;

    let (patch_lines, patch_bytes) = outcome
        .parsed_result
        .as_ref()
        .map(|r| (r.patch_lines, r.patch_bytes))
        .unwrap_or_else(|| (patch.lines().count(), patch.len()));

    let empty_diff = patch.trim().is_empty();
    let test_only_patch = !empty_diff && is_test_only_patch(&patch);
    let has_source_edit = !empty_diff && has_source_edit_in_patch(&patch);
    let has_test_edit = !empty_diff && has_test_edit_in_patch(&patch);
    let syntax_check_passed = cheap_syntax_check(&patch);

    let trace_path = candidate_dir.join("trace.jsonl");
    if trace_path.exists() {
        if let Ok(loaded) = RunTrace::read_jsonl(&trace_path) {
            run_trace.events = loaded.events;
        }
    }
    run_trace.emit(TraceEvent::PatchCaptured {
        patch_lines,
        patch_bytes,
    });
    if let Ok(fm_content) = std::fs::read_to_string(candidate_dir.join("failure_mode.json")) {
        if let Ok(fm) = serde_json::from_str::<serde_json::Value>(&fm_content) {
            if let Some(kind) = fm.get("kind").and_then(|v| v.as_str()) {
                let evidence = fm
                    .get("evidence")
                    .and_then(|v| v.as_str())
                    .unwrap_or("")
                    .to_string();
                run_trace.emit(TraceEvent::FailureClassified {
                    kind: kind.to_string(),
                    evidence,
                });
            }
        }
    }
    if let Err(e) = run_trace.write_jsonl(&trace_path) {
        eprintln!("    failed to write trace.jsonl: {}", e);
    }

    let result = PerRunResult {
        instance_id: inst.instance_id.clone(),
        quant: spec.label.clone(),
        trial,
        exit_code: outcome.exit_code,
        timed_out: outcome.timed_out,
        wall_secs: outcome.wall_secs,
        patch_lines,
        patch_bytes,
        pred_path: pred_path.clone(),
        error: String::new(),
        empty_diff,
        test_only_patch,
        has_source_edit,
        has_test_edit,
        syntax_check_passed,
        candidate_num: candidate,
        official_resolved: None,
    };
    let (
        raw_changed_by_hash,
        git_diff_available,
        git_baseline_status,
        git_patch_bytes,
        git_patch_lines,
    ) = crate::agent::Agent::take_external_workspace_effects(fs_baseline_key, &workdir);
    let files_changed_by_hash = outcome
        .task_telemetry
        .as_ref()
        .map(|t| t.files_changed_by_hash.clone())
        .unwrap_or(raw_changed_by_hash);
    let filesystem_mutations_observed = outcome
        .task_telemetry
        .as_ref()
        .map(|t| t.filesystem_mutations_observed)
        .unwrap_or(files_changed_by_hash.len());
    let verification_actually_performed = outcome
        .task_telemetry
        .as_ref()
        .map(|t| t.verification_actually_performed.clone())
        .unwrap_or_default();
    let token_accounting_complete = outcome
        .task_telemetry
        .as_ref()
        .map(|t| t.token_accounting_complete)
        .or_else(|| {
            outcome
                .parsed_result
                .as_ref()
                .map(|r| r.token_accounting_complete)
        })
        .unwrap_or(false);
    let artifact = PerRunResultArtifact {
        base: &result,
        runner_process_finished: outcome.runner_process_finished,
        task_status: if outcome.timed_out {
            crate::errors::TaskExecutionStatus::TaskTimedOut
        } else {
            result.reconciled_task_status()
        },
        filesystem_mutations_observed,
        files_changed_by_hash,
        git_diff_available,
        git_baseline_status,
        git_patch_bytes,
        git_patch_lines,
        verification_actually_performed,
        token_accounting_complete,
    };
    write_json_atomic(&candidate_dir.join("result.json"), &artifact)?;
    eprintln!(
        "    patch: {} lines, {} bytes → {}",
        result.patch_lines,
        result.patch_bytes,
        pred_path
            .file_name()
            .map(|s| s.to_string_lossy().into_owned())
            .unwrap_or_default()
    );

    Ok(result)
}

/// Run one or more candidates for a single (quant, instance, trial).
/// Returns `(frozen_selection, vec_of_all_candidate_results)` — the first
/// element is the pre-evaluation frozen selection that gets promoted.
fn run_one(
    opts: &SwebenchProOpts,
    spec: &QuantSpec,
    inst: &Instance,
    trial: u32,
) -> Result<(PerRunResult, Vec<PerRunResult>)> {
    let trial_dir = trial_dir_for(&opts.output, &spec.label, &inst.instance_id, trial);
    ensure_verified_dir(&trial_dir)?;
    let trial_pred = trial_dir.join(format!("{}.pred", inst.instance_id));
    let trial_pred_exists = reject_non_regular_pred_if_present(&trial_pred)?;

    // Legacy path: single candidate directly in trial_dir.
    if opts.candidates <= 1 {
        let res = run_one_candidate(opts, spec, inst, trial, 0, &trial_dir)?;
        return Ok((res, vec![]));
    }

    // Multi-candidate path.
    if opts.skip_existing && trial_pred_exists {
        eprintln!(
            "  → {} (trial {}): SKIP (pred exists)",
            inst.instance_id, trial
        );
        let candidate_results = reconstruct_candidate_results_from_dir(&trial_dir);
        let result_path = trial_dir.join("result.json");
        if result_path.exists() {
            let bytes = std::fs::read(&result_path)?;
            let result: PerRunResult = serde_json::from_slice(&bytes)?;
            return Ok((result, candidate_results));
        }
        let bytes = std::fs::metadata(&trial_pred)
            .map(|m| m.len() as usize)
            .unwrap_or(0);
        let lines = std::fs::read_to_string(&trial_pred)
            .map(|s| s.lines().count())
            .unwrap_or(0);
        let synthetic = PerRunResult {
            instance_id: inst.instance_id.clone(),
            quant: spec.label.clone(),
            trial,
            exit_code: 1,
            timed_out: false,
            wall_secs: 0.0,
            patch_lines: lines,
            patch_bytes: bytes,
            pred_path: trial_pred,
            error: format!(
                "skip-existing found .pred without result.json: {}",
                result_path.display()
            ),
            empty_diff: lines == 0 && bytes == 0,
            test_only_patch: false,
            has_source_edit: false,
            has_test_edit: false,
            syntax_check_passed: false,
            candidate_num: 0,
            official_resolved: None,
        };
        return Ok((synthetic, candidate_results));
    }

    let mut candidate_results = Vec::new();
    for c in 1..=opts.candidates {
        let c_dir = trial_dir.join(format!("candidate_{}", c));
        match run_one_candidate(opts, spec, inst, trial, c, &c_dir) {
            Ok(res) => candidate_results.push(res),
            Err(e) => {
                eprintln!(
                    "    {} trial {} candidate {}: error: {}",
                    inst.instance_id, trial, c, e
                );
            }
        }
    }

    if candidate_results.is_empty() {
        // All candidates failed — synthesise a failure result for the trial.
        ensure_empty_pred_checked(&trial_pred)?;
        let synthetic = PerRunResult {
            instance_id: inst.instance_id.clone(),
            quant: spec.label.clone(),
            trial,
            exit_code: -2,
            timed_out: false,
            wall_secs: 0.0,
            patch_lines: 0,
            patch_bytes: 0,
            pred_path: trial_pred.clone(),
            error: "all candidates failed".into(),
            empty_diff: true,
            test_only_patch: false,
            has_source_edit: false,
            has_test_edit: false,
            syntax_check_passed: false,
            candidate_num: 0,
            official_resolved: None,
        };
        write_json_atomic(&trial_dir.join("result.json"), &synthetic)?;
        return Ok((synthetic, candidate_results));
    }

    // Freeze the deployable selection BEFORE any official evaluation: the
    // promoted patch is chosen by a pre-declared proxy selector that never
    // sees official labels, so pass@1 cannot be inflated by evaluating every
    // candidate and promoting the winner.
    let best = select_frozen_candidate(&candidate_results).clone();

    // Official evaluation of every candidate produces oracle data for
    // REPORTING ONLY.  Nothing below may influence which patch is promoted.
    let mut official_metrics: BTreeMap<u32, OfficialEvalMetrics> = BTreeMap::new();
    if opts.official_eval && opts.candidates > 1 {
        for c in candidate_results.iter_mut() {
            let c_dir = trial_dir.join(format!("candidate_{}", c.candidate_num));
            let eval_dir = c_dir.join("eval");
            match evaluate_single_pred(opts, &c.pred_path, inst, &eval_dir) {
                Ok(Some(m)) => {
                    eprintln!(
                        "    candidate {} official: f2p {}/{}, p2p {}/{}, overall={}",
                        c.candidate_num,
                        m.fail_to_pass_passed,
                        m.fail_to_pass_total,
                        m.pass_to_pass_passed,
                        m.pass_to_pass_total,
                        m.overall_pass
                    );
                    c.official_resolved = Some(m.overall_pass);
                    official_metrics.insert(c.candidate_num, m);
                    // Persist the label so resume + aggregate see per-candidate
                    // official outcomes, not just the promoted one.
                    write_json_atomic(&c_dir.join("result.json"), c)?;
                }
                Ok(None) => {
                    eprintln!(
                        "    candidate {} official: skipped (empty patch — unverified)",
                        c.candidate_num
                    );
                    c.official_resolved = None;
                }
                Err(e) => {
                    eprintln!(
                        "    candidate {} official eval failed: {}",
                        c.candidate_num, e
                    );
                    return Err(e);
                }
            }
        }
    }

    let best_metrics = official_metrics.get(&best.candidate_num).cloned();

    // Oracle diagnostic: report which candidate WOULD have won if selection
    // were allowed to peek at official labels.  Never promoted.
    let oracle = select_oracle_candidate(&candidate_results, &official_metrics);
    if oracle.candidate_num != best.candidate_num {
        eprintln!(
            "    note: oracle best-of-k would pick candidate {}; frozen selection stays candidate {}",
            oracle.candidate_num, best.candidate_num
        );
    }

    // Promote the frozen selection's patch to trial-level pred without following symlinks.
    if !reject_non_regular_pred_if_present(&best.pred_path)? {
        bail!(
            "missing selected candidate pred {}",
            best.pred_path.display()
        );
    }
    let best_patch = std::fs::read(&best.pred_path)
        .with_context(|| format!("reading {}", best.pred_path.display()))?;
    write_file_atomic_checked(&trial_pred, &best_patch)?;

    let synthetic = PerRunResult {
        instance_id: inst.instance_id.clone(),
        quant: spec.label.clone(),
        trial,
        exit_code: best.exit_code,
        timed_out: best.timed_out,
        wall_secs: best.wall_secs,
        patch_lines: best.patch_lines,
        patch_bytes: best.patch_bytes,
        pred_path: trial_pred.clone(),
        error: best.error.clone(),
        empty_diff: best.empty_diff,
        test_only_patch: best.test_only_patch,
        has_source_edit: best.has_source_edit,
        has_test_edit: best.has_test_edit,
        syntax_check_passed: best.syntax_check_passed,
        candidate_num: 0,
        official_resolved: best_metrics.as_ref().map(|m| m.overall_pass),
    };
    write_json_atomic(&trial_dir.join("result.json"), &synthetic)?;
    if let Some(metrics) = best_metrics {
        merge_official_metrics_into_result(&trial_dir.join("result.json"), &metrics)?;
    }
    eprintln!(
        "    promoted frozen candidate {} → {} ({} lines)",
        best.candidate_num,
        trial_pred
            .file_name()
            .map(|s| s.to_string_lossy())
            .unwrap_or_default(),
        best.patch_lines,
    );

    Ok((synthetic, candidate_results))
}

/// Metrics extracted from an official SWE-bench Pro Docker evaluation.
#[derive(Clone, Debug, Default)]
struct OfficialEvalMetrics {
    fail_to_pass_passed: usize,
    fail_to_pass_total: usize,
    pass_to_pass_passed: usize,
    pass_to_pass_total: usize,
    overall_pass: bool,
}

/// Compare two metric sets for candidate selection.
///
/// Ordering: higher fail-to-pass rate wins, then higher pass-to-pass rate,
/// then whether the candidate has an overall pass.
fn cmp_official_metrics(a: &OfficialEvalMetrics, b: &OfficialEvalMetrics) -> std::cmp::Ordering {
    // Avoid floating point: compare a.passed/a.total vs b.passed/b.total by
    // cross multiplication.  Treat 0/0 as equal (no information).
    let f2p_order = if a.fail_to_pass_total == 0 && b.fail_to_pass_total == 0 {
        std::cmp::Ordering::Equal
    } else if a.fail_to_pass_total == 0 {
        std::cmp::Ordering::Less
    } else if b.fail_to_pass_total == 0 {
        std::cmp::Ordering::Greater
    } else {
        (a.fail_to_pass_passed * b.fail_to_pass_total)
            .cmp(&(b.fail_to_pass_passed * a.fail_to_pass_total))
    };

    f2p_order
        .then_with(|| {
            if a.pass_to_pass_total == 0 && b.pass_to_pass_total == 0 {
                std::cmp::Ordering::Equal
            } else if a.pass_to_pass_total == 0 {
                std::cmp::Ordering::Less
            } else if b.pass_to_pass_total == 0 {
                std::cmp::Ordering::Greater
            } else {
                (a.pass_to_pass_passed * b.pass_to_pass_total)
                    .cmp(&(b.pass_to_pass_passed * a.pass_to_pass_total))
            }
        })
        .then_with(|| a.overall_pass.cmp(&b.overall_pass))
}

/// The pre-declared deployable selector: uses **only** information available
/// before official evaluation and never inspects `OfficialEvalMetrics`, so
/// changing hidden labels cannot change the selection.  Must stay criteria-
/// compatible with `candidate::CandidatePool::select_frozen`.
///
/// Criteria (in order of priority):
/// 1. Non-empty source diff + no test edits.
/// 2. Smaller diff (fewer lines changed).
/// 3. Passes cheap syntax checks.
/// 4. Earliest candidate (deterministic tie-break).
fn select_frozen_candidate(candidates: &[PerRunResult]) -> &PerRunResult {
    candidates
        .iter()
        .max_by(|a, b| {
            let a_good = a.has_source_edit && !a.has_test_edit;
            let b_good = b.has_source_edit && !b.has_test_edit;
            a_good
                .cmp(&b_good)
                .then_with(|| b.patch_lines.cmp(&a.patch_lines))
                .then_with(|| a.syntax_check_passed.cmp(&b.syntax_check_passed))
                .then_with(|| b.candidate_num.cmp(&a.candidate_num))
        })
        .unwrap()
}

/// Oracle best-of-k selector — **peeks at official metrics**.
///
/// Retained for diagnostics/reporting only (the old promotion behaviour,
/// renamed honestly); the deployable selection comes from
/// [`select_frozen_candidate`].  When at least one candidate has official-eval
/// data and at least one fail-to-pass test was passed, ranking uses those real
/// metrics.  Otherwise it falls back to the proxy-metric ordering.
fn select_oracle_candidate<'a>(
    candidates: &'a [PerRunResult],
    metrics: &BTreeMap<u32, OfficialEvalMetrics>,
) -> &'a PerRunResult {
    let any_f2p_passed = candidates.iter().any(|c| {
        metrics
            .get(&c.candidate_num)
            .map(|m| m.fail_to_pass_passed > 0)
            .unwrap_or(false)
    });

    if any_f2p_passed {
        candidates
            .iter()
            .max_by(|a, b| {
                let ma = metrics.get(&a.candidate_num).cloned().unwrap_or_default();
                let mb = metrics.get(&b.candidate_num).cloned().unwrap_or_default();
                cmp_official_metrics(&ma, &mb)
            })
            .unwrap()
    } else {
        candidates
            .iter()
            .max_by(|a, b| {
                let a_good = a.has_source_edit && !a.has_test_edit;
                let b_good = b.has_source_edit && !b.has_test_edit;
                a_good
                    .cmp(&b_good)
                    .then_with(|| a.syntax_check_passed.cmp(&b.syntax_check_passed))
            })
            .unwrap()
    }
}

/// Strictly parse and validate the per-instance output file produced by the
/// official evaluator, failing closed if the file is missing, non-regular,
/// empty, malformed JSON, or lacks both direct scored keys and a `"tests"` list.
fn try_parse_official_eval_output(
    output_path: &Path,
    inst: &Instance,
) -> Result<OfficialEvalMetrics> {
    match std::fs::symlink_metadata(output_path) {
        Ok(meta) => {
            if meta.file_type().is_symlink() || !meta.file_type().is_file() {
                bail!(
                    "official eval output path is not a regular file: {}",
                    output_path.display()
                );
            }
        }
        Err(e) if e.kind() == std::io::ErrorKind::NotFound => {
            bail!(
                "official eval output file missing: {}",
                output_path.display()
            );
        }
        Err(e) => {
            return Err(e).with_context(|| {
                format!(
                    "inspecting official eval output file {}",
                    output_path.display()
                )
            });
        }
    }

    let content = std::fs::read_to_string(output_path)
        .with_context(|| format!("reading official eval output {}", output_path.display()))?;
    if content.trim().is_empty() {
        bail!(
            "official eval output file is empty: {}",
            output_path.display()
        );
    }
    let value: serde_json::Value = serde_json::from_str(&content).with_context(|| {
        format!(
            "parsing official eval output JSON {}",
            output_path.display()
        )
    })?;
    validate_official_eval_output_json_value(&value, output_path)?;

    let mut metrics = OfficialEvalMetrics::default();

    // If the evaluator already produced scored keys, use them directly.
    if let Some(f2p_p) = value.get("fail_to_pass_passed").and_then(|v| v.as_u64()) {
        if let Some(f2p_t) = value.get("fail_to_pass_total").and_then(|v| v.as_u64()) {
            if let Some(p2p_p) = value.get("pass_to_pass_passed").and_then(|v| v.as_u64()) {
                if let Some(p2p_t) = value.get("pass_to_pass_total").and_then(|v| v.as_u64()) {
                    metrics.fail_to_pass_passed = f2p_p as usize;
                    metrics.fail_to_pass_total = f2p_t as usize;
                    metrics.pass_to_pass_passed = p2p_p as usize;
                    metrics.pass_to_pass_total = p2p_t as usize;
                    metrics.overall_pass = value
                        .get("overall_pass")
                        .and_then(|v| v.as_bool())
                        .unwrap_or(false);
                    return Ok(metrics);
                }
            }
        }
    }

    let Some(tests) = value.get("tests").and_then(|v| v.as_array()) else {
        bail!(
            "official eval output file missing scored metrics and 'tests' array: {}",
            output_path.display()
        );
    };

    let status_map: HashMap<String, String> = tests
        .iter()
        .filter_map(|t| {
            let name = t.get("name")?.as_str()?.to_string();
            let status = t.get("status")?.as_str()?.trim().to_ascii_uppercase();
            Some((name, status))
        })
        .collect();

    let fail_to_pass = super::dataset::coerce_string_list(&inst.fail_to_pass);
    let pass_to_pass_value = inst
        .extra
        .get("pass_to_pass")
        .or_else(|| inst.extra.get("PASS_TO_PASS"))
        .cloned()
        .unwrap_or(serde_json::Value::Null);
    let pass_to_pass = super::dataset::coerce_string_list(&pass_to_pass_value);

    for t in &fail_to_pass {
        metrics.fail_to_pass_total += 1;
        if status_map.get(t).map(|s| s.as_str()) == Some("PASSED") {
            metrics.fail_to_pass_passed += 1;
        }
    }
    for t in &pass_to_pass {
        metrics.pass_to_pass_total += 1;
        if let Some(status) = status_map.get(t) {
            if status == "PASSED" || status == "SKIPPED" {
                metrics.pass_to_pass_passed += 1;
            }
        }
    }
    let total_tests = fail_to_pass.len() + pass_to_pass.len();
    metrics.overall_pass = total_tests > 0
        && metrics.fail_to_pass_passed == metrics.fail_to_pass_total
        && metrics.pass_to_pass_passed == metrics.pass_to_pass_total;

    Ok(metrics)
}

/// Parse the per-instance output file produced by the official evaluator.
///
/// Handles both the raw `{"tests": [...]}` format and an already-scored
/// format that contains `fail_to_pass_passed` / `pass_to_pass_passed` keys.
#[cfg(test)]
fn parse_official_eval_output(output_path: &Path, inst: &Instance) -> OfficialEvalMetrics {
    try_parse_official_eval_output(output_path, inst).unwrap_or_default()
}

/// Run the official evaluator against a single `.pred` file.
///
/// Writes a one-entry `patches.json`, invokes the configured
/// `official_eval_script`, and parses the resulting per-instance output file.
/// Returns `Ok(None)` when the `.pred` file is empty (no evaluator container
/// was executed, so `official_resolved` must remain `None`).
fn evaluate_single_pred(
    opts: &SwebenchProOpts,
    pred_path: &Path,
    inst: &Instance,
    output_dir: &Path,
) -> Result<Option<OfficialEvalMetrics>> {
    if !opts.official_eval_script.is_file() {
        anyhow::bail!(
            "official eval script not found: {} — eval could not run (reported as \
             an error, not a spurious 0-resolved result)",
            opts.official_eval_script.display()
        );
    }
    if !opts.official_eval_raw_sample_path.is_file() {
        anyhow::bail!(
            "official eval raw sample not found: {} — eval could not run",
            opts.official_eval_raw_sample_path.display()
        );
    }
    if !opts.official_eval_scripts_dir.is_dir() {
        anyhow::bail!(
            "official eval scripts dir not found: {} — eval could not run",
            opts.official_eval_scripts_dir.display()
        );
    }
    if !reject_non_regular_pred_if_present(pred_path)? {
        anyhow::bail!(
            "official eval pred file not found: {} — eval could not run",
            pred_path.display()
        );
    }

    let patch = std::fs::read_to_string(pred_path)
        .with_context(|| format!("reading {}", pred_path.display()))?;
    if patch.trim().is_empty() {
        // Empty patch: skip container execution and return None so callers do
        // not fabricate `official_resolved: Some(false)` without an evaluator run.
        return Ok(None);
    }

    ensure_verified_dir(output_dir)?;

    let eval_script = opts
        .official_eval_script
        .canonicalize()
        .with_context(|| format!("resolving {}", opts.official_eval_script.display()))?;
    let raw_sample_path = opts
        .official_eval_raw_sample_path
        .canonicalize()
        .with_context(|| format!("resolving {}", opts.official_eval_raw_sample_path.display()))?;
    let scripts_dir = opts
        .official_eval_scripts_dir
        .canonicalize()
        .with_context(|| format!("resolving {}", opts.official_eval_scripts_dir.display()))?;

    // Build a minimal raw sample containing only this instance when possible.
    let raw_sample_for_eval: PathBuf =
        if raw_sample_path.extension().and_then(|s| s.to_str()) == Some("jsonl") {
            let filtered_path = output_dir.join("raw_sample.jsonl");
            let normalized_path = output_dir.join("raw_sample.normalized.jsonl");
            let data = std::fs::read_to_string(&raw_sample_path)
                .with_context(|| format!("reading {}", raw_sample_path.display()))?;
            let mut kept = String::new();
            for line in data.lines() {
                if line.trim().is_empty() {
                    continue;
                }
                if let Ok(row) = serde_json::from_str::<serde_json::Value>(line) {
                    if row.get("instance_id").and_then(|v| v.as_str())
                        == Some(inst.instance_id.as_str())
                    {
                        kept.push_str(line);
                        kept.push('\n');
                    }
                }
            }
            let source = if kept.is_empty() {
                &raw_sample_path
            } else {
                write_file_atomic_checked(&filtered_path, kept.as_bytes())?;
                &filtered_path
            };
            prepare_official_eval_sample(source, &normalized_path)?
        } else {
            raw_sample_path
        };

    #[derive(Serialize)]
    struct SinglePred {
        instance_id: String,
        patch: String,
        prefix: String,
    }
    let patch_path = output_dir.join("patches.json");
    write_file_atomic_checked(
        &patch_path,
        &serde_json::to_vec_pretty(&vec![SinglePred {
            instance_id: inst.instance_id.clone(),
            patch,
            prefix: "candidate".into(),
        }])?,
    )?;
    let patch_path = patch_path
        .canonicalize()
        .with_context(|| format!("resolving {}", patch_path.display()))?;
    let output_dir = output_dir
        .canonicalize()
        .with_context(|| format!("resolving {}", output_dir.display()))?;

    let eval_results_path = output_dir.join("eval_results.json");
    purge_stale_eval_directory_outputs(
        &output_dir,
        &[(inst.instance_id.clone(), "candidate".to_string())],
    )?;
    let instance_output_dir = output_dir.join(&inst.instance_id);
    let output_file = instance_output_dir.join("candidate_output.json");

    let mut cmd = std::process::Command::new("python3");
    cmd.sanitized_env()
        .arg(&eval_script)
        .arg("--raw_sample_path")
        .arg(&raw_sample_for_eval)
        .arg("--patch_path")
        .arg(&patch_path)
        .arg("--output_dir")
        .arg(&output_dir)
        .arg("--scripts_dir")
        .arg(&scripts_dir)
        .arg("--dockerhub_username")
        .arg(&opts.official_eval_dockerhub_username)
        .arg("--num_workers")
        .arg(opts.official_eval_num_workers.max(1).to_string());
    if opts.official_eval_use_local_docker {
        cmd.arg("--use_local_docker");
    }
    if opts.official_eval_redo {
        cmd.arg("--redo");
    }
    if opts.official_eval_block_network {
        cmd.arg("--block_network");
    }
    if let Some(parent) = eval_script.parent() {
        cmd.current_dir(parent);
    }

    let output = cmd
        .output()
        .with_context(|| format!("spawning {}", eval_script.display()))?;
    if !output.status.success() {
        anyhow::bail!(
            "official eval script failed (exit={:?}): {} — reported as an error, \
             not a spurious 0-resolved result",
            output.status.code(),
            String::from_utf8_lossy(&output.stderr).trim()
        );
    }

    match std::fs::symlink_metadata(&eval_results_path) {
        Ok(_) => {
            let eval_results =
                read_verified_official_eval_results(&eval_results_path, "candidate")?;
            if !eval_results.contains_key(inst.instance_id.as_str()) {
                bail!(
                    "official eval_results.json omitted submitted instance '{}': {}",
                    inst.instance_id,
                    eval_results_path.display()
                );
            }
        }
        Err(e) if e.kind() == std::io::ErrorKind::NotFound => {}
        Err(e) => {
            return Err(e).with_context(|| format!("inspecting {}", eval_results_path.display()));
        }
    }

    match std::fs::symlink_metadata(&instance_output_dir) {
        Ok(_) => {
            crate::session::checkpoint::validate_no_symlink_dir_and_ancestors(&instance_output_dir)
                .with_context(|| {
                    format!(
                        "validating instance eval output directory {}",
                        instance_output_dir.display()
                    )
                })?;
        }
        Err(e) if e.kind() == std::io::ErrorKind::NotFound => {}
        Err(e) => {
            return Err(e).with_context(|| format!("inspecting {}", instance_output_dir.display()));
        }
    }

    try_parse_official_eval_output(&output_file, inst).map(Some)
}

/// Merge the official-eval metrics into an existing `result.json` on disk.
fn merge_official_metrics_into_result(
    result_path: &Path,
    metrics: &OfficialEvalMetrics,
) -> Result<()> {
    let content = std::fs::read_to_string(result_path)
        .with_context(|| format!("reading {}", result_path.display()))?;
    let mut value: serde_json::Value = serde_json::from_str(&content)
        .with_context(|| format!("parsing {}", result_path.display()))?;
    if let Some(obj) = value.as_object_mut() {
        obj.insert(
            "fail_to_pass_passed".into(),
            serde_json::Value::from(metrics.fail_to_pass_passed),
        );
        obj.insert(
            "fail_to_pass_total".into(),
            serde_json::Value::from(metrics.fail_to_pass_total),
        );
        obj.insert(
            "pass_to_pass_passed".into(),
            serde_json::Value::from(metrics.pass_to_pass_passed),
        );
        obj.insert(
            "pass_to_pass_total".into(),
            serde_json::Value::from(metrics.pass_to_pass_total),
        );
        obj.insert(
            "overall_pass".into(),
            serde_json::Value::from(metrics.overall_pass),
        );
    }
    write_json_atomic(result_path, &value)?;
    Ok(())
}

fn diff_path_from_line(line: &str) -> Option<&str> {
    if line.starts_with("diff --git ") {
        return line.find(" b/").map(|b_start| &line[b_start + 3..]);
    }
    if let Some(path) = line.strip_prefix("+++ b/") {
        return Some(path);
    }
    if let Some(path) = line.strip_prefix("--- a/") {
        return Some(path);
    }
    None
}

fn is_test_path(path: &str) -> bool {
    let lower = path.trim_matches('"').to_ascii_lowercase();
    let mut parts = lower.split('/').filter(|part| !part.is_empty());
    if parts
        .clone()
        .any(|part| matches!(part, "test" | "tests" | "__tests__" | "spec" | "specs"))
    {
        return true;
    }

    let basename = parts.next_back().unwrap_or(lower.as_str());
    let stem = basename
        .rsplit_once('.')
        .map(|(stem, _)| stem)
        .unwrap_or(basename);
    stem == "test"
        || stem == "spec"
        || stem.starts_with("test_")
        || stem.starts_with("test-")
        || stem.starts_with("spec_")
        || stem.starts_with("spec-")
        || stem.ends_with("_test")
        || stem.ends_with("-test")
        || stem.ends_with("_spec")
        || stem.ends_with("-spec")
        || basename.contains(".test.")
        || basename.contains(".spec.")
}

/// Parse a git diff and determine whether every modified file is a test file.
fn is_test_only_patch(patch: &str) -> bool {
    let mut has_any_file = false;
    for line in patch.lines() {
        if let Some(path) = diff_path_from_line(line) {
            if !is_test_path(path) {
                return false;
            }
            has_any_file = true;
        }
    }
    has_any_file
}

/// Parse a git diff and determine whether *any* modified file is a test file.
fn has_test_edit_in_patch(patch: &str) -> bool {
    for line in patch.lines() {
        if let Some(path) = diff_path_from_line(line) {
            if is_test_path(path) {
                return true;
            }
        }
    }
    false
}

fn is_source_path(path: &str) -> bool {
    let lower = path.trim_matches('"').to_ascii_lowercase();
    if is_test_path(&lower) {
        return false;
    }
    let Some(ext) = std::path::Path::new(&lower)
        .extension()
        .and_then(|e| e.to_str())
    else {
        return false;
    };
    matches!(
        ext,
        "py" | "js"
            | "jsx"
            | "ts"
            | "tsx"
            | "java"
            | "cs"
            | "c"
            | "cc"
            | "cpp"
            | "cxx"
            | "h"
            | "hh"
            | "hpp"
            | "sql"
            | "go"
            | "swift"
            | "rs"
    )
}

fn has_source_edit_in_patch(patch: &str) -> bool {
    for line in patch.lines() {
        if let Some(path) = diff_path_from_line(line) {
            if is_source_path(path) {
                return true;
            }
        }
    }
    false
}

/// Cheap syntax check: non-empty and no merge-conflict markers.
fn cheap_syntax_check(patch: &str) -> bool {
    let trimmed = patch.trim();
    !trimmed.is_empty()
        && !trimmed.contains("<<<<<<<")
        && !trimmed.contains("=======")
        && !trimmed.contains(">>>>>>>")
}

#[derive(Serialize)]
struct AggregateEntry {
    quant: String,
    instance_id: String,
    trials: u32,
    /// Diagnostic metric: runs that reached the agent and produced a non-empty patch.
    attempted_patch: u32,
    attempted_patch_rate: f64,
    empty_patch_rate: f64,
    test_only_patch_rate: f64,
    source_edit_rate: f64,
    median_wall_secs: f64,
    best_wall_secs: f64,
    /// Trial number whose patch had the most lines (proxy for "biggest attempt").
    best_trial: u32,
    median_patch_lines: f64,
    /// Official Docker eval fields.  These are only meaningful when
    /// `--official-eval --prompt-mode official` was used.
    eval_completed: bool,
    patch_applied: bool,
    f2p_p2p_passed: bool,
    resolved: bool,
    /// `Some(true)` / `Some(false)` ONLY when an official evaluator actually
    /// executed for this pair; `None` (`null`) when no evaluator ran (including
    /// empty patches skipped without invoking the evaluator).
    official_resolved: Option<bool>,
    official_resolution_rate: f64,
    /// First-sample resolution — did the first generated sample resolve?
    /// This is the k=1 baseline, reported separately from pass@1.
    first_sample_resolved: bool,
    /// `pass@1` — did the FROZEN (pre-evaluation) selection resolve?  The
    /// selection never sees official labels, so this is the deployable
    /// success rate.
    pass_at_1: bool,
    /// `pass@k` oracle — did any candidate resolve?  Labelled as upper bound
    /// in the report-level metadata.
    pass_at_k_oracle: bool,
    /// Total candidates in the pool for this pair (selected + raw samples).
    n_candidates: usize,
    /// Total wall-clock seconds spent on all candidates for this pair.
    candidates_wall_secs: f64,
    #[serde(skip_serializing_if = "String::is_empty")]
    eval_error: String,
}

#[derive(Serialize)]
struct AggregateReport {
    generated_at: String,
    total_runs: usize,
    attempted_patch_rate: f64,
    official_eval_completed: bool,
    official_resolution_rate: f64,
    /// First-sample resolution rate — k=1 baseline (first generated sample).
    first_sample_resolution_rate: f64,
    /// `pass@1` — official resolution rate of the FROZEN pre-evaluation
    /// selection per instance.  The selector never sees official labels.
    pass_at_1_rate: f64,
    /// `pass@k` oracle — best of k candidates.  **Upper bound**: may be
    /// proxy-based when official eval was not run on all candidates.
    pass_at_k_oracle_rate: f64,
    /// When `true`, `pass_at_k_oracle_rate` is based on proxy metrics
    /// because not every candidate received an official Docker evaluation.
    pass_at_k_oracle_is_proxy: bool,
    entries: Vec<AggregateEntry>,
}

#[derive(Clone, Debug, Default)]
struct OfficialEvalStatus {
    eval_completed: bool,
    patch_applied: bool,
    f2p_p2p_passed: bool,
    resolved: bool,
    eval_error: String,
}

#[derive(Clone, Debug, Default)]
struct OfficialEvalMap {
    by_pair: BTreeMap<(String, String), OfficialEvalStatus>,
}

fn write_aggregate(
    output: &Path,
    runs: &[PerRunResult],
    official_eval: Option<&OfficialEvalMap>,
) -> Result<()> {
    use super::candidate::{Candidate, CandidatePool, OfficialEvalResult};

    // Group by (quant, instance_id).
    let mut groups: BTreeMap<(String, String), Vec<&PerRunResult>> = BTreeMap::new();
    for r in runs {
        groups
            .entry((r.quant.clone(), r.instance_id.clone()))
            .or_default()
            .push(r);
    }

    let mut entries = Vec::new();
    let mut first_sample_resolved_count = 0usize;
    let mut pass_at_1_count = 0usize;
    let mut pass_at_k_oracle_count = 0usize;
    let mut pass_at_k_oracle_is_proxy = false;
    let evaluated_runs = official_eval.map(|_| best_runs_by_quant_instance(runs));

    for ((quant, instance_id), group_runs) in groups {
        let key = (quant.clone(), instance_id.clone());
        // Separate selected results (candidate_num == 0) from raw candidates.
        let selected: Vec<_> = group_runs.iter().filter(|r| r.candidate_num == 0).collect();
        let total = selected.len() as u32;
        let attempted_patch = selected
            .iter()
            .filter(|r| r.error.is_empty() && r.patch_bytes > 0)
            .count() as u32;
        let empty_patch = selected.iter().filter(|r| r.empty_diff).count() as u32;
        let test_only = selected.iter().filter(|r| r.test_only_patch).count() as u32;
        let source_edit = selected.iter().filter(|r| r.has_source_edit).count() as u32;

        let attempted_patch_rate = if total == 0 {
            0.0
        } else {
            attempted_patch as f64 / total as f64
        };
        let empty_patch_rate = if total == 0 {
            0.0
        } else {
            empty_patch as f64 / total as f64
        };
        let test_only_patch_rate = if total == 0 {
            0.0
        } else {
            test_only as f64 / total as f64
        };
        let source_edit_rate = if total == 0 {
            0.0
        } else {
            source_edit as f64 / total as f64
        };

        let mut walls: Vec<f64> = selected.iter().map(|r| r.wall_secs).collect();
        walls.sort_by(|a, b| a.partial_cmp(b).unwrap_or(std::cmp::Ordering::Equal));
        let median_wall = median_f64(&walls);
        let best_wall = walls.first().copied().unwrap_or(0.0);

        let best_trial = selected
            .iter()
            .max_by_key(|r| r.patch_lines)
            .map(|r| r.trial)
            .unwrap_or(0);

        let mut lines: Vec<f64> = selected.iter().map(|r| r.patch_lines as f64).collect();
        lines.sort_by(|a, b| a.partial_cmp(b).unwrap_or(std::cmp::Ordering::Equal));
        let median_patch_lines = median_f64(&lines);

        let official = official_eval
            .and_then(|m| m.by_pair.get(&key))
            .cloned()
            .unwrap_or_default();
        let evaluated_run = evaluated_runs.as_ref().and_then(|m| m.get(&key).copied());

        // Build CandidatePool from *all* runs (selected + candidates) for this pair.
        let candidates: Vec<Candidate> = group_runs
            .iter()
            .map(|r| {
                let patch = std::fs::read_to_string(&r.pred_path).unwrap_or_default();
                let is_empty_patch =
                    r.empty_diff || (r.patch_bytes == 0 && patch.trim().is_empty());
                // Prefer the per-candidate label recorded at generation time;
                // fall back to the trial-level official eval map (which only
                // covers the promoted frozen selection) for older result files.
                // Never fabricate an OfficialEvalResult when no evaluator ran
                // (empty patch or `official.eval_completed == false`).
                let oe = if is_empty_patch {
                    None
                } else {
                    r.official_resolved
                        .map(|resolved| OfficialEvalResult { resolved })
                        .or(match (official_eval, evaluated_run) {
                            (Some(_), Some(evaluated))
                                if official.eval_completed
                                    && evaluated.trial == r.trial
                                    && evaluated.candidate_num == r.candidate_num =>
                            {
                                Some(OfficialEvalResult {
                                    resolved: official.resolved,
                                })
                            }
                            _ => None,
                        })
                };
                Candidate {
                    trial: r.trial,
                    candidate_num: r.candidate_num,
                    patch,
                    patch_bytes: r.patch_bytes,
                    patch_lines: r.patch_lines,
                    has_source_edit: r.has_source_edit,
                    has_test_edit: r.has_test_edit,
                    syntax_check_passed: r.syntax_check_passed,
                    test_results: None,
                    official_eval: oe,
                }
            })
            .collect();
        let n_candidates = candidates.len();
        let candidates_wall_secs: f64 = group_runs.iter().map(|r| r.wall_secs).sum();
        let pool = CandidatePool::new(candidates);
        let entry_official_resolved = if official.eval_completed {
            Some(official.resolved)
        } else {
            pool.select_frozen()
                .and_then(|c| c.official_eval.as_ref())
                .map(|e| e.resolved)
        };
        let first_sample_resolved = pool.first_sample_resolved();
        let pass_at_1 = pool.pass_at_1();
        let pass_at_k_oracle = pool.pass_at_k_oracle();
        if pass_at_k_oracle && !pool.has_any_official_eval() {
            pass_at_k_oracle_is_proxy = true;
        }
        if first_sample_resolved {
            first_sample_resolved_count += 1;
        }
        if pass_at_1 {
            pass_at_1_count += 1;
        }
        if pass_at_k_oracle {
            pass_at_k_oracle_count += 1;
        }

        entries.push(AggregateEntry {
            quant,
            instance_id,
            trials: total,
            attempted_patch,
            attempted_patch_rate,
            empty_patch_rate,
            test_only_patch_rate,
            source_edit_rate,
            median_wall_secs: median_wall,
            best_wall_secs: best_wall,
            best_trial,
            median_patch_lines,
            eval_completed: official.eval_completed,
            patch_applied: official.patch_applied,
            f2p_p2p_passed: official.f2p_p2p_passed,
            resolved: official.resolved,
            official_resolved: entry_official_resolved,
            official_resolution_rate: if official.eval_completed && official.resolved {
                1.0
            } else {
                0.0
            },
            first_sample_resolved,
            pass_at_1,
            pass_at_k_oracle,
            n_candidates,
            candidates_wall_secs,
            eval_error: official.eval_error,
        });
    }

    let attempted_patch_total = runs
        .iter()
        .filter(|r| r.candidate_num == 0)
        .filter(|r| r.error.is_empty() && r.patch_bytes > 0)
        .count();
    let selected_count = runs.iter().filter(|r| r.candidate_num == 0).count();
    let attempted_patch_rate = if selected_count == 0 {
        0.0
    } else {
        attempted_patch_total as f64 / selected_count as f64
    };

    let submitted_best = best_runs_by_quant_instance(runs);
    let official_eval_completed = official_eval
        .map(|m| {
            !m.by_pair.is_empty()
                && m.by_pair.values().all(|s| s.eval_completed)
                && submitted_best.keys().all(|key| {
                    m.by_pair
                        .get(key)
                        .is_some_and(|status| status.eval_completed)
                })
        })
        .unwrap_or(false);
    let official_resolution_rate = official_eval
        .map(|m| {
            if m.by_pair.is_empty() {
                0.0
            } else {
                m.by_pair.values().filter(|s| s.resolved).count() as f64 / m.by_pair.len() as f64
            }
        })
        .unwrap_or(0.0);

    let n_instances = entries.len().max(1);
    let report = AggregateReport {
        generated_at: Utc::now().to_rfc3339(),
        total_runs: runs.len(),
        attempted_patch_rate,
        official_eval_completed,
        official_resolution_rate,
        first_sample_resolution_rate: first_sample_resolved_count as f64 / n_instances as f64,
        pass_at_1_rate: pass_at_1_count as f64 / n_instances as f64,
        pass_at_k_oracle_rate: pass_at_k_oracle_count as f64 / n_instances as f64,
        pass_at_k_oracle_is_proxy,
        entries,
    };
    write_json_atomic(&output.join("aggregate.json"), &report)?;
    Ok(())
}

fn median_f64(sorted: &[f64]) -> f64 {
    if sorted.is_empty() {
        return 0.0;
    }
    let n = sorted.len();
    if n.is_multiple_of(2) {
        (sorted[n / 2 - 1] + sorted[n / 2]) / 2.0
    } else {
        sorted[n / 2]
    }
}

fn best_runs_by_quant_instance(runs: &[PerRunResult]) -> BTreeMap<(String, String), &PerRunResult> {
    let mut best: BTreeMap<(String, String), &PerRunResult> = BTreeMap::new();
    for r in runs {
        if r.candidate_num > 0 || !r.error.is_empty() || r.patch_bytes == 0 || r.empty_diff {
            continue; // candidates/infra failures/empty patches are not promoted to patches.json
        }
        let key = (r.quant.clone(), r.instance_id.clone());
        match best.get(&key) {
            // Prefer the first successful non-empty run; use earliest trial as a
            // neutral tie-breaker instead of rewarding larger patches.
            Some(existing) if existing.trial <= r.trial => {}
            _ => {
                best.insert(key, r);
            }
        }
    }
    best
}

/// Write a `patches.json` ready to feed into `swe_bench_pro_eval.py`.
///
/// Picks the first successful non-empty non-candidate patch per (quant ×
/// instance), using the earliest completed trial as a neutral tie-breaker.
fn write_patches_json(opts: &SwebenchProOpts, runs: &[PerRunResult]) -> Result<()> {
    #[derive(Serialize)]
    struct Pred {
        instance_id: String,
        patch: String,
        prefix: String,
        model_name_or_path: String,
        model_patch: String,
        trial: u32,
    }

    let best = best_runs_by_quant_instance(runs);

    let mut preds = Vec::new();
    for ((quant, instance_id), r) in best {
        let patch = std::fs::read_to_string(&r.pred_path).unwrap_or_default();
        preds.push(Pred {
            instance_id,
            patch: patch.clone(),
            prefix: quant.clone(),
            model_name_or_path: quant,
            model_patch: patch,
            trial: r.trial,
        });
    }

    write_json_atomic(&opts.output.join("patches.json"), &preds)?;
    Ok(())
}

/// Run the official SWE-bench Pro Docker eval script against the generated
/// per-quant `patches.json` files.  The evaluator's `eval_results.json` is
/// keyed only by instance_id, so running each quant separately avoids collisions
/// when the same instance appears for multiple quants.
fn run_official_eval(opts: &SwebenchProOpts, runs: &[PerRunResult]) -> Result<OfficialEvalMap> {
    #[derive(Serialize)]
    struct Pred {
        instance_id: String,
        patch: String,
        prefix: String,
    }

    #[derive(Serialize)]
    struct OfficialEvalQuantSummary {
        quant: String,
        eval_dir: PathBuf,
        patch_path: PathBuf,
        exit_code: Option<i32>,
        eval_completed: bool,
        submitted: usize,
        evaluated: usize,
        resolved: usize,
        eval_error: String,
    }

    if !opts.official_eval_script.is_file() {
        bail!(
            "official eval script not found: {}",
            opts.official_eval_script.display()
        );
    }
    if !opts.official_eval_raw_sample_path.is_file() {
        bail!(
            "official eval raw sample not found: {}",
            opts.official_eval_raw_sample_path.display()
        );
    }
    if !opts.official_eval_scripts_dir.is_dir() {
        bail!(
            "official eval scripts dir not found: {}",
            opts.official_eval_scripts_dir.display()
        );
    }

    let eval_script = opts
        .official_eval_script
        .canonicalize()
        .with_context(|| format!("resolving {}", opts.official_eval_script.display()))?;
    let raw_sample_path = opts
        .official_eval_raw_sample_path
        .canonicalize()
        .with_context(|| format!("resolving {}", opts.official_eval_raw_sample_path.display()))?;
    let scripts_dir = opts
        .official_eval_scripts_dir
        .canonicalize()
        .with_context(|| format!("resolving {}", opts.official_eval_scripts_dir.display()))?;
    let output_root = absolute_path(&opts.output)?;

    let best = best_runs_by_quant_instance(runs);
    let mut by_quant: BTreeMap<String, Vec<&PerRunResult>> = BTreeMap::new();
    for ((quant, _instance_id), run) in best {
        by_quant.entry(quant).or_default().push(run);
    }

    let eval_root = output_root.join("eval");
    ensure_verified_dir(&eval_root)?;
    let normalized_raw_sample_path = prepare_official_eval_sample(
        &raw_sample_path,
        &eval_root.join("raw_sample.normalized.jsonl"),
    )?;

    let write_summary = |summaries: &[OfficialEvalQuantSummary]| -> Result<()> {
        let all_completed = !summaries.is_empty() && summaries.iter().all(|s| s.eval_completed);
        let total_submitted: usize = summaries.iter().map(|s| s.submitted).sum();
        let total_evaluated: usize = summaries.iter().map(|s| s.evaluated).sum();
        let total_resolved: usize = summaries.iter().map(|s| s.resolved).sum();
        let official_resolution_rate = if !all_completed || total_submitted == 0 {
            0.0
        } else {
            total_resolved as f64 / total_submitted as f64
        };
        write_file_atomic_checked(
            &eval_root.join("official_eval_summary.json"),
            &serde_json::to_vec_pretty(&json!({
                "generated_at": Utc::now().to_rfc3339(),
                "eval_completed": all_completed,
                "total_submitted": total_submitted,
                "total_evaluated": total_evaluated,
                "total_resolved": total_resolved,
                "official_resolution_rate": official_resolution_rate,
                "quants": summaries,
            }))?,
        )
    };

    let mut statuses = OfficialEvalMap::default();
    let mut summaries = Vec::new();
    eprintln!("  → running official eval per quant...");

    for (quant, quant_runs) in by_quant {
        let safe_quant = safe_path_component(&quant);
        let eval_dir = eval_root.join(&safe_quant).join("trial_best");
        ensure_verified_dir(&eval_dir)?;
        let patch_path = eval_dir.join("patches.json");

        let mut preds = Vec::new();
        for run in &quant_runs {
            if !reject_non_regular_pred_if_present(&run.pred_path)? {
                let err = anyhow::anyhow!(
                    "official eval pred file not found for quant '{}' instance '{}': {}",
                    quant,
                    run.instance_id,
                    run.pred_path.display()
                );
                summaries.push(OfficialEvalQuantSummary {
                    quant,
                    eval_dir,
                    patch_path,
                    exit_code: None,
                    eval_completed: false,
                    submitted: quant_runs.len(),
                    evaluated: 0,
                    resolved: 0,
                    eval_error: err.to_string(),
                });
                let _ = write_summary(&summaries);
                return Err(err);
            }
            let patch = std::fs::read_to_string(&run.pred_path)
                .with_context(|| format!("reading {}", run.pred_path.display()))?;
            preds.push(Pred {
                instance_id: run.instance_id.clone(),
                patch,
                prefix: safe_quant.clone(),
            });
        }
        write_file_atomic_checked(&patch_path, &serde_json::to_vec_pretty(&preds)?)?;
        let patch_path = patch_path
            .canonicalize()
            .with_context(|| format!("resolving {}", patch_path.display()))?;
        let eval_dir = eval_dir
            .canonicalize()
            .with_context(|| format!("resolving {}", eval_dir.display()))?;

        let eval_results_path = eval_dir.join("eval_results.json");
        let expected_pairs: Vec<(String, String)> = preds
            .iter()
            .map(|p| (p.instance_id.clone(), p.prefix.clone()))
            .collect();
        if let Err(err) = purge_stale_eval_directory_outputs(&eval_dir, &expected_pairs) {
            summaries.push(OfficialEvalQuantSummary {
                quant,
                eval_dir,
                patch_path,
                exit_code: None,
                eval_completed: false,
                submitted: quant_runs.len(),
                evaluated: 0,
                resolved: 0,
                eval_error: err.to_string(),
            });
            let _ = write_summary(&summaries);
            return Err(err);
        }

        let mut cmd = std::process::Command::new("python3");
        cmd.sanitized_env()
            .arg(&eval_script)
            .arg("--raw_sample_path")
            .arg(&normalized_raw_sample_path)
            .arg("--patch_path")
            .arg(&patch_path)
            .arg("--output_dir")
            .arg(&eval_dir)
            .arg("--scripts_dir")
            .arg(&scripts_dir)
            .arg("--dockerhub_username")
            .arg(&opts.official_eval_dockerhub_username)
            .arg("--num_workers")
            .arg(opts.official_eval_num_workers.max(1).to_string());
        if opts.official_eval_use_local_docker {
            cmd.arg("--use_local_docker");
        }
        if opts.official_eval_redo {
            cmd.arg("--redo");
        }
        if opts.official_eval_block_network {
            cmd.arg("--block_network");
        }
        if let Some(parent) = eval_script.parent() {
            cmd.current_dir(parent);
        }

        let output = cmd
            .output()
            .with_context(|| format!("spawning {}", eval_script.display()))?;
        let exit_code = output.status.code();
        let eval_error = if output.status.success() {
            String::new()
        } else {
            String::from_utf8_lossy(&output.stderr).trim().to_string()
        };
        write_file_atomic_checked(
            &eval_dir.join("eval_invocation.json"),
            &serde_json::to_vec_pretty(&json!({
                "script": &opts.official_eval_script,
                "resolved_script": &eval_script,
                "raw_sample_path": &normalized_raw_sample_path,
                "original_raw_sample_path": &raw_sample_path,
                "patch_path": &patch_path,
                "output_dir": &eval_dir,
                "scripts_dir": &scripts_dir,
                "dockerhub_username": opts.official_eval_dockerhub_username,
                "num_workers": opts.official_eval_num_workers.max(1),
                "use_local_docker": opts.official_eval_use_local_docker,
                "redo": opts.official_eval_redo,
                "exit_code": exit_code,
                "stdout": String::from_utf8_lossy(&output.stdout),
                "stderr": String::from_utf8_lossy(&output.stderr),
            }))?,
        )?;

        let parsed_eval_results: Result<BTreeMap<String, bool>> = if !output.status.success() {
            Err(anyhow::anyhow!(
                "official eval script failed for quant '{}' (exit={:?}): {}",
                quant,
                exit_code,
                if eval_error.is_empty() {
                    "non-zero exit status"
                } else {
                    eval_error.as_str()
                }
            ))
        } else {
            read_verified_official_eval_results(&eval_results_path, &quant)
        };

        let eval_results = match parsed_eval_results {
            Ok(results) => results,
            Err(err) => {
                let err_msg = err.to_string();
                summaries.push(OfficialEvalQuantSummary {
                    quant,
                    eval_dir,
                    patch_path,
                    exit_code,
                    eval_completed: false,
                    submitted: quant_runs.len(),
                    evaluated: 0,
                    resolved: 0,
                    eval_error: err_msg,
                });
                let _ = write_summary(&summaries);
                return Err(err);
            }
        };

        let mut missing_instances = Vec::new();
        let mut missing_fresh_output_instances = Vec::new();
        let mut evaluated_submitted = 0usize;
        let mut resolved_submitted = 0usize;
        for run in &quant_runs {
            if let Some(&resolved) = eval_results.get(run.instance_id.as_str()) {
                match verify_fresh_instance_eval_output(&eval_dir, &run.instance_id, &safe_quant) {
                    Ok(_) => {
                        evaluated_submitted += 1;
                        if resolved {
                            resolved_submitted += 1;
                        }
                        statuses.by_pair.insert(
                            (quant.clone(), run.instance_id.clone()),
                            OfficialEvalStatus {
                                eval_completed: true,
                                patch_applied: true,
                                f2p_p2p_passed: resolved,
                                resolved,
                                eval_error: String::new(),
                            },
                        );
                    }
                    Err(out_err) => {
                        let err_msg = format!("{out_err:#}");
                        missing_fresh_output_instances
                            .push(format!("{} ({err_msg})", run.instance_id));
                        statuses.by_pair.insert(
                            (quant.clone(), run.instance_id.clone()),
                            OfficialEvalStatus {
                                eval_completed: false,
                                patch_applied: false,
                                f2p_p2p_passed: false,
                                resolved: false,
                                eval_error: err_msg,
                            },
                        );
                    }
                }
            } else {
                missing_instances.push(run.instance_id.clone());
                statuses.by_pair.insert(
                    (quant.clone(), run.instance_id.clone()),
                    OfficialEvalStatus {
                        eval_completed: false,
                        patch_applied: false,
                        f2p_p2p_passed: false,
                        resolved: false,
                        eval_error: format!(
                            "instance '{}' missing from official eval_results.json",
                            run.instance_id
                        ),
                    },
                );
            }
        }

        if !missing_instances.is_empty() || !missing_fresh_output_instances.is_empty() {
            let mut reasons = Vec::new();
            if !missing_instances.is_empty() {
                reasons.push(format!(
                    "official eval_results.json for quant '{}' omitted {} submitted instance(s): {}",
                    quant,
                    missing_instances.len(),
                    missing_instances.join(", ")
                ));
            }
            if !missing_fresh_output_instances.is_empty() {
                reasons.push(format!(
                    "official eval for quant '{}' produced no fresh per-instance output file for {} instance(s): {}",
                    quant,
                    missing_fresh_output_instances.len(),
                    missing_fresh_output_instances.join("; ")
                ));
            }
            let err = anyhow::anyhow!("{}", reasons.join(" | "));
            summaries.push(OfficialEvalQuantSummary {
                quant,
                eval_dir,
                patch_path,
                exit_code,
                eval_completed: false,
                submitted: quant_runs.len(),
                evaluated: evaluated_submitted,
                resolved: resolved_submitted,
                eval_error: err.to_string(),
            });
            let _ = write_summary(&summaries);
            return Err(err);
        }

        summaries.push(OfficialEvalQuantSummary {
            quant,
            eval_dir,
            patch_path,
            exit_code,
            eval_completed: true,
            submitted: quant_runs.len(),
            evaluated: evaluated_submitted,
            resolved: resolved_submitted,
            eval_error,
        });
    }

    write_summary(&summaries)?;

    Ok(statuses)
}

fn read_verified_official_eval_results(
    eval_results_path: &Path,
    quant: &str,
) -> Result<BTreeMap<String, bool>> {
    match std::fs::symlink_metadata(eval_results_path) {
        Ok(meta) => {
            if meta.file_type().is_symlink() || !meta.file_type().is_file() {
                bail!(
                    "official eval output path is not a regular file for quant '{}': {}",
                    quant,
                    eval_results_path.display()
                );
            }
        }
        Err(e) if e.kind() == std::io::ErrorKind::NotFound => {
            bail!(
                "official eval output file missing for quant '{}': {}",
                quant,
                eval_results_path.display()
            );
        }
        Err(e) => {
            return Err(e).with_context(|| {
                format!(
                    "inspecting official eval output file for quant '{}': {}",
                    quant,
                    eval_results_path.display()
                )
            });
        }
    }

    let raw = std::fs::read_to_string(eval_results_path).with_context(|| {
        format!(
            "reading official eval output file for quant '{}': {}",
            quant,
            eval_results_path.display()
        )
    })?;
    if raw.trim().is_empty() {
        bail!(
            "official eval output file is empty for quant '{}': {}",
            quant,
            eval_results_path.display()
        );
    }

    let parsed: BTreeMap<String, bool> = serde_json::from_str(&raw).with_context(|| {
        format!(
            "parsing official eval output JSON for quant '{}': {}",
            quant,
            eval_results_path.display()
        )
    })?;
    if parsed.is_empty() {
        bail!(
            "official eval output file contained 0 evaluated instances for quant '{}': {}",
            quant,
            eval_results_path.display()
        );
    }
    Ok(parsed)
}

fn safe_path_component(s: &str) -> String {
    s.chars()
        .map(|c| {
            if c.is_ascii_alphanumeric() || c == '-' || c == '_' || c == '.' {
                c
            } else {
                '_'
            }
        })
        .collect()
}

fn absolute_path(path: &Path) -> Result<PathBuf> {
    if path.is_absolute() {
        Ok(path.to_path_buf())
    } else {
        Ok(std::env::current_dir()?.join(path))
    }
}

fn prepare_official_eval_sample(input: &Path, output: &Path) -> Result<PathBuf> {
    if input.extension().and_then(|s| s.to_str()) != Some("jsonl") {
        return Ok(input.to_path_buf());
    }

    let data = std::fs::read_to_string(input)
        .with_context(|| format!("reading raw sample {}", input.display()))?;
    let mut normalized = String::new();
    for (line_idx, line) in data.lines().enumerate() {
        if line.trim().is_empty() {
            continue;
        }
        let mut row: serde_json::Value = serde_json::from_str(line).with_context(|| {
            format!(
                "parsing raw sample {} line {}",
                input.display(),
                line_idx + 1
            )
        })?;
        if let Some(obj) = row.as_object_mut() {
            normalize_eval_test_list(obj, "fail_to_pass", "FAIL_TO_PASS");
            normalize_eval_test_list(obj, "pass_to_pass", "PASS_TO_PASS");
        }
        normalized.push_str(&serde_json::to_string(&row)?);
        normalized.push('\n');
    }

    if let Some(parent) = output.parent().filter(|p| !p.as_os_str().is_empty()) {
        ensure_verified_dir(parent)?;
    }
    write_file_atomic_checked(output, normalized.as_bytes())
        .with_context(|| format!("writing normalized raw sample {}", output.display()))?;
    output
        .canonicalize()
        .with_context(|| format!("resolving {}", output.display()))
}

fn normalize_eval_test_list(
    obj: &mut serde_json::Map<String, serde_json::Value>,
    lower_key: &str,
    upper_key: &str,
) {
    let value = obj
        .get(lower_key)
        .cloned()
        .or_else(|| obj.get(upper_key).cloned())
        .unwrap_or(serde_json::Value::Null);
    obj.insert(
        lower_key.to_string(),
        serde_json::Value::String(eval_list_literal(&value)),
    );
}

fn eval_list_literal(value: &serde_json::Value) -> String {
    match value {
        serde_json::Value::String(s) if s.trim().is_empty() => "[]".to_string(),
        serde_json::Value::String(s) => s.clone(),
        serde_json::Value::Array(_) => {
            serde_json::to_string(value).unwrap_or_else(|_| "[]".to_string())
        }
        serde_json::Value::Null => "[]".to_string(),
        other => serde_json::to_string(other).unwrap_or_else(|_| "[]".to_string()),
    }
}

#[cfg(test)]
#[path = "../../../tests/unit/bench_harness/swebench_pro/runner/runner_test.rs"]
mod tests;

#[cfg(all(test, unix))]
mod symlink_safety_tests {
    use super::*;
    use std::os::unix::fs::symlink;

    fn sample_instance() -> Instance {
        Instance {
            instance_id: "demo-1".into(),
            repo: "octocat/hello-world".into(),
            base_commit: "deadbeef".into(),
            problem_statement: "fix bug".into(),
            fail_to_pass: serde_json::json!([]),
            selected_test_files_to_run: serde_json::json!([]),
            repo_language: Some("python".into()),
            extra: Default::default(),
        }
    }

    fn sample_quant() -> QuantSpec {
        use super::super::catalog::{BackendProfile, ThinkingPolicy};
        QuantSpec {
            label: "q1".into(),
            gguf: "test.gguf".into(),
            alias: "q1".into(),
            mmproj: "mmproj.gguf".into(),
            name: "Q1".into(),
            ctx: 65_536,
            max_parallel: 1,
            kv_cache_type: "q8_0".into(),
            tensor_split: None,
            temperature: 0.7,
            thinking_policy: ThinkingPolicy::Disable,
            backend: BackendProfile::LlamaCpp,
        }
    }

    fn sample_opts(output: PathBuf) -> SwebenchProOpts {
        SwebenchProOpts {
            quants: vec!["q1".into()],
            instance_ids: vec![],
            instances: 1,
            scenario_timeout: Duration::from_secs(1),
            ctx: 65_536,
            parallel: 1,
            concurrency: 1,
            trials: 1,
            candidates: 1,
            output,
            selfware_bin: PathBuf::from("/usr/bin/true"),
            skip_existing: false,
            llama_opts: LlamaServerOpts::default(),
            endpoint: Some("http://127.0.0.1:8000/v1".into()),
            instances_jsonl: None,
            prompt_mode: "official".into(),
            prompt_profile: "swebench_pro".into(),
            official_eval: false,
            official_eval_script: PathBuf::from("eval.py"),
            official_eval_raw_sample_path: PathBuf::from("sample.jsonl"),
            official_eval_scripts_dir: PathBuf::from("scripts"),
            official_eval_dockerhub_username: "local".into(),
            official_eval_num_workers: 1,
            official_eval_use_local_docker: true,
            official_eval_redo: true,
            official_eval_block_network: false,
            resume: false,
            force_rerun: false,
        }
    }

    #[test]
    fn runner_writers_reject_planted_pred_symlinks_and_ancestor_symlinks() {
        let tmp = tempfile::tempdir().unwrap();
        let outside_dir = tmp.path().join("outside_dir");
        std::fs::create_dir(&outside_dir).unwrap();
        let outside_file = tmp.path().join("outside_sentinel.pred");
        std::fs::write(&outside_file, b"OUTSIDE_PRED_SENTINEL").unwrap();

        let sym_anc = tmp.path().join("sym_anc");
        symlink(&outside_dir, &sym_anc).unwrap();

        let inst = sample_instance();
        let spec = sample_quant();

        // 1. record_boot_failure under symlinked output ancestor -> fails before create_dir_all.
        let bad_opts = sample_opts(sym_anc.join("sweep"));
        assert!(record_boot_failure(&bad_opts, &spec, &inst, 1, "boom").is_err());
        assert!(!outside_dir.join("sweep").exists());

        // 2. Planted .pred symlink (existing target and dangling target) -> fails closed.
        let real_out = tmp.path().join("real_out");
        let trial_dir = trial_dir_for(&real_out, &spec.label, &inst.instance_id, 1);
        std::fs::create_dir_all(&trial_dir).unwrap();
        let planted_pred = trial_dir.join("demo-1.pred");
        symlink(&outside_file, &planted_pred).unwrap();
        let real_opts = sample_opts(real_out.clone());
        assert!(record_boot_failure(&real_opts, &spec, &inst, 1, "boom").is_err());
        assert_eq!(
            std::fs::read(&outside_file).unwrap(),
            b"OUTSIDE_PRED_SENTINEL"
        );

        std::fs::remove_file(&planted_pred).unwrap();
        let dangling_target = outside_dir.join("dangling_created.pred");
        symlink(&dangling_target, &planted_pred).unwrap();
        assert!(record_boot_failure(&real_opts, &spec, &inst, 1, "boom").is_err());
        assert!(!dangling_target.exists());

        // 3. prepare_official_eval_sample rejects ancestor symlinks and planted file symlinks.
        let sample_in = tmp.path().join("sample.jsonl");
        std::fs::write(&sample_in, "{\"instance_id\":\"demo-1\"}\n").unwrap();
        assert!(
            prepare_official_eval_sample(&sample_in, &sym_anc.join("eval").join("norm.jsonl"))
                .is_err()
        );
        assert!(!outside_dir.join("eval").exists());

        let planted_norm = tmp.path().join("planted_norm.jsonl");
        symlink(&outside_file, &planted_norm).unwrap();
        assert!(prepare_official_eval_sample(&sample_in, &planted_norm).is_err());
        assert_eq!(
            std::fs::read(&outside_file).unwrap(),
            b"OUTSIDE_PRED_SENTINEL"
        );
    }

    #[test]
    fn a_p2_21_run_swebench_pro_refuses_remote_endpoint_in_offline_mode() {
        let tmp = tempfile::tempdir().unwrap();
        let _offline = crate::boot::offline_fallback::ScopedProcessOfflineMode::enter(true);
        let mut opts = sample_opts(tmp.path().join("out"));
        opts.endpoint = Some("https://api.example.com/v1".to_string());
        let err = run_swebench_pro(opts)
            .expect_err("remote swebench_pro endpoint must fail closed in --offline mode");
        assert!(
            err.to_string().contains("offline_egress_blocked"),
            "unexpected err: {err}"
        );
    }

    #[test]
    fn run_swebench_pro_fails_closed_on_boot_failure_while_retaining_aggregate_telemetry() {
        let tmp = tempfile::tempdir().unwrap();
        let out_dir = tmp.path().join("boot_fail_out");
        let instances_path = tmp.path().join("instances.jsonl");
        std::fs::write(
            &instances_path,
            "{\"instance_id\":\"demo-1\",\"repo\":\"octocat/hello-world\",\"base_commit\":\"deadbeef\",\"problem_statement\":\"fix bug\"}\n",
        )
        .unwrap();

        let quant_label = "Qwen3.6-27B-HauhauCS-IQ2_M".to_string();
        let mut opts = sample_opts(out_dir.clone());
        opts.quants = vec![quant_label.clone()];
        opts.endpoint = None; // Force LlamaServer::boot path
        opts.instances_jsonl = Some(instances_path);
        opts.llama_opts.port = 59487;
        opts.llama_opts.models_dir = tmp.path().join("nonexistent_models_dir");
        opts.llama_opts.binary = tmp.path().join("nonexistent_llama_server");

        let err = run_swebench_pro(opts)
            .expect_err("boot failure must fail closed with Err instead of printing DONE");
        let msg = format!("{err:#}");
        assert!(
            msg.contains("boot/infrastructure failure"),
            "expected boot/infrastructure failure message, got: {msg}"
        );

        // Failure telemetry MUST be retained on disk per AGENTS.md Rule 3.
        let agg_path = out_dir.join("aggregate.json");
        assert!(
            agg_path.is_file(),
            "aggregate.json telemetry must be retained"
        );
        let agg: serde_json::Value =
            serde_json::from_slice(&std::fs::read(&agg_path).unwrap()).unwrap();
        assert_eq!(agg["total_runs"], 1);
        assert_eq!(agg["attempted_patch_rate"], 0.0);

        let manifest = SweepManifest::load(&out_dir.join("manifest.json")).unwrap();
        assert_eq!(manifest.trials.len(), 1);
        assert_eq!(manifest.trials[0].state, TrialState::BootFailed);

        let res_path = trial_dir_for(&out_dir, &quant_label, "demo-1", 1).join("result.json");
        let res: PerRunResult = serde_json::from_slice(&std::fs::read(&res_path).unwrap()).unwrap();
        assert_eq!(res.exit_code, -2);
        assert!(res.error.starts_with("boot failed:"));
    }

    #[test]
    fn run_swebench_pro_and_official_eval_fail_closed_when_eval_output_file_missing_or_corrupt() {
        let tmp = tempfile::tempdir().unwrap();
        let out_dir = tmp.path().join("eval_fail_out");
        let instances_path = tmp.path().join("instances.jsonl");
        std::fs::write(
            &instances_path,
            "{\"instance_id\":\"demo-1\",\"repo\":\"octocat/hello-world\",\"base_commit\":\"deadbeef\",\"problem_statement\":\"fix bug\",\"fail_to_pass\":[\"test_x\"]}\n",
        )
        .unwrap();
        let scripts_dir = tmp.path().join("eval_scripts");
        std::fs::create_dir_all(&scripts_dir).unwrap();

        // Eval script that exits 0 WITHOUT producing eval_results.json or candidate_output.json.
        let noop_eval_script = tmp.path().join("noop_eval.py");
        std::fs::write(&noop_eval_script, "import sys\nsys.exit(0)\n").unwrap();

        let quant_label = "Qwen3.6-27B-HauhauCS-IQ2_M".to_string();
        let mut opts = sample_opts(out_dir.clone());
        opts.quants = vec![quant_label.clone()];
        opts.instances_jsonl = Some(instances_path.clone());
        opts.prompt_mode = "official".into();
        opts.official_eval = true;
        opts.official_eval_script = noop_eval_script.clone();
        opts.official_eval_raw_sample_path = instances_path.clone();
        opts.official_eval_scripts_dir = scripts_dir.clone();

        // Pre-seed a PatchCaptured trial with a non-empty patch so run_swebench_pro
        // skips agent execution and runs `run_official_eval` directly.
        let trial_dir = trial_dir_for(&out_dir, &quant_label, "demo-1", 1);
        std::fs::create_dir_all(&trial_dir).unwrap();
        let pred_path = trial_dir.join("demo-1.pred");
        std::fs::write(
            &pred_path,
            "diff --git a/src/app.py b/src/app.py\n--- a/src/app.py\n+++ b/src/app.py\n@@ -1 +1 @@\n-old\n+new\n",
        )
        .unwrap();
        let seeded_result = PerRunResult {
            instance_id: "demo-1".into(),
            quant: quant_label.clone(),
            trial: 1,
            exit_code: 0,
            timed_out: false,
            wall_secs: 1.5,
            patch_lines: 6,
            patch_bytes: 94,
            pred_path: pred_path.clone(),
            error: String::new(),
            empty_diff: false,
            test_only_patch: false,
            has_source_edit: true,
            has_test_edit: false,
            syntax_check_passed: true,
            candidate_num: 0,
            official_resolved: None,
        };
        write_json_atomic(&trial_dir.join("result.json"), &seeded_result).unwrap();

        let inst = sample_instance();
        let mut seeded_manifest = create_manifest(
            &opts,
            std::slice::from_ref(&quant_label),
            std::slice::from_ref(&inst),
            1,
        )
        .unwrap();
        update_manifest_entry(
            &mut seeded_manifest,
            &quant_label,
            "demo-1",
            1,
            TrialState::PatchCaptured,
            None,
            Some(pred_path.clone()),
            Some(trial_dir.join("result.json")),
        );
        seeded_manifest
            .write_atomic(&out_dir.join("manifest.json"))
            .unwrap();

        // 1. Missing eval_results.json (script exited 0 without creating output) -> Err,
        //    manifest stays PatchCaptured (NOT Evaluated), aggregate.json retained.
        let err = run_swebench_pro(opts.clone())
            .expect_err("missing official eval_results.json must fail closed");
        assert!(
            format!("{err:#}").contains("official eval output file missing"),
            "unexpected err: {err:#}"
        );
        let manifest_after = SweepManifest::load(&out_dir.join("manifest.json")).unwrap();
        assert_eq!(
            manifest_after.trials[0].state,
            TrialState::PatchCaptured,
            "must NOT mark PatchCaptured trial as Evaluated when official eval output was missing"
        );
        let agg: serde_json::Value =
            serde_json::from_slice(&std::fs::read(out_dir.join("aggregate.json")).unwrap())
                .unwrap();
        assert_eq!(agg["official_eval_completed"], false);

        // 2. Sibling single-candidate evaluator (`evaluate_single_pred`) also fails closed
        //    when `candidate_output.json` is missing after a 0-exit eval script.
        let single_eval_dir = tmp.path().join("single_cand_eval");
        let single_err = evaluate_single_pred(&opts, &pred_path, &inst, &single_eval_dir)
            .expect_err("missing candidate_output.json must fail closed");
        assert!(
            format!("{single_err:#}").contains("official eval output file missing"),
            "unexpected single-candidate err: {single_err:#}"
        );

        // 3. Missing official_eval_script itself also fails closed before DONE.
        let mut missing_script_opts = opts;
        missing_script_opts.official_eval_script = tmp.path().join("does_not_exist_eval.py");
        let missing_err = run_swebench_pro(missing_script_opts)
            .expect_err("missing official_eval_script must fail closed");
        assert!(
            format!("{missing_err:#}").contains("official eval script not found"),
            "unexpected err: {missing_err:#}"
        );
    }
}

#[cfg(test)]
mod official_eval_honesty_tests {
    use super::*;

    fn test_opts(output: PathBuf) -> SwebenchProOpts {
        SwebenchProOpts {
            quants: vec!["Qwen3.6-27B-HauhauCS-IQ2_M".into()],
            instance_ids: vec![],
            instances: 1,
            scenario_timeout: Duration::from_secs(1),
            ctx: 65_536,
            parallel: 1,
            concurrency: 1,
            trials: 1,
            candidates: 1,
            output,
            selfware_bin: PathBuf::from("/usr/bin/true"),
            skip_existing: false,
            llama_opts: LlamaServerOpts::default(),
            endpoint: Some("http://127.0.0.1:8000/v1".into()),
            instances_jsonl: None,
            prompt_mode: "official".into(),
            prompt_profile: "swebench_pro".into(),
            official_eval: false,
            official_eval_script: PathBuf::from("eval.py"),
            official_eval_raw_sample_path: PathBuf::from("sample.jsonl"),
            official_eval_scripts_dir: PathBuf::from("scripts"),
            official_eval_dockerhub_username: "local".into(),
            official_eval_num_workers: 1,
            official_eval_use_local_docker: true,
            official_eval_redo: true,
            official_eval_block_network: false,
            resume: false,
            force_rerun: false,
        }
    }

    fn test_instance() -> Instance {
        Instance {
            instance_id: "demo-1".into(),
            repo: "octocat/hello-world".into(),
            base_commit: "deadbeef".into(),
            problem_statement: "fix bug".into(),
            fail_to_pass: serde_json::json!(["test_x"]),
            selected_test_files_to_run: serde_json::json!([]),
            repo_language: Some("python".into()),
            extra: Default::default(),
        }
    }

    #[test]
    fn completion_banner_never_prints_done_without_completed_official_eval() {
        let tmp = tempfile::tempdir().unwrap();
        let out_dir = tmp.path().join("sweep_out");

        // 1. `!opts.official_eval`: honest PATCHES CAPTURED banner + Next steps, never DONE.
        let mut opts = test_opts(out_dir.clone());
        opts.official_eval = false;
        let mut buf = Vec::new();
        write_completion_banner(&mut buf, &opts, None, Duration::from_secs(12)).unwrap();
        let banner = String::from_utf8(buf).unwrap();
        assert!(
            !banner.contains("DONE"),
            "banner must not claim DONE when official_eval=false: {banner}"
        );
        assert!(
            banner.contains("PATCHES CAPTURED (official evaluation not run — unverified)"),
            "expected honest unverified banner, got: {banner}"
        );
        assert!(
            banner.contains("Next steps:"),
            "missing Next steps: {banner}"
        );

        // 2. `opts.official_eval = true`, but 0 pairs evaluated (e.g. all patches empty): never DONE.
        opts.official_eval = true;
        let empty_map = OfficialEvalMap::default();
        let mut buf_empty = Vec::new();
        write_completion_banner(
            &mut buf_empty,
            &opts,
            Some(&empty_map),
            Duration::from_secs(5),
        )
        .unwrap();
        let banner_empty = String::from_utf8(buf_empty).unwrap();
        assert!(
            !banner_empty.contains("DONE"),
            "banner must not claim DONE when 0 pairs were evaluated: {banner_empty}"
        );
        assert!(banner_empty.contains("PATCHES CAPTURED"));

        // 3. `opts.official_eval = true` AND official eval actually completed: prints DONE.
        let mut completed_map = OfficialEvalMap::default();
        completed_map.by_pair.insert(
            (opts.quants[0].clone(), "demo-1".to_string()),
            OfficialEvalStatus {
                eval_completed: true,
                patch_applied: true,
                f2p_p2p_passed: false,
                resolved: false,
                eval_error: String::new(),
            },
        );
        let mut buf_done = Vec::new();
        write_completion_banner(
            &mut buf_done,
            &opts,
            Some(&completed_map),
            Duration::from_secs(42),
        )
        .unwrap();
        let banner_done = String::from_utf8(buf_done).unwrap();
        assert!(
            banner_done.starts_with("DONE in 42s. Output:"),
            "expected DONE banner when official eval ran and completed, got: {banner_done}"
        );
    }

    #[test]
    fn empty_patches_without_executed_evaluator_keep_official_resolved_none_in_result_and_aggregate(
    ) {
        let tmp = tempfile::tempdir().unwrap();
        let instances_path = tmp.path().join("instances.jsonl");
        std::fs::write(
            &instances_path,
            "{\"instance_id\":\"demo-1\",\"repo\":\"octocat/hello-world\",\"base_commit\":\"deadbeef\",\"problem_statement\":\"fix bug\",\"fail_to_pass\":[\"test_x\"]}\n",
        )
        .unwrap();
        let scripts_dir = tmp.path().join("eval_scripts");
        std::fs::create_dir_all(&scripts_dir).unwrap();
        // Sentinel eval script: fails immediately if ever invoked! Empty patches
        // must NOT execute the evaluator AND must NOT fabricate `official_resolved: false`.
        let fail_if_invoked_eval = tmp.path().join("fail_if_invoked_eval.py");
        std::fs::write(
            &fail_if_invoked_eval,
            "import sys\nsys.stderr.write('evaluator must not run on empty patch\\n')\nsys.exit(99)\n",
        )
        .unwrap();

        let quant_label = "Qwen3.6-27B-HauhauCS-IQ2_M".to_string();
        let inst = test_instance();
        let spec = quant_catalog().get(&quant_label).unwrap().clone();

        // Case A: Single-candidate (`!opts.official_eval` AND `opts.official_eval = true`) with an empty patch.
        for official_eval in [false, true] {
            let out_dir = tmp.path().join(format!("single_empty_{official_eval}"));
            let mut opts = test_opts(out_dir.clone());
            opts.instances_jsonl = Some(instances_path.clone());
            opts.official_eval = official_eval;
            opts.official_eval_script = fail_if_invoked_eval.clone();
            opts.official_eval_raw_sample_path = instances_path.clone();
            opts.official_eval_scripts_dir = scripts_dir.clone();

            let trial_dir = trial_dir_for(&out_dir, &quant_label, "demo-1", 1);
            std::fs::create_dir_all(&trial_dir).unwrap();
            let pred_path = trial_dir.join("demo-1.pred");
            std::fs::write(&pred_path, "").unwrap();
            let empty_result = PerRunResult {
                instance_id: "demo-1".into(),
                quant: quant_label.clone(),
                trial: 1,
                exit_code: 0,
                timed_out: false,
                wall_secs: 1.0,
                patch_lines: 0,
                patch_bytes: 0,
                pred_path: pred_path.clone(),
                error: String::new(),
                empty_diff: true,
                test_only_patch: false,
                has_source_edit: false,
                has_test_edit: false,
                syntax_check_passed: false,
                candidate_num: 0,
                official_resolved: None,
            };
            write_json_atomic(&trial_dir.join("result.json"), &empty_result).unwrap();

            let mut manifest = create_manifest(
                &opts,
                std::slice::from_ref(&quant_label),
                std::slice::from_ref(&inst),
                1,
            )
            .unwrap();
            update_manifest_entry(
                &mut manifest,
                &quant_label,
                "demo-1",
                1,
                TrialState::PatchCaptured,
                None,
                Some(pred_path),
                Some(trial_dir.join("result.json")),
            );
            manifest
                .write_atomic(&out_dir.join("manifest.json"))
                .unwrap();

            run_swebench_pro(opts).expect("empty-patch sweep should succeed cleanly");

            let res_raw: serde_json::Value =
                serde_json::from_slice(&std::fs::read(trial_dir.join("result.json")).unwrap())
                    .unwrap();
            assert!(
                res_raw.get("official_resolved").is_none()
                    || res_raw["official_resolved"].is_null(),
                "result.json must keep official_resolved == None (official_eval={official_eval}): {res_raw}"
            );
            let res_parsed: PerRunResult = serde_json::from_value(res_raw).unwrap();
            assert_eq!(res_parsed.official_resolved, None);

            let agg: serde_json::Value =
                serde_json::from_slice(&std::fs::read(out_dir.join("aggregate.json")).unwrap())
                    .unwrap();
            assert_eq!(agg["official_eval_completed"], false);
            assert_eq!(agg["entries"][0]["eval_completed"], false);
            assert!(
                agg["entries"][0]["official_resolved"].is_null(),
                "aggregate.json entry must keep official_resolved == null (None) when no evaluator ran: {agg}"
            );

            let manifest_after = SweepManifest::load(&out_dir.join("manifest.json")).unwrap();
            assert_eq!(
                manifest_after.trials[0].state,
                TrialState::PatchCaptured,
                "empty patch without executed evaluator must stay PatchCaptured, never Evaluated"
            );
        }

        // Case B: Multi-candidate (`candidates = 2`, `official_eval = true`, `skip_existing = true` on
        // pre-seeded candidates so `run_one` runs the per-candidate `evaluate_single_pred` loop directly
        // without cloning GitHub) when both candidates have empty patches.
        let mc_out = tmp.path().join("multi_cand_empty");
        let mut mc_opts = test_opts(mc_out.clone());
        mc_opts.candidates = 2;
        mc_opts.skip_existing = true;
        mc_opts.official_eval = true;
        mc_opts.official_eval_script = fail_if_invoked_eval;
        mc_opts.official_eval_raw_sample_path = instances_path;
        mc_opts.official_eval_scripts_dir = scripts_dir;

        let mc_trial_dir = trial_dir_for(&mc_out, &quant_label, "demo-1", 1);
        for c in 1..=2u32 {
            let c_dir = mc_trial_dir.join(format!("candidate_{c}"));
            std::fs::create_dir_all(&c_dir).unwrap();
            let c_pred = c_dir.join("demo-1.pred");
            std::fs::write(&c_pred, "   \n").unwrap();
            let c_res = PerRunResult {
                instance_id: "demo-1".into(),
                quant: quant_label.clone(),
                trial: 1,
                exit_code: 0,
                timed_out: false,
                wall_secs: 0.5,
                patch_lines: 0,
                patch_bytes: 0,
                pred_path: c_pred,
                error: String::new(),
                empty_diff: true,
                test_only_patch: false,
                has_source_edit: false,
                has_test_edit: false,
                syntax_check_passed: false,
                candidate_num: c,
                official_resolved: None,
            };
            write_json_atomic(&c_dir.join("result.json"), &c_res).unwrap();
        }

        let (promoted, cands) =
            run_one(&mc_opts, &spec, &inst, 1).expect("multi-candidate empty run_one");
        assert_eq!(
            promoted.official_resolved, None,
            "promoted empty patch must NOT fabricate official_resolved=Some(false)"
        );
        for c in &cands {
            assert_eq!(
                c.official_resolved, None,
                "candidate {} empty patch must keep official_resolved=None",
                c.candidate_num
            );
            let c_json: serde_json::Value = serde_json::from_slice(
                &std::fs::read(
                    mc_trial_dir
                        .join(format!("candidate_{}", c.candidate_num))
                        .join("result.json"),
                )
                .unwrap(),
            )
            .unwrap();
            assert!(
                c_json.get("official_resolved").is_none() || c_json["official_resolved"].is_null(),
                "candidate result.json must keep official_resolved == None: {c_json}"
            );
        }
        let trial_json: serde_json::Value =
            serde_json::from_slice(&std::fs::read(mc_trial_dir.join("result.json")).unwrap())
                .unwrap();
        assert!(
            trial_json.get("official_resolved").is_none()
                || trial_json["official_resolved"].is_null(),
            "trial result.json must keep official_resolved == None: {trial_json}"
        );
        assert!(
            trial_json.get("overall_pass").is_none(),
            "trial result.json must not merge fake overall_pass metrics when evaluator skipped: {trial_json}"
        );

        let mut all_mc_runs = vec![promoted];
        all_mc_runs.extend(cands);
        write_aggregate(&mc_out, &all_mc_runs, None).unwrap();
        let mc_agg: serde_json::Value =
            serde_json::from_slice(&std::fs::read(mc_out.join("aggregate.json")).unwrap()).unwrap();
        assert_eq!(mc_agg["official_eval_completed"], false);
        assert_eq!(mc_agg["entries"][0]["eval_completed"], false);
        assert!(
            mc_agg["entries"][0]["official_resolved"].is_null(),
            "multi-candidate aggregate.json must keep official_resolved == null: {mc_agg}"
        );
    }

    #[test]
    fn preseeded_stale_eval_results_are_purged_and_noop_evaluator_fails_closed_without_done() {
        let tmp = tempfile::tempdir().unwrap();
        let out_dir = tmp.path().join("stale_eval_out");
        let instances_path = tmp.path().join("instances.jsonl");
        std::fs::write(
            &instances_path,
            "{\"instance_id\":\"demo-1\",\"repo\":\"octocat/hello-world\",\"base_commit\":\"deadbeef\",\"problem_statement\":\"fix bug\",\"fail_to_pass\":[\"test_x\"]}\n",
        )
        .unwrap();
        let scripts_dir = tmp.path().join("eval_scripts");
        std::fs::create_dir_all(&scripts_dir).unwrap();

        // No-op evaluator script: exits 0 without writing eval_results.json or candidate_output.json.
        let noop_eval_script = tmp.path().join("noop_eval.py");
        std::fs::write(&noop_eval_script, "import sys\nsys.exit(0)\n").unwrap();

        let quant_label = "Qwen3.6-27B-HauhauCS-IQ2_M".to_string();
        let mut opts = test_opts(out_dir.clone());
        opts.quants = vec![quant_label.clone()];
        opts.instances_jsonl = Some(instances_path.clone());
        opts.official_eval = true;
        opts.official_eval_script = noop_eval_script;
        opts.official_eval_raw_sample_path = instances_path;
        opts.official_eval_scripts_dir = scripts_dir;

        let trial_dir = trial_dir_for(&out_dir, &quant_label, "demo-1", 1);
        std::fs::create_dir_all(&trial_dir).unwrap();
        let pred_path = trial_dir.join("demo-1.pred");
        std::fs::write(
            &pred_path,
            "diff --git a/src/app.py b/src/app.py\n--- a/src/app.py\n+++ b/src/app.py\n@@ -1 +1 @@\n-old\n+new\n",
        )
        .unwrap();
        let seeded_result = PerRunResult {
            instance_id: "demo-1".into(),
            quant: quant_label.clone(),
            trial: 1,
            exit_code: 0,
            timed_out: false,
            wall_secs: 1.0,
            patch_lines: 6,
            patch_bytes: 94,
            pred_path: pred_path.clone(),
            error: String::new(),
            empty_diff: false,
            test_only_patch: false,
            has_source_edit: true,
            has_test_edit: false,
            syntax_check_passed: true,
            candidate_num: 0,
            official_resolved: None,
        };
        write_json_atomic(&trial_dir.join("result.json"), &seeded_result).unwrap();

        let inst = test_instance();
        let mut manifest = create_manifest(
            &opts,
            std::slice::from_ref(&quant_label),
            std::slice::from_ref(&inst),
            1,
        )
        .unwrap();
        update_manifest_entry(
            &mut manifest,
            &quant_label,
            "demo-1",
            1,
            TrialState::PatchCaptured,
            None,
            Some(pred_path.clone()),
            Some(trial_dir.join("result.json")),
        );
        manifest
            .write_atomic(&out_dir.join("manifest.json"))
            .unwrap();

        // Pre-seed stale eval_results.json claiming demo-1 resolved=true BEFORE invocation.
        let safe_quant = safe_path_component(&quant_label);
        let preseeded_eval_dir = out_dir.join("eval").join(&safe_quant).join("trial_best");
        std::fs::create_dir_all(&preseeded_eval_dir).unwrap();
        let preseeded_eval_results = preseeded_eval_dir.join("eval_results.json");
        std::fs::write(&preseeded_eval_results, "{\"demo-1\": true}\n").unwrap();

        let mut status_buf = Vec::new();
        let err = run_swebench_pro_with_writer(opts.clone(), &mut status_buf).expect_err(
            "pre-seeded eval_results.json + 0-exit no-op script must fail closed, never succeed",
        );
        let err_msg = format!("{err:#}");
        assert!(
            err_msg.contains("official eval output file missing"),
            "expected missing eval output error after purging stale file, got: {err_msg}"
        );
        assert!(
            !preseeded_eval_results.exists(),
            "stale pre-seeded eval_results.json must be purged before evaluator runs"
        );

        let status_text = String::from_utf8(status_buf).unwrap();
        assert!(
            status_text.starts_with("FAILED in "),
            "expected FAILED status line, got: {status_text}"
        );
        assert!(
            !status_text.contains("DONE"),
            "must never print DONE when evaluator produced no fresh eval_results.json: {status_text}"
        );

        // Failure telemetry MUST be retained on disk and stay honest (AGENTS.md Rule 3).
        let summary_path = out_dir.join("eval").join("official_eval_summary.json");
        assert!(
            summary_path.is_file(),
            "official_eval_summary.json failure telemetry must be retained"
        );
        let summary: serde_json::Value =
            serde_json::from_slice(&std::fs::read(&summary_path).unwrap()).unwrap();
        assert_eq!(summary["eval_completed"], false);
        assert_eq!(summary["quants"][0]["eval_completed"], false);
        assert_eq!(summary["official_resolution_rate"], 0.0);

        let agg: serde_json::Value =
            serde_json::from_slice(&std::fs::read(out_dir.join("aggregate.json")).unwrap())
                .unwrap();
        assert_eq!(agg["official_eval_completed"], false);
        assert!(
            agg["entries"][0]["official_resolved"].is_null(),
            "stale eval_results.json must not stamp official_resolved in aggregate.json: {agg}"
        );

        let manifest_after = SweepManifest::load(&out_dir.join("manifest.json")).unwrap();
        assert_eq!(
            manifest_after.trials[0].state,
            TrialState::PatchCaptured,
            "trial must remain PatchCaptured (never Evaluated) when only stale eval_results.json existed"
        );
        let res_after: PerRunResult =
            serde_json::from_slice(&std::fs::read(trial_dir.join("result.json")).unwrap()).unwrap();
        assert_eq!(res_after.official_resolved, None);

        // If a directory sits at eval_results.json, purge must fail closed rather than ignoring it.
        std::fs::create_dir_all(&preseeded_eval_results).unwrap();
        let mut dir_status_buf = Vec::new();
        let dir_err = run_swebench_pro_with_writer(opts.clone(), &mut dir_status_buf)
            .expect_err("directory at eval_results.json must fail closed");
        assert!(
            format!("{dir_err:#}").contains("directory at output path"),
            "unexpected dir-at-output error: {dir_err:#}"
        );
        let dir_status_text = String::from_utf8(dir_status_buf).unwrap();
        assert!(!dir_status_text.contains("DONE"));

        // Rule-5 sibling check: evaluate_single_pred must also purge pre-seeded stale
        // eval_results.json AND stale candidate_output.json before invoking the evaluator.
        let single_eval_dir = tmp.path().join("single_stale_eval");
        std::fs::create_dir_all(single_eval_dir.join("demo-1")).unwrap();
        std::fs::write(
            single_eval_dir.join("eval_results.json"),
            "{\"demo-1\": true}\n",
        )
        .unwrap();
        std::fs::write(
            single_eval_dir.join("demo-1").join("candidate_output.json"),
            "{\"tests\":[{\"name\":\"test_x\",\"status\":\"PASSED\"}]}\n",
        )
        .unwrap();
        let single_err = evaluate_single_pred(&opts, &pred_path, &inst, &single_eval_dir)
            .expect_err(
                "evaluate_single_pred must purge stale outputs and fail closed on no-op script",
            );
        assert!(
            format!("{single_err:#}").contains("official eval output file missing"),
            "unexpected single-candidate stale-purge error: {single_err:#}"
        );
        assert!(!single_eval_dir.join("eval_results.json").exists());
        assert!(!single_eval_dir
            .join("demo-1")
            .join("candidate_output.json")
            .exists());
    }

    #[test]
    fn partial_eval_results_omitting_submitted_instance_fails_closed_without_done() {
        let tmp = tempfile::tempdir().unwrap();
        let out_dir = tmp.path().join("partial_eval_out");
        let instances_path = tmp.path().join("instances.jsonl");
        std::fs::write(
            &instances_path,
            concat!(
                "{\"instance_id\":\"inst_a\",\"repo\":\"octocat/hello-world\",\"base_commit\":\"deadbeef\",\"problem_statement\":\"fix a\",\"fail_to_pass\":[\"test_a\"]}\n",
                "{\"instance_id\":\"inst_b\",\"repo\":\"octocat/hello-world\",\"base_commit\":\"deadbeef\",\"problem_statement\":\"fix b\",\"fail_to_pass\":[\"test_b\"]}\n",
            ),
        )
        .unwrap();
        let scripts_dir = tmp.path().join("eval_scripts");
        std::fs::create_dir_all(&scripts_dir).unwrap();

        // Evaluator script exits 0 after writing fresh output for inst_a + {"inst_a": true} and omitting submitted "inst_b".
        let partial_eval_script = tmp.path().join("partial_eval.py");
        std::fs::write(
            &partial_eval_script,
            concat!(
                "import argparse, json, pathlib\n",
                "p = argparse.ArgumentParser()\n",
                "p.add_argument('--output_dir', required=True)\n",
                "args, _ = p.parse_known_args()\n",
                "out = pathlib.Path(args.output_dir)\n",
                "(out / 'inst_a' / 'workspace').mkdir(parents=True, exist_ok=True)\n",
                "(out / 'inst_a' / 'workspace' / 'output.json').write_text(json.dumps({'tests': [{'name': 'test_a', 'status': 'PASSED'}]}))\n",
                "(out / 'eval_results.json').write_text(json.dumps({'inst_a': True}))\n",
            ),
        )
        .unwrap();

        let quant_label = "Qwen3.6-27B-HauhauCS-IQ2_M".to_string();
        let mut opts = test_opts(out_dir.clone());
        opts.quants = vec![quant_label.clone()];
        opts.instances = 2;
        opts.instances_jsonl = Some(instances_path.clone());
        opts.official_eval = true;
        opts.official_eval_script = partial_eval_script;
        opts.official_eval_raw_sample_path = instances_path;
        opts.official_eval_scripts_dir = scripts_dir;

        let mut inst_a = test_instance();
        inst_a.instance_id = "inst_a".into();
        let mut inst_b = test_instance();
        inst_b.instance_id = "inst_b".into();
        let seeded_instances = vec![inst_a, inst_b.clone()];

        let mut manifest = create_manifest(
            &opts,
            std::slice::from_ref(&quant_label),
            &seeded_instances,
            1,
        )
        .unwrap();

        let mut seeded_runs = Vec::new();
        for id in ["inst_a", "inst_b"] {
            let trial_dir = trial_dir_for(&out_dir, &quant_label, id, 1);
            std::fs::create_dir_all(&trial_dir).unwrap();
            let pred_path = trial_dir.join(format!("{id}.pred"));
            std::fs::write(
                &pred_path,
                format!(
                    "diff --git a/{id}.py b/{id}.py\n--- a/{id}.py\n+++ b/{id}.py\n@@ -1 +1 @@\n-old\n+new\n"
                ),
            )
            .unwrap();
            let res = PerRunResult {
                instance_id: id.into(),
                quant: quant_label.clone(),
                trial: 1,
                exit_code: 0,
                timed_out: false,
                wall_secs: 1.0,
                patch_lines: 6,
                patch_bytes: 86,
                pred_path: pred_path.clone(),
                error: String::new(),
                empty_diff: false,
                test_only_patch: false,
                has_source_edit: true,
                has_test_edit: false,
                syntax_check_passed: true,
                candidate_num: 0,
                official_resolved: None,
            };
            write_json_atomic(&trial_dir.join("result.json"), &res).unwrap();
            update_manifest_entry(
                &mut manifest,
                &quant_label,
                id,
                1,
                TrialState::PatchCaptured,
                None,
                Some(pred_path),
                Some(trial_dir.join("result.json")),
            );
            seeded_runs.push(res);
        }
        manifest
            .write_atomic(&out_dir.join("manifest.json"))
            .unwrap();

        let mut status_buf = Vec::new();
        let err = run_swebench_pro_with_writer(opts.clone(), &mut status_buf).expect_err(
            "omitted submitted instance in eval_results.json must fail closed with Err",
        );
        let err_msg = format!("{err:#}");
        assert!(
            err_msg.contains("omitted 1 submitted instance(s): inst_b"),
            "expected omitted instance error naming inst_b, got: {err_msg}"
        );

        let status_text = String::from_utf8(status_buf).unwrap();
        assert!(
            status_text.starts_with("FAILED in "),
            "expected FAILED status line, got: {status_text}"
        );
        assert!(
            !status_text.contains("DONE"),
            "must never print DONE when a submitted instance was omitted: {status_text}"
        );

        // Verify official_eval_summary.json failure telemetry on disk (AGENTS.md Rule 3).
        let summary_path = out_dir.join("eval").join("official_eval_summary.json");
        assert!(
            summary_path.is_file(),
            "official_eval_summary.json must be written on omitted-instance failure"
        );
        let summary: serde_json::Value =
            serde_json::from_slice(&std::fs::read(&summary_path).unwrap()).unwrap();
        assert_eq!(summary["eval_completed"], false);
        assert_eq!(summary["official_resolution_rate"], 0.0);
        assert_eq!(summary["quants"][0]["eval_completed"], false);
        assert_eq!(summary["quants"][0]["submitted"], 2);
        assert_eq!(summary["quants"][0]["evaluated"], 1);
        assert!(
            summary["quants"][0]["eval_error"]
                .as_str()
                .unwrap_or_default()
                .contains("inst_b"),
            "summary eval_error must name omitted instance inst_b: {summary}"
        );

        // Verify aggregate.json failure telemetry and manifest state.
        let agg: serde_json::Value =
            serde_json::from_slice(&std::fs::read(out_dir.join("aggregate.json")).unwrap())
                .unwrap();
        assert_eq!(agg["official_eval_completed"], false);

        let manifest_after = SweepManifest::load(&out_dir.join("manifest.json")).unwrap();
        for t in &manifest_after.trials {
            assert_eq!(
                t.state,
                TrialState::PatchCaptured,
                "no trial should transition to Evaluated when official eval failed closed"
            );
        }

        // Defense-in-depth gate + write_aggregate check when OfficialEvalMap omits a submitted pair.
        let manifest_arc = std::sync::Arc::new(std::sync::Mutex::new(manifest_after));
        assert!(
            ensure_official_eval_completed_for_submitted_runs(
                &opts,
                &seeded_runs,
                None,
                &manifest_arc
            )
            .is_err(),
            "defense-in-depth must reject official_eval == None when submitted runs exist"
        );
        let mut incomplete_map = OfficialEvalMap::default();
        incomplete_map.by_pair.insert(
            (quant_label.clone(), "inst_a".to_string()),
            OfficialEvalStatus {
                eval_completed: true,
                patch_applied: true,
                f2p_p2p_passed: true,
                resolved: true,
                eval_error: String::new(),
            },
        );
        let gate_err = ensure_official_eval_completed_for_submitted_runs(
            &opts,
            &seeded_runs,
            Some(&incomplete_map),
            &manifest_arc,
        )
        .expect_err("defense-in-depth must reject map omitting submitted inst_b");
        assert!(format!("{gate_err:#}").contains("inst_b"));

        let defense_agg_dir = tmp.path().join("defense_agg");
        std::fs::create_dir_all(&defense_agg_dir).unwrap();
        write_aggregate(&defense_agg_dir, &seeded_runs, Some(&incomplete_map)).unwrap();
        let defense_agg: serde_json::Value =
            serde_json::from_slice(&std::fs::read(defense_agg_dir.join("aggregate.json")).unwrap())
                .unwrap();
        assert_eq!(
            defense_agg["official_eval_completed"], false,
            "write_aggregate must not report official_eval_completed=true when a submitted pair is missing: {defense_agg}"
        );

        // Sibling evaluate_single_pred check: even if candidate_output.json is written,
        // an eval_results.json that omits inst_b must fail closed with Err.
        let single_omitted_script = tmp.path().join("single_omitted_eval.py");
        std::fs::write(
            &single_omitted_script,
            concat!(
                "import argparse, json, pathlib\n",
                "p = argparse.ArgumentParser()\n",
                "p.add_argument('--output_dir', required=True)\n",
                "args, _ = p.parse_known_args()\n",
                "out = pathlib.Path(args.output_dir)\n",
                "(out / 'inst_b').mkdir(parents=True, exist_ok=True)\n",
                "(out / 'inst_b' / 'candidate_output.json').write_text(json.dumps({'tests': [{'name': 'test_b', 'status': 'PASSED'}]}))\n",
                "(out / 'eval_results.json').write_text(json.dumps({'inst_a': True}))\n",
            ),
        )
        .unwrap();
        let mut single_opts = opts;
        single_opts.official_eval_script = single_omitted_script;
        let inst_b_pred = trial_dir_for(&out_dir, &quant_label, "inst_b", 1).join("inst_b.pred");
        let single_err = evaluate_single_pred(
            &single_opts,
            &inst_b_pred,
            &inst_b,
            &tmp.path().join("single_omitted_out"),
        )
        .expect_err("evaluate_single_pred must fail closed if eval_results.json omits inst_b");
        assert!(
            format!("{single_err:#}").contains("omitted submitted instance 'inst_b'"),
            "unexpected single-candidate omitted-instance error: {single_err:#}"
        );
    }

    #[test]
    fn official_eval_purges_stale_per_instance_output_json_and_passes_redo_by_default() {
        let tmp = tempfile::tempdir().unwrap();
        let out_dir = tmp.path().join("stale_instance_output_out");
        let instances_path = tmp.path().join("instances.jsonl");
        std::fs::write(
            &instances_path,
            "{\"instance_id\":\"inst_stale\",\"repo\":\"octocat/hello-world\",\"base_commit\":\"deadbeef\",\"problem_statement\":\"fix stale\",\"fail_to_pass\":[\"test_stale\"]}\n",
        )
        .unwrap();
        let scripts_dir = tmp.path().join("eval_scripts");
        std::fs::create_dir_all(&scripts_dir).unwrap();

        // Mimic SWE-bench Pro official evaluator reuse hazard:
        // - Records whether `--redo` was passed in `argv_seen.json`.
        // - If `--redo` is NOT passed and `{output_dir}/{uid}/{prefix}_output.json` already exists,
        //   blindly reuses that leftover output file to write `eval_results.json = {uid: True}` and exit 0!
        // - Otherwise (when `--redo` IS passed OR the stale `{prefix}_output.json` was purged),
        //   performs no evaluation (simulating an evaluator that did not produce fresh results).
        let reuse_eval_script = tmp.path().join("reuse_eval.py");
        std::fs::write(
            &reuse_eval_script,
            concat!(
                "import argparse, json, pathlib, sys\n",
                "p = argparse.ArgumentParser()\n",
                "p.add_argument('--output_dir', required=True)\n",
                "p.add_argument('--redo', action='store_true')\n",
                "args, _ = p.parse_known_args()\n",
                "out = pathlib.Path(args.output_dir)\n",
                "out.mkdir(parents=True, exist_ok=True)\n",
                "(out / 'argv_seen.json').write_text(json.dumps({'redo': bool(args.redo), 'argv': sys.argv[1:]}))\n",
                "inst_dir = out / 'inst_stale'\n",
                "reused = {} if args.redo else {f.name: json.loads(f.read_text()) for f in inst_dir.glob('*_output.json')} if inst_dir.is_dir() else {}\n",
                "if reused:\n",
                "    (out / 'eval_results.json').write_text(json.dumps({'inst_stale': True}))\n",
            ),
        )
        .unwrap();

        let quant_label = "Qwen3.6-27B-HauhauCS-IQ2_M".to_string();
        let mut opts = test_opts(out_dir.clone());
        assert!(
            opts.official_eval_redo,
            "SwebenchProOpts must default official_eval_redo to true"
        );
        opts.quants = vec![quant_label.clone()];
        opts.instances = 1;
        opts.instances_jsonl = Some(instances_path.clone());
        opts.official_eval = true;
        opts.official_eval_script = reuse_eval_script;
        opts.official_eval_raw_sample_path = instances_path;
        opts.official_eval_scripts_dir = scripts_dir;
        // Explicitly test `official_eval_redo = false` first to prove directory purge ALONE
        // deletes `{instance}/{prefix}_output.json` (plus stray `*_output.json`) before spawning!
        opts.official_eval_redo = false;

        let mut inst = test_instance();
        inst.instance_id = "inst_stale".into();
        let mut manifest = create_manifest(
            &opts,
            std::slice::from_ref(&quant_label),
            std::slice::from_ref(&inst),
            1,
        )
        .unwrap();
        let trial_dir = trial_dir_for(&out_dir, &quant_label, "inst_stale", 1);
        std::fs::create_dir_all(&trial_dir).unwrap();
        let pred_path = trial_dir.join("inst_stale.pred");
        std::fs::write(
            &pred_path,
            "diff --git a/a.py b/a.py\n--- a/a.py\n+++ b/a.py\n@@ -1 +1 @@\n-old\n+new\n",
        )
        .unwrap();
        let res = PerRunResult {
            instance_id: "inst_stale".into(),
            quant: quant_label.clone(),
            trial: 1,
            exit_code: 0,
            timed_out: false,
            wall_secs: 1.0,
            patch_lines: 6,
            patch_bytes: 76,
            pred_path: pred_path.clone(),
            error: String::new(),
            empty_diff: false,
            test_only_patch: false,
            has_source_edit: true,
            has_test_edit: false,
            syntax_check_passed: true,
            candidate_num: 0,
            official_resolved: None,
        };
        write_json_atomic(&trial_dir.join("result.json"), &res).unwrap();
        update_manifest_entry(
            &mut manifest,
            &quant_label,
            "inst_stale",
            1,
            TrialState::PatchCaptured,
            None,
            Some(pred_path),
            Some(trial_dir.join("result.json")),
        );
        manifest
            .write_atomic(&out_dir.join("manifest.json"))
            .unwrap();

        // Pre-seed leftover `{instance}/{prefix}_output.json` AND an extra leftover `other_output.json`
        // inside the exact `--output_dir` (`out_dir/eval/<safe_quant>/trial_best`) passed to `eval_script`.
        let safe_quant = safe_path_component(&quant_label);
        let quant_eval_dir = out_dir.join("eval").join(&safe_quant).join("trial_best");
        let stale_inst_dir = quant_eval_dir.join("inst_stale");
        std::fs::create_dir_all(&stale_inst_dir).unwrap();
        let stale_prefix_output = stale_inst_dir.join(format!("{safe_quant}_output.json"));
        let stale_extra_output = stale_inst_dir.join("legacy_prefix_output.json");
        std::fs::write(
            &stale_prefix_output,
            "{\"tests\":[{\"name\":\"test_stale\",\"status\":\"PASSED\"}]}\n",
        )
        .unwrap();
        std::fs::write(
            &stale_extra_output,
            "{\"tests\":[{\"name\":\"test_stale\",\"status\":\"PASSED\"}]}\n",
        )
        .unwrap();

        let mut status_buf = Vec::new();
        let err = run_swebench_pro_with_writer(opts.clone(), &mut status_buf).expect_err(
            "leftover {instance}/{prefix}_output.json must be purged before spawn and never fabricate DONE",
        );
        assert!(
            format!("{err:#}").contains("eval_results.json"),
            "expected missing eval_results.json failure after stale output purge, got: {err:#}"
        );
        let status_text = String::from_utf8(status_buf).unwrap();
        assert!(!status_text.contains("DONE"), "{status_text}");
        assert!(!stale_prefix_output.exists());
        assert!(!stale_extra_output.exists());

        // Now run with the default `official_eval_redo = true` and confirm `--redo` is passed in argv
        // and recorded in `eval_invocation.json`.
        opts.official_eval_redo = true;
        let mut status_buf_default = Vec::new();
        let _ = run_swebench_pro_with_writer(opts.clone(), &mut status_buf_default)
            .expect_err("no-op script with --redo must also fail closed");
        let argv_seen: serde_json::Value =
            serde_json::from_slice(&std::fs::read(quant_eval_dir.join("argv_seen.json")).unwrap())
                .unwrap();
        assert_eq!(argv_seen["redo"], true, "{argv_seen}");
        let invocation: serde_json::Value = serde_json::from_slice(
            &std::fs::read(quant_eval_dir.join("eval_invocation.json")).unwrap(),
        )
        .unwrap();
        assert_eq!(invocation["redo"], true, "{invocation}");

        // Case I1-a: Pre-seed leftover `{instance}/workspace/output.json` AND `{instance}/output.json`,
        // with an evaluator script that reloads `{instance}/workspace/output.json` if still present on disk
        // and writes `eval_results.json = {"inst_stale": True}` + exits 0!
        let ws_reload_script = tmp.path().join("workspace_reload_eval.py");
        std::fs::write(
            &ws_reload_script,
            concat!(
                "import argparse, json, pathlib\n",
                "p = argparse.ArgumentParser()\n",
                "p.add_argument('--output_dir', required=True)\n",
                "args, _ = p.parse_known_args()\n",
                "out = pathlib.Path(args.output_dir)\n",
                "ws_out = out / 'inst_stale' / 'workspace' / 'output.json'\n",
                "direct_out = out / 'inst_stale' / 'output.json'\n",
                "if ws_out.is_file() or direct_out.is_file():\n",
                "    (out / 'eval_results.json').write_text(json.dumps({'inst_stale': True}))\n",
            ),
        )
        .unwrap();
        let stale_ws_dir = stale_inst_dir.join("workspace");
        std::fs::create_dir_all(&stale_ws_dir).unwrap();
        let stale_ws_output = stale_ws_dir.join("output.json");
        let stale_direct_output = stale_inst_dir.join("output.json");
        std::fs::write(
            &stale_ws_output,
            "{\"tests\":[{\"name\":\"test_stale\",\"status\":\"PASSED\"}]}\n",
        )
        .unwrap();
        std::fs::write(
            &stale_direct_output,
            "{\"tests\":[{\"name\":\"test_stale\",\"status\":\"PASSED\"}]}\n",
        )
        .unwrap();

        let mut ws_opts = opts.clone();
        ws_opts.official_eval_script = ws_reload_script;
        ws_opts.official_eval_redo = false;
        let mut ws_status_buf = Vec::new();
        let ws_err = run_swebench_pro_with_writer(ws_opts, &mut ws_status_buf).expect_err(
            "leftover {instance}/workspace/output.json must be purged before spawn and never fabricate DONE",
        );
        assert!(
            format!("{ws_err:#}").contains("eval_results.json"),
            "expected missing eval_results.json after purging leftover workspace/output.json, got: {ws_err:#}"
        );
        let ws_status = String::from_utf8(ws_status_buf).unwrap();
        assert!(!ws_status.contains("DONE"), "{ws_status}");
        assert!(
            !stale_ws_output.exists(),
            "workspace/output.json must be purged"
        );
        assert!(
            !stale_ws_dir.exists(),
            "stale workspace/ directory must be purged"
        );
        assert!(
            !stale_direct_output.exists(),
            "stale direct output.json must be purged"
        );

        // Case I1-b: Evaluator writes `eval_results.json = {"inst_stale": false}` and exits 0 WITHOUT
        // producing any fresh `{prefix}_output.json` or `workspace/output.json` -> MUST NOT store
        // `eval_completed: true`, MUST NOT print `DONE`, and MUST return `Err`!
        let false_without_output_script = tmp.path().join("false_without_output_eval.py");
        std::fs::write(
            &false_without_output_script,
            concat!(
                "import argparse, json, pathlib\n",
                "p = argparse.ArgumentParser()\n",
                "p.add_argument('--output_dir', required=True)\n",
                "args, _ = p.parse_known_args()\n",
                "out = pathlib.Path(args.output_dir)\n",
                "out.mkdir(parents=True, exist_ok=True)\n",
                "(out / 'eval_results.json').write_text(json.dumps({'inst_stale': False}))\n",
            ),
        )
        .unwrap();
        let mut false_opts = opts;
        false_opts.official_eval_script = false_without_output_script;
        let mut false_status_buf = Vec::new();
        let false_err = run_swebench_pro_with_writer(false_opts, &mut false_status_buf).expect_err(
            "false in eval_results.json without fresh per-instance output file must fail closed",
        );
        let false_err_msg = format!("{false_err:#}");
        assert!(
            false_err_msg.contains("produced no fresh per-instance output file"),
            "expected missing fresh per-instance output error, got: {false_err_msg}"
        );
        let false_status = String::from_utf8(false_status_buf).unwrap();
        assert!(
            !false_status.contains("DONE"),
            "must never print DONE when false result lacked fresh output file: {false_status}"
        );
        let summary: serde_json::Value = serde_json::from_slice(
            &std::fs::read(out_dir.join("eval").join("official_eval_summary.json")).unwrap(),
        )
        .unwrap();
        assert_eq!(summary["eval_completed"], false, "{summary}");
        assert_eq!(summary["quants"][0]["eval_completed"], false, "{summary}");
        let agg: serde_json::Value =
            serde_json::from_slice(&std::fs::read(out_dir.join("aggregate.json")).unwrap())
                .unwrap();
        assert_eq!(agg["official_eval_completed"], false, "{agg}");
        assert_eq!(agg["entries"][0]["eval_completed"], false, "{agg}");
        assert!(
            agg["entries"][0]["official_resolved"].is_null(),
            "false result without fresh output file must keep official_resolved null: {agg}"
        );
        let manifest_after = SweepManifest::load(&out_dir.join("manifest.json")).unwrap();
        assert_eq!(manifest_after.trials[0].state, TrialState::PatchCaptured);

        // Case I1-c: Evaluator writes `{"tests": []}`, `{"tests": [{}]}`, or all-zero score keys
        // `{"fail_to_pass_passed":0,"fail_to_pass_total":0,"pass_to_pass_passed":0,"pass_to_pass_total":0}`
        // plus `eval_results.json` and exits 0 -> MUST fail closed in both `run_swebench_pro_with_writer`
        // and `evaluate_single_pred`, keep `eval_completed: false`, and NEVER print `DONE`.
        for (case_label, bad_payload_py) in [
            ("empty_tests", "{'tests': []}"),
            ("malformed_tests", "{'tests': [{}]}"),
            (
                "all_zero_scores",
                "{'fail_to_pass_passed': 0, 'fail_to_pass_total': 0, 'pass_to_pass_passed': 0, 'pass_to_pass_total': 0}",
            ),
        ] {
            let bad_script = tmp.path().join(format!("{case_label}_eval.py"));
            std::fs::write(
                &bad_script,
                format!(
                    concat!(
                        "import argparse, json, pathlib\n",
                        "p = argparse.ArgumentParser()\n",
                        "p.add_argument('--output_dir', required=True)\n",
                        "args, _ = p.parse_known_args()\n",
                        "out = pathlib.Path(args.output_dir)\n",
                        "inst_dir = out / 'inst_stale'\n",
                        "inst_dir.mkdir(parents=True, exist_ok=True)\n",
                        "payload = {}\n",
                        "(inst_dir / '{}_output.json').write_text(json.dumps(payload))\n",
                        "(inst_dir / 'candidate_output.json').write_text(json.dumps(payload))\n",
                        "(out / 'eval_results.json').write_text(json.dumps({{'inst_stale': False}}))\n",
                    ),
                    bad_payload_py, safe_quant
                ),
            )
            .unwrap();

            let mut bad_opts = test_opts(out_dir.clone());
            bad_opts.quants = vec![quant_label.clone()];
            bad_opts.instances = 1;
            bad_opts.instances_jsonl = Some(tmp.path().join("instances.jsonl"));
            bad_opts.official_eval = true;
            bad_opts.official_eval_script = bad_script;
            bad_opts.official_eval_raw_sample_path = tmp.path().join("instances.jsonl");
            bad_opts.official_eval_scripts_dir = tmp.path().join("eval_scripts");

            let mut bad_status_buf = Vec::new();
            let bad_err = run_swebench_pro_with_writer(bad_opts.clone(), &mut bad_status_buf)
                .expect_err("zero-test / empty-tests official eval output must fail closed");
            let bad_status = String::from_utf8(bad_status_buf).unwrap();
            assert!(
                !bad_status.contains("DONE"),
                "case `{case_label}` must never print DONE: {bad_status} (err={bad_err:#})"
            );
            let bad_summary: serde_json::Value = serde_json::from_slice(
                &std::fs::read(out_dir.join("eval").join("official_eval_summary.json")).unwrap(),
            )
            .unwrap();
            assert_eq!(
                bad_summary["eval_completed"], false,
                "case `{case_label}` must keep eval_completed=false: {bad_summary}"
            );

            let single_pred_path =
                trial_dir_for(&out_dir, &quant_label, "inst_stale", 1).join("inst_stale.pred");
            let single_out_dir = tmp.path().join(format!("single_{case_label}"));
            assert!(
                evaluate_single_pred(&bad_opts, &single_pred_path, &inst, &single_out_dir).is_err(),
                "evaluate_single_pred must also reject `{case_label}`"
            );
        }
    }
}
