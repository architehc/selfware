//! Meta-Learning
//!
//! Tracks which improvement strategies are most effective and adjusts priorities.
//! Uses exponential moving averages to weight category priorities based on
//! historical success rates.

use anyhow::Result;
use serde::{Deserialize, Serialize};
use std::collections::HashMap;
use std::path::{Path, PathBuf};
use std::sync::{Mutex, OnceLock};
use std::time::{SystemTime, UNIX_EPOCH};

use super::self_edit::{ImprovementCategory, ImprovementRecord};

static FAILED_LOAD_PATHS: OnceLock<Mutex<HashMap<PathBuf, String>>> = OnceLock::new();

fn failed_load_paths() -> &'static Mutex<HashMap<PathBuf, String>> {
    FAILED_LOAD_PATHS.get_or_init(|| Mutex::new(HashMap::new()))
}

fn latch_load_failure(path: &Path, reason: impl Into<String>) {
    if let Ok(mut guard) = failed_load_paths().lock() {
        guard.insert(path.to_path_buf(), reason.into());
    }
}

fn clear_load_failure(path: &Path) {
    if let Ok(mut guard) = failed_load_paths().lock() {
        guard.remove(path);
    }
}

fn is_macos_system_root_symlink(path: &Path) -> bool {
    #[cfg(target_os = "macos")]
    {
        (path == Path::new("/var")
            && std::fs::read_link(path).ok().as_deref() == Some(Path::new("private/var")))
            || (path == Path::new("/tmp")
                && std::fs::read_link(path).ok().as_deref() == Some(Path::new("private/tmp")))
            || (path == Path::new("/etc")
                && std::fs::read_link(path).ok().as_deref() == Some(Path::new("private/etc")))
    }
    #[cfg(not(target_os = "macos"))]
    {
        let _ = path;
        false
    }
}

fn check_meta_parent_dir(path: &Path, create_missing: bool) -> Result<bool> {
    let Some(parent) = path.parent().filter(|p| !p.as_os_str().is_empty()) else {
        return Ok(true);
    };
    let mut parent_exists = false;
    for (idx, anc) in parent.ancestors().enumerate() {
        if anc.as_os_str().is_empty() {
            break;
        }
        if is_macos_system_root_symlink(anc) {
            if idx == 0 && std::fs::metadata(anc).is_ok_and(|m| m.is_dir()) {
                parent_exists = true;
            }
            continue;
        }
        match std::fs::symlink_metadata(anc) {
            Ok(meta) => {
                if meta.file_type().is_symlink() || !meta.is_dir() {
                    anyhow::bail!(
                        "Refusing meta-learner ancestor that is a symlink or non-directory: {}",
                        anc.display()
                    );
                }
                if idx == 0 {
                    parent_exists = true;
                }
            }
            Err(e) if e.kind() == std::io::ErrorKind::NotFound => continue,
            Err(e) => return Err(e.into()),
        }
    }
    if parent_exists {
        return Ok(true);
    }
    if !create_missing {
        return Ok(false);
    }
    std::fs::create_dir_all(parent)?;
    for anc in parent.ancestors() {
        if anc.as_os_str().is_empty() {
            break;
        }
        if is_macos_system_root_symlink(anc) {
            continue;
        }
        let pm = std::fs::symlink_metadata(anc)?;
        if pm.file_type().is_symlink() || !pm.is_dir() {
            anyhow::bail!(
                "Refusing meta-learner ancestor that is a symlink or non-directory: {}",
                anc.display()
            );
        }
    }
    Ok(true)
}

/// Score tracking for an improvement strategy/category
#[derive(Debug, Clone, Serialize, Deserialize)]
pub struct StrategyScore {
    pub category: ImprovementCategory,
    pub attempts: usize,
    pub successes: usize,
    pub avg_effectiveness: f64,
    pub last_attempted: u64,
    /// Cooldown: skip this category until this timestamp
    pub cooldown_until: u64,
}

impl StrategyScore {
    pub fn new(category: ImprovementCategory) -> Self {
        Self {
            category,
            attempts: 0,
            successes: 0,
            avg_effectiveness: 0.0,
            last_attempted: 0,
            cooldown_until: 0,
        }
    }

