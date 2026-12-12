//! Trial manifest for resumable SWE-bench Pro runs.

use std::path::{Path, PathBuf};

use anyhow::{Context, Result};
use serde::{Deserialize, Serialize};

#[derive(Serialize, Deserialize, Clone, Debug, PartialEq)]
pub enum TrialState {
    Planned,
    BootFailed,
    CloneFailed,
    Running,
    AgentFailed,
    PatchCaptured,
    Evaluated,
}

#[derive(Serialize, Deserialize, Clone, Debug)]
pub struct TrialManifest {
    pub quant: String,
    pub instance_id: String,
    pub trial: u32,
    pub state: TrialState,
    pub started_at: Option<String>,
    pub completed_at: Option<String>,
    pub error: Option<String>,
    pub pred_path: Option<PathBuf>,
    pub result_path: Option<PathBuf>,
}

#[derive(Serialize, Deserialize, Clone, Debug, PartialEq)]
pub struct SwebenchProOptsSnapshot {
    pub quants: Vec<String>,
    pub instance_ids: Vec<String>,
    pub instances: usize,
    pub scenario_timeout_secs: u64,
    pub ctx: u32,
    pub parallel: u32,
    pub concurrency: u32,
    pub trials: u32,
    pub candidates: u32,
    pub prompt_mode: String,
    pub prompt_profile: String,
    pub official_eval: bool,
    pub llama_server_binary: PathBuf,
}

#[derive(Serialize, Deserialize, Clone, Debug)]
pub struct SweepManifest {
    pub created_at: String,
    pub opts: SwebenchProOptsSnapshot,
    pub trials: Vec<TrialManifest>,
}

impl SweepManifest {
    pub fn load(path: &Path) -> Result<Self> {
        let text =
            crate::tools::file::read_to_string_capped(path, crate::tools::file::MAX_READ_SIZE)
                .with_context(|| format!("reading manifest {}", path.display()))?;
        let manifest: SweepManifest = serde_json::from_str(&text)
            .with_context(|| format!("parsing manifest {}", path.display()))?;
        Ok(manifest)
    }

    pub fn write_atomic(&self, path: &Path) -> Result<()> {
        write_json_atomic(path, self)
    }

    pub fn find_trial(&self, quant: &str, instance_id: &str, trial: u32) -> Option<&TrialManifest> {
        self.trials
            .iter()
            .find(|t| t.quant == quant && t.instance_id == instance_id && t.trial == trial)
    }

    pub fn find_trial_mut(
        &mut self,
        quant: &str,
        instance_id: &str,
        trial: u32,
    ) -> Option<&mut TrialManifest> {
        self.trials
            .iter_mut()
            .find(|t| t.quant == quant && t.instance_id == instance_id && t.trial == trial)
    }
}

/// Atomically write `value` as pretty JSON to `path` via a temp sibling +
/// rename. A crash mid-write can then never leave a truncated/partial file:
/// `path` either has the old contents or the complete new contents. The harness
/// relies on this for every file a later resume reads (manifest.json,
/// result.json, aggregate.json, patches.json) — a half-written result.json was
/// otherwise misread as corrupt and turned into a spurious "synthetic failure".
pub fn write_json_atomic<T: Serialize>(path: &Path, value: &T) -> Result<()> {
    let parent = path
        .parent()
        .filter(|p| !p.as_os_str().is_empty())
        .unwrap_or_else(|| Path::new("."));
    crate::session::checkpoint::validate_no_symlink_dir_and_ancestors(parent)
        .with_context(|| format!("validating parent directory for {}", path.display()))?;
    let json = serde_json::to_vec_pretty(value)?;
    crate::session::checkpoint::write_bytes_atomically(path, &json, 0o644)
        .with_context(|| format!("atomically writing {}", path.display()))?;
    crate::session::checkpoint::validate_no_symlink_dir_and_ancestors(parent)
        .with_context(|| format!("re-validating parent directory for {}", path.display()))?;
    Ok(())
}

#[cfg(test)]
#[path = "../../../tests/unit/bench_harness/swebench_pro/manifest/manifest_test.rs"]
mod tests;

#[cfg(all(test, unix))]
mod symlink_safety_tests {
    use super::*;
    use std::os::unix::fs::symlink;

    #[test]
    fn write_json_atomic_rejects_symlink_ancestors_and_planted_files() {
        let tmp = tempfile::tempdir().unwrap();
        let outside_dir = tmp.path().join("outside_dir");
        std::fs::create_dir(&outside_dir).unwrap();
        let existing_sub = outside_dir.join("sub");
        std::fs::create_dir(&existing_sub).unwrap();
        let outside_file = tmp.path().join("outside_sentinel.json");
        std::fs::write(&outside_file, b"OUTSIDE_SENTINEL").unwrap();

        let sym_dir = tmp.path().join("sym_dir");
        symlink(&outside_dir, &sym_dir).unwrap();

        assert!(write_json_atomic(
            &sym_dir.join("manifest.json"),
            &serde_json::json!({"ok": true})
        )
        .is_err());
        assert!(!outside_dir.join("manifest.json").exists());

        assert!(write_json_atomic(
            &sym_dir.join("sub").join("manifest.json"),
            &serde_json::json!({"ok": true})
        )
        .is_err());
        assert!(!existing_sub.join("manifest.json").exists());

        let real_dir = tmp.path().join("real_dir");
        std::fs::create_dir(&real_dir).unwrap();
        let planted = real_dir.join("result.json");
        symlink(&outside_file, &planted).unwrap();
        assert!(write_json_atomic(&planted, &serde_json::json!({"ok": true})).is_err());
        assert_eq!(std::fs::read(&outside_file).unwrap(), b"OUTSIDE_SENTINEL");
    }
}
