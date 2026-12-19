//! Loads SWE-bench Pro instances from HuggingFace.
//!
//! HF parquet parsing in pure Rust is heavyweight (`arrow`/`parquet` crates pull
//! a lot of transitive deps), and Python's `datasets` library is already a hard
//! prerequisite for the existing harness — both selfware bench callers run on
//! the same workstation that already has it installed.  We shell out to a tiny
//! inline Python program that emits one JSON object per row to stdout, then
//! parse those rows with `serde_json`.  This matches the Python harness's
//! behaviour exactly without forcing a new heavyweight Rust dep.

use std::process::{Command, Stdio};

use anyhow::{anyhow, bail, Context, Result};
use serde::{Deserialize, Serialize};

use crate::safety::process_env::SanitizedEnvExt;

/// A single SWE-bench Pro problem.  We keep the schema permissive — Scale AI
/// occasionally adds optional fields, and we don't want to break on them.
#[derive(Clone, Debug, Serialize, Deserialize)]
pub struct Instance {
    pub instance_id: String,
    pub repo: String,
    pub base_commit: String,
    pub problem_statement: String,
    /// May be a JSON-string, a list of strings, or absent.
    #[serde(default)]
    pub fail_to_pass: serde_json::Value,
    #[serde(default)]
    pub selected_test_files_to_run: serde_json::Value,
    #[serde(default)]
    pub repo_language: Option<String>,
    /// Anything else carried by the row.  Preserved for `instance.json`.
    #[serde(flatten)]
    pub extra: serde_json::Map<String, serde_json::Value>,
}

const LOADER_PY: &str = r#"
import json, sys
try:
    from datasets import load_dataset
except Exception as e:
    sys.stderr.write(f"failed to import datasets: {e}\n")
    sys.exit(2)
ds = load_dataset("ScaleAI/SWE-bench_Pro", split="test")
for row in ds:
    sys.stdout.write(json.dumps(dict(row), default=str) + "\n")
"#;

/// Load and filter SWE-bench Pro test instances.
///
/// * `instance_ids` — when non-empty, only rows whose `instance_id` is in this
///   set are returned (in the order they appear in the dataset).
/// * `limit` — when `instance_ids` is empty, picks the `limit` rows with the
///   shortest `problem_statement` (matching the Python harness's "easiest first"
///   heuristic for sanity runs).
pub fn load_instances(
    instance_ids: &[String],
    limit: usize,
    jsonl_path: Option<&std::path::Path>,
) -> Result<Vec<Instance>> {
    // Offline path: read the dataset from a local JSONL file instead of pulling
    // it from HuggingFace via the Python loader.
    let raw = match jsonl_path {
        Some(p) => crate::tools::file::read_to_string_capped(p, 256 * 1024 * 1024)
            .with_context(|| format!("reading instances JSONL {}", p.display()))?,
        None => run_loader_script()?,
    };
    let mut all: Vec<Instance> = raw
        .lines()
        .filter(|line| !line.trim().is_empty())
        .map(serde_json::from_str::<Instance>)
        .collect::<Result<Vec<_>, _>>()
        .context("parsing SWE-bench Pro JSONL rows")?;

    // Path-traversal guard: `instance_id` is used to build on-disk trial
    // directories and `<id>.pred` filenames. A row whose id contains a path
    // separator or `..` (e.g. from a tampered dataset) could write outside the
    // output directory. Reject any id that is not a single, normal path
    // component before it reaches any path-building code.
    if let Some(bad) = all.iter().find(|i| !is_safe_instance_id(&i.instance_id)) {
        bail!(
            "unsafe SWE-bench Pro instance_id {:?}: it must be a single path \
             component (no '/', '\\', '..', or '.')",
            bad.instance_id
        );
    }

    if let Some(bad) = all.iter().find(|i| !is_safe_repo_slug(&i.repo)) {
        bail!(
            "unsafe SWE-bench Pro repo {:?} in instance {:?}: must be '<owner>/<repo>' \
             with safe path components",
            bad.repo,
            bad.instance_id
        );
    }

    if let Some(bad) = all.iter().find(|i| !is_safe_git_revision(&i.base_commit)) {
        bail!(
            "unsafe SWE-bench Pro base_commit {:?} in instance {:?}: must be a \
             non-flag git revision token",
            bad.base_commit,
            bad.instance_id
        );
    }

    if !instance_ids.is_empty() {
        let wanted: std::collections::HashSet<&str> =
            instance_ids.iter().map(String::as_str).collect();
        all.retain(|i| wanted.contains(i.instance_id.as_str()));
        return Ok(all);
    }

    all.sort_by_key(|i| i.problem_statement.len());
    all.truncate(limit);
    Ok(all)
}