    /// Success rate (0.0 - 1.0)
    pub fn success_rate(&self) -> f64 {
        if self.attempts == 0 {
            0.5 // prior: assume moderate success for untried categories
        } else {
            self.successes as f64 / self.attempts as f64
        }
    }

    /// Whether this category is in cooldown
    pub fn in_cooldown(&self) -> bool {
        let now = SystemTime::now()
            .duration_since(UNIX_EPOCH)
            .unwrap_or_default()
            .as_secs();
        now < self.cooldown_until
    }

    /// Priority weight for this category (combines success rate and effectiveness)
    pub fn priority_weight(&self) -> f64 {
        if self.in_cooldown() {
            return 0.0;
        }
        // Blend success rate with effectiveness, with a prior toward exploration
        let exploration_bonus = if self.attempts < 3 { 0.2 } else { 0.0 };
        0.5 * self.success_rate() + 0.5 * self.avg_effectiveness.max(0.0) + exploration_bonus
    }
}

/// Meta-learner that tracks strategy effectiveness
pub struct MetaLearner {
    scores: HashMap<ImprovementCategory, StrategyScore>,
    /// EMA alpha for effectiveness updates
    alpha: f64,
    /// Cooldown duration in seconds after a failure
    cooldown_secs: u64,
    /// Path for persistence
    persist_path: PathBuf,
}

impl MetaLearner {
    pub fn new() -> Self {
        let persist_path = dirs::data_local_dir()
            .unwrap_or_else(|| PathBuf::from("."))
            .join("selfware")
            .join("improvements")
            .join("meta_learner.json");
        Self::with_path(persist_path)
    }

    /// Construct a `MetaLearner` backed by an explicit persistence path.
    ///
    /// Only `ErrorKind::NotFound` (with no symlink/file blocker in the parent
    /// chain) starts clean (`state_load_failed() == false`). Any symlink,
    /// non-regular file, `PermissionDenied`, read error, or JSON parse failure
    /// latches `state_load_failed() == true` so subsequent updates refuse to
    /// overwrite the unreadable/corrupt file on disk.
    pub fn with_path(persist_path: PathBuf) -> Self {
        let scores = match Self::load_scores(&persist_path) {
            Ok(scores) => scores,
            Err(err) => {
                tracing::warn!(
                    "Failed to load meta-learner state from {}: {}; refusing overwrites until reload succeeds",
                    persist_path.display(),
                    err
                );
                HashMap::new()
            }
        };

        Self {
            scores,
            alpha: 0.3,
            cooldown_secs: 3600, // 1 hour cooldown after failure
            persist_path,
        }
    }

    /// Whether the most recent load for `persist_path` failed for a reason
    /// other than genuine `NotFound`.
    pub fn state_load_failed(&self) -> bool {
        self.state_load_error().is_some()
    }

    /// The latched load failure message for `persist_path`, if any.
    pub fn state_load_error(&self) -> Option<String> {
        failed_load_paths()
            .lock()
            .ok()
            .and_then(|g| g.get(&self.persist_path).cloned())
    }

    /// Re-attempt loading persisted scores from disk. Clears `state_load_failed`
    /// only when a valid load succeeds or the file is genuinely `NotFound`.
    pub fn reload(&mut self) -> Result<()> {
        let loaded = Self::load_scores(&self.persist_path)?;
        self.scores = loaded;
        Ok(())
    }

    /// Update weights from an improvement record and persist, returning `Err`
    /// if persistence fails or is blocked by a latched load failure.
    pub fn try_update_weights(&mut self, record: &ImprovementRecord) -> Result<()> {
        // If a proposal was skipped before evaluation (e.g. trivial comment rewrite),
        // do not treat it as an attempted failure or penalize its effectiveness.
        if record.status == crate::cognitive::self_edit::ProposalStatus::SkippedTrivial {
            tracing::info!(
                category = ?record.category,
                "Skipped trivial proposal recorded without penalizing strategy effectiveness"
            );
            return Ok(());
        }

        if let Some(reason) = self.state_load_error() {
            anyhow::bail!(
                "Refusing to update and overwrite meta-learner state {} after failed load: {}",
                self.persist_path.display(),
                reason
            );
        }

        let score = self
            .scores
            .entry(record.category.clone())
            .or_insert_with(|| StrategyScore::new(record.category.clone()));

        score.attempts += 1;
        score.last_attempted = record.completed_at;

        if record.status == crate::cognitive::self_edit::ProposalStatus::EvaluatedSuccess {
            score.successes += 1;
        }

        // Non-compiling proposals penalize effectiveness
        let eff =
            if record.status == crate::cognitive::self_edit::ProposalStatus::VerificationFailed {
                -1.0
            } else {
                record.effectiveness_score
            };

        // Exponential moving average for effectiveness
        if score.attempts == 1 {
            score.avg_effectiveness = eff;
        } else {
            score.avg_effectiveness =
                self.alpha * eff + (1.0 - self.alpha) * score.avg_effectiveness;
        }

        // Apply cooldown on failure (verification failed, rolled back, or regression)
        if record.status == crate::cognitive::self_edit::ProposalStatus::VerificationFailed
            || record.status == crate::cognitive::self_edit::ProposalStatus::EvaluatedRegression
            || record.rolled_back
            || eff < 0.0
        {
            let now = SystemTime::now()
                .duration_since(UNIX_EPOCH)
                .unwrap_or_default()
                .as_secs();
            score.cooldown_until = now + self.cooldown_secs;
        }

        self.save()
    }

    /// Update weights from an improvement record
    pub fn update_weights(&mut self, record: &ImprovementRecord) {
        if let Err(e) = self.try_update_weights(record) {
            tracing::warn!("Failed to persist meta-learner state: {}", e);
        }
    }

    /// Checked strategy ranking that returns `Err` when `state_load_failed` is latched.
    pub fn try_analyze_strategies(&self) -> Result<Vec<(ImprovementCategory, f64)>> {
        if let Some(reason) = self.state_load_error() {
            anyhow::bail!(
                "Refusing to rank strategies from meta-learner state {} after failed load: {}",
                self.persist_path.display(),
                reason
            );
        }

        let mut ranked: Vec<_> = self
            .scores
            .iter()
            .map(|(cat, score)| (cat.clone(), score.priority_weight()))
            .collect();

        // Add default scores for categories not yet tracked
        let all_categories = vec![
            ImprovementCategory::PromptTemplate,
            ImprovementCategory::ToolPipeline,
            ImprovementCategory::ErrorHandling,
            ImprovementCategory::VerificationLogic,
            ImprovementCategory::ContextManagement,
            ImprovementCategory::CodeQuality,
            ImprovementCategory::NewCapability,
        ];

        for cat in all_categories {
            if !self.scores.contains_key(&cat) {
                // Untried categories get an exploration bonus
                ranked.push((cat, 0.7));
            }
        }

        ranked.sort_by(|a, b| b.1.partial_cmp(&a.1).unwrap_or(std::cmp::Ordering::Equal));
        Ok(ranked)
    }

    /// Get ranked strategy recommendations (returns empty when `state_load_failed`
    /// is latched so a failed load never emits `0.7` exploration priors).
    pub fn analyze_strategies(&self) -> Vec<(ImprovementCategory, f64)> {
        self.try_analyze_strategies().unwrap_or_default()
    }

    /// Checked priority weighting that returns `Err` when `state_load_failed` is latched.
    pub fn try_weight_priority(
        &self,
        category: &ImprovementCategory,
        base_priority: f64,
    ) -> Result<f64> {
        if let Some(reason) = self.state_load_error() {
            anyhow::bail!(
                "Refusing to weight target priority from meta-learner state {} after failed load: {}",
                self.persist_path.display(),
                reason
            );
        }
        let weight = self
            .scores
            .get(category)
            .map(|s| s.priority_weight())
            .unwrap_or(0.7); // exploration prior for unknown categories
        Ok(base_priority * weight)
    }

    /// Apply category weight to an improvement target's priority (returns `0.0`
    /// when `state_load_failed` is latched so a failed load never boosts priority).
    pub fn weight_priority(&self, category: &ImprovementCategory, base_priority: f64) -> f64 {
        self.try_weight_priority(category, base_priority)
            .unwrap_or(0.0)
    }

    /// Get score for a specific category
    pub fn get_score(&self, category: &ImprovementCategory) -> Option<&StrategyScore> {
        self.scores.get(category)
    }