/// Whether `id` is safe to use as a single on-disk path component — i.e. it
/// resolves to exactly one `Normal` path component (no separators, no `..`/`.`,
/// not absolute, not empty). This is the anti-traversal invariant every
/// `instance_id` path use relies on.
fn is_safe_instance_id(id: &str) -> bool {
    use std::path::{Component, Path};
    let mut comps = Path::new(id).components();
    matches!(
        (comps.next(), comps.next()),
        (Some(Component::Normal(_)), None)
    )
}

/// Whether `repo` is a safe `<owner>/<name>` GitHub repository slug (exactly
/// two normal path components, no whitespace/control characters, and neither
/// component starts with `-`).
pub(crate) fn is_safe_repo_slug(repo: &str) -> bool {
    let Some((owner, name)) = repo.split_once('/') else {
        return false;
    };
    if name.contains('/') {
        return false;
    }
    let valid_part = |part: &str| {
        !part.is_empty()
            && !part.starts_with('-')
            && is_safe_instance_id(part)
            && part
                .chars()
                .all(|c| c.is_ascii_alphanumeric() || matches!(c, '-' | '_' | '.'))
    };
    valid_part(owner) && valid_part(name)
}

/// Whether `rev` is a safe git commit SHA / revision token (non-empty, does
/// not start with `-` which `git fetch`/`git checkout` would parse as a flag,
/// and contains only safe ASCII revision characters).
pub(crate) fn is_safe_git_revision(rev: &str) -> bool {
    !rev.is_empty()
        && !rev.starts_with('-')
        && !rev.contains("..")
        && rev
            .chars()
            .all(|c| c.is_ascii_alphanumeric() || matches!(c, '-' | '_' | '.'))
}

fn run_loader_script() -> Result<String> {
    if crate::boot::offline_fallback::is_process_offline_mode()
        || crate::boot::offline_fallback::env_flag_truthy("SELFWARE_OFFLINE")
        || crate::boot::hf_hub::is_hf_offline_env()
    {
        return Err(crate::boot::offline_fallback::offline_egress_blocked_error(
            "swebench_pro_dataset_download",
            "https://huggingface.co/datasets/ScaleAI/SWE-bench_Pro",
            "pass `--instances-jsonl <LOCAL_PATH>` to run SWE-bench Pro in `--offline` mode without downloading from Hugging Face",
        ));
    }
    let py = std::env::var("SELFWARE_PYTHON").unwrap_or_else(|_| "python3".to_string());
    let out = Command::new(&py)
        .sanitized_env()
        .arg("-c")
        .arg(LOADER_PY)
        .stdin(Stdio::null())
        .stdout(Stdio::piped())
        .stderr(Stdio::piped())
        .output()
        .with_context(|| format!("spawning {}", py))?;

    if !out.status.success() {
        let stderr = String::from_utf8_lossy(&out.stderr);
        bail!(
            "SWE-bench Pro loader failed (status={:?}):\n{}",
            out.status.code(),
            stderr
        );
    }
    String::from_utf8(out.stdout).map_err(|e| anyhow!("non-UTF8 dataset output: {}", e))
}

/// Coerce a possibly-stringified JSON list field into `Vec<String>`.
///
/// Mirrors the Python harness which handles both raw lists and JSON-encoded
/// strings interchangeably.
pub fn coerce_string_list(value: &serde_json::Value) -> Vec<String> {
    match value {
        serde_json::Value::Array(items) => items
            .iter()
            .filter_map(|v| v.as_str().map(str::to_string))
            .collect(),
        serde_json::Value::String(s) => match serde_json::from_str::<serde_json::Value>(s) {
            Ok(serde_json::Value::Array(items)) => items
                .iter()
                .filter_map(|v| v.as_str().map(str::to_string))
                .collect(),
            _ => vec![s.clone()],
        },
        serde_json::Value::Null => Vec::new(),
        _ => Vec::new(),
    }
}

#[cfg(test)]
#[path = "../../../tests/unit/bench_harness/swebench_pro/dataset/dataset_test.rs"]
mod tests;

#[cfg(test)]
mod a_p2_21_offline_dataset_tests {
    use super::*;

    #[test]
    fn load_instances_without_local_jsonl_fails_closed_in_offline_mode() {
        let _offline = crate::boot::offline_fallback::ScopedProcessOfflineMode::enter(true);
        let err = load_instances(&[], 3, None)
            .expect_err("HuggingFace dataset load must fail closed in --offline mode");
        assert!(
            err.to_string().contains("offline_egress_blocked"),
            "unexpected err: {err}"
        );
    }
}