    pub fn save(&self) -> Result<()> {
        if let Some(reason) = self.state_load_error() {
            anyhow::bail!(
                "Refusing to overwrite meta-learner state {} after failed load: {}",
                self.persist_path.display(),
                reason
            );
        }
        check_meta_parent_dir(&self.persist_path, true)?;
        match std::fs::symlink_metadata(&self.persist_path) {
            Ok(meta) if meta.file_type().is_symlink() || !meta.is_file() => {
                anyhow::bail!(
                    "Refusing to overwrite symlink or non-regular meta-learner state {}",
                    self.persist_path.display()
                );
            }
            Ok(_) => {}
            Err(e) if e.kind() == std::io::ErrorKind::NotFound => {}
            Err(e) => return Err(e.into()),
        }
        let content = serde_json::to_string_pretty(&self.scores)?;
        crate::session::checkpoint::write_bytes_atomically(
            &self.persist_path,
            content.as_bytes(),
            0o600,
        )?;
        Ok(())
    }

    pub fn load_scores(path: &Path) -> Result<HashMap<ImprovementCategory, StrategyScore>> {
        let res = (|| -> Result<HashMap<ImprovementCategory, StrategyScore>> {
            if !check_meta_parent_dir(path, false)? {
                return Ok(HashMap::new());
            }
            match std::fs::symlink_metadata(path) {
                Err(e) if e.kind() == std::io::ErrorKind::NotFound => {
                    return Ok(HashMap::new());
                }
                Err(e) => return Err(e.into()),
                Ok(meta) => {
                    if meta.file_type().is_symlink() || !meta.is_file() {
                        anyhow::bail!(
                            "Refusing to load symlink or non-regular meta-learner state {}",
                            path.display()
                        );
                    }
                }
            }
            let content = crate::tools::file::read_to_string_capped(
                path,
                crate::tools::file::MAX_SOURCE_READ_SIZE,
            )?;
            let scores = serde_json::from_str(&content)?;
            Ok(scores)
        })();
        match &res {
            Ok(_) => clear_load_failure(path),
            Err(err) => latch_load_failure(path, err.to_string()),
        }
        res
    }
}

impl Default for MetaLearner {
    fn default() -> Self {
        Self::new()
    }
}

#[cfg(test)]
#[path = "../../tests/unit/cognitive/meta_learning/meta_learning_test.rs"]
mod tests;

#[cfg(test)]
mod state_latch_tests {
    use super::*;
    use crate::cognitive::self_edit::ProposalStatus;

    fn sample_record() -> ImprovementRecord {
        ImprovementRecord {
            target_id: "imp-latch".to_string(),
            category: ImprovementCategory::ErrorHandling,
            description: "test".to_string(),
            before_metrics: None,
            after_metrics: None,
            git_commits: vec![],
            verified: true,
            rolled_back: false,
            effectiveness_score: 0.9,
            completed_at: 100,
            status: ProposalStatus::EvaluatedSuccess,
        }
    }

    #[test]
    fn corrupt_or_symlink_meta_learner_latches_load_failure_and_refuses_overwrite() {
        let dir = tempfile::tempdir().unwrap();

        // 1. Genuine NotFound starts clean and persists normally.
        let fresh_path = dir.path().join("fresh_meta.json");
        let mut fresh = MetaLearner::with_path(fresh_path.clone());
        assert!(!fresh.state_load_failed());
        fresh.try_update_weights(&sample_record()).unwrap();
        assert!(fresh_path.is_file());

        // 2. Corrupt JSON latches `state_load_failed` and refuses to overwrite original bytes.
        let corrupt_path = dir.path().join("corrupt_meta.json");
        std::fs::write(&corrupt_path, "{corrupt-meta-json").unwrap();
        assert!(MetaLearner::load_scores(&corrupt_path).is_err());
        let mut corrupt = MetaLearner::with_path(corrupt_path.clone());
        assert!(corrupt.state_load_failed());
        assert!(corrupt.try_update_weights(&sample_record()).is_err());
        assert!(corrupt.save().is_err());
        corrupt.update_weights(&sample_record());
        assert_eq!(
            std::fs::read_to_string(&corrupt_path).unwrap(),
            "{corrupt-meta-json",
            "corrupt meta_learner.json must never be overwritten by empty map"
        );

        // Removing the corrupt file and reloading clears the latch (NotFound).
        std::fs::remove_file(&corrupt_path).unwrap();
        corrupt.reload().unwrap();
        assert!(!corrupt.state_load_failed());
        corrupt.try_update_weights(&sample_record()).unwrap();
        assert!(corrupt_path.is_file());

        // 3. Dangling symlink must NOT look like NotFound — it latches failure and refuses write.
        #[cfg(unix)]
        {
            let dangling = dir.path().join("dangling_meta.json");
            std::os::unix::fs::symlink(dir.path().join("missing.json"), &dangling).unwrap();
            assert!(MetaLearner::load_scores(&dangling).is_err());
            let mut linked = MetaLearner::with_path(dangling.clone());
            assert!(linked.state_load_failed());
            assert!(linked.try_update_weights(&sample_record()).is_err());
            assert!(linked.save().is_err());
            assert!(
                std::fs::symlink_metadata(&dangling)
                    .unwrap()
                    .file_type()
                    .is_symlink(),
                "dangling symlink must remain untouched"
            );
        }
    }

    #[test]
    fn latched_meta_learner_withholds_exploration_priors_and_priority_weights() {
        let dir = tempfile::tempdir().unwrap();

        // Corrupt meta_learner.json must NOT produce 0.7 exploration rankings or weight boosts.
        let corrupt_path = dir.path().join("corrupt_ranking_meta.json");
        std::fs::write(&corrupt_path, "{corrupt-rankings").unwrap();
        let mut learner = MetaLearner::with_path(corrupt_path.clone());
        assert!(learner.state_load_failed());
        assert!(learner.try_analyze_strategies().is_err());
        assert!(
            learner.analyze_strategies().is_empty(),
            "latched MetaLearner must return empty strategies rather than 0.7 exploration priors"
        );
        assert!(learner
            .try_weight_priority(&ImprovementCategory::CodeQuality, 0.8)
            .is_err());
        assert_eq!(
            learner.weight_priority(&ImprovementCategory::CodeQuality, 0.8),
            0.0,
            "latched MetaLearner must return 0.0 priority weight"
        );

        #[cfg(unix)]
        {
            use std::os::unix::fs::PermissionsExt;

            // Live symlink is also latched and withholds exploration priors.
            let real_target = dir.path().join("real_scores.json");
            std::fs::write(&real_target, "{}").unwrap();
            let live_link = dir.path().join("live_link_meta.json");
            std::os::unix::fs::symlink(&real_target, &live_link).unwrap();
            let linked = MetaLearner::with_path(live_link);
            assert!(linked.state_load_failed());
            assert!(linked.try_analyze_strategies().is_err());
            assert!(linked.analyze_strategies().is_empty());
            assert_eq!(
                linked.weight_priority(&ImprovementCategory::ErrorHandling, 0.9),
                0.0
            );

            // Unreadable chmod 000 regular file is latched and withholds priors.
            if unsafe { libc::geteuid() } != 0 {
                let unreadable = dir.path().join("unreadable_meta.json");
                std::fs::write(&unreadable, "{}").unwrap();
                std::fs::set_permissions(&unreadable, std::fs::Permissions::from_mode(0o000))
                    .unwrap();
                let locked = MetaLearner::with_path(unreadable.clone());
                std::fs::set_permissions(&unreadable, std::fs::Permissions::from_mode(0o600))
                    .unwrap();
                assert!(locked.state_load_failed());
                assert!(locked.try_analyze_strategies().is_err());
                assert!(locked.analyze_strategies().is_empty());
                assert!(locked
                    .try_weight_priority(&ImprovementCategory::ToolPipeline, 0.5)
                    .is_err());
                assert_eq!(
                    locked.weight_priority(&ImprovementCategory::ToolPipeline, 0.5),
                    0.0
                );
            }
        }

        // Removing the corrupt file and reloading restores normal 0.7 exploration rankings.
        std::fs::remove_file(&corrupt_path).unwrap();
        learner.reload().unwrap();
        assert!(!learner.state_load_failed());
        let recovered = learner.try_analyze_strategies().unwrap();
        assert_eq!(recovered.len(), 7);
        assert!(
            (learner
                .try_weight_priority(&ImprovementCategory::CodeQuality, 0.8)
                .unwrap()
                - 0.56)
                .abs()
                < 1e-9
        );
    }
}
