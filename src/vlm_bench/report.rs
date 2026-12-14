//! JSON + Markdown report output for VLM benchmark results.

use serde::{Deserialize, Serialize};

use super::scoring::{LevelScore, Rating};
use super::Difficulty;

/// Report for a single benchmark level.
#[derive(Debug, Clone, Serialize, Deserialize)]
pub struct LevelReport {
    /// Level name.
    pub name: String,
    /// Difficulty tier.
    pub difficulty: Difficulty,
    /// Level description.
    pub description: String,
    /// Number of scenarios evaluated.
    pub scenario_count: usize,
    /// Average accuracy across scenarios (0.0–1.0).
    pub score: f64,
    /// Garden-aesthetic rating.
    pub rating: Rating,
    /// Total tokens consumed.
    pub total_tokens: u64,
    /// Average latency per scenario in milliseconds.
    pub avg_latency_ms: f64,
    /// Individual scenario scores.
    pub scores: Vec<LevelScore>,
}

/// Complete benchmark report.
#[derive(Debug, Clone, Serialize, Deserialize)]
pub struct BenchReport {
    /// ISO 8601 timestamp.
    pub timestamp: String,
    /// Model identifier.
    pub model: String,
    /// Endpoint used.
    pub endpoint: String,
    /// Per-level reports.
    pub levels: Vec<LevelReport>,
    /// Overall score (average of level scores).
    pub overall_score: f64,
    /// Overall rating.
    pub overall_rating: Rating,
    /// Total tokens consumed across all levels.
    pub total_tokens: u64,
    /// Total wall-clock duration in seconds.
    pub total_duration_secs: f64,
}

impl BenchReport {
    /// Serialize to JSON string.
    pub fn to_json(&self) -> serde_json::Result<String> {
        serde_json::to_string_pretty(self)
    }

    /// Render as a Markdown summary table.
    pub fn to_markdown(&self) -> String {
        let mut md = String::new();

        md.push_str(&format!("# VLM Benchmark Report — {} \n", self.model));
        md.push_str(&format!(
            "**Date**: {} | **Endpoint**: {}\n\n",
            self.timestamp, self.endpoint
        ));

        md.push_str("| Level | Difficulty | Score | Rating | Tokens | Avg Latency |\n");
        md.push_str("|-------|-----------|-------|--------|--------|-------------|\n");

        for level in &self.levels {
            md.push_str(&format!(
                "| {} | {} | {:.0}% | {} | {} | {:.1}s |\n",
                level.name,
                level.difficulty,
                level.score * 100.0,
                rating_with_emoji(level.rating),
                format_tokens(level.total_tokens),
                level.avg_latency_ms / 1000.0,
            ));
        }

        md.push_str(&format!(
            "\n**Overall**: {:.0}% — {}\n",
            self.overall_score * 100.0,
            rating_with_emoji(self.overall_rating),
        ));
        md.push_str(&format!(
            "**Total tokens**: {} | **Duration**: {:.1}s\n",
            format_tokens(self.total_tokens),
            self.total_duration_secs,
        ));

        md
    }

    /// Write report files to the output directory.
    pub fn write_to_dir(&self, dir: &std::path::Path) -> anyhow::Result<()> {
        validate_no_symlink_output_dir(dir)?;
        std::fs::create_dir_all(dir)?;

        let dir_meta = std::fs::symlink_metadata(dir)?;
        if dir_meta.file_type().is_symlink() || !dir_meta.is_dir() {
            anyhow::bail!(
                "refusing non-directory or symlinked output directory: {}",
                dir.display()
            );
        }
        let canonical_dir = std::fs::canonicalize(dir)?;

        let json_path = dir.join("vlm_benchmark_report.json");
        let md_path = dir.join("vlm_benchmark_report.md");

        crate::session::checkpoint::write_bytes_atomically(
            &json_path,
            self.to_json()?.as_bytes(),
            0o644,
        )?;
        crate::session::checkpoint::write_bytes_atomically(
            &md_path,
            self.to_markdown().as_bytes(),
            0o644,
        )?;

        let post_dir_meta = std::fs::symlink_metadata(dir)?;
        if post_dir_meta.file_type().is_symlink() || !post_dir_meta.is_dir() {
            anyhow::bail!(
                "output directory {} changed to a symlink or non-directory during write",
                dir.display()
            );
        }
        let post_canonical_dir = std::fs::canonicalize(dir)?;
        if post_canonical_dir != canonical_dir {
            anyhow::bail!(
                "output directory {} canonical path shifted during write",
                dir.display()
            );
        }

        for report_path in [&json_path, &md_path] {
            let meta = std::fs::symlink_metadata(report_path)?;
            if meta.file_type().is_symlink() || !meta.file_type().is_file() {
                anyhow::bail!(
                    "report output {} is not a regular file",
                    report_path.display()
                );
            }
            #[cfg(unix)]
            {
                use std::os::unix::fs::MetadataExt;
                if meta.nlink() != 1 {
                    anyhow::bail!(
                        "report output {} must be a single-link regular file (nlink={})",
                        report_path.display(),
                        meta.nlink()
                    );
                }
            }
            let canonical_report = std::fs::canonicalize(report_path)?;
            if canonical_report.parent() != Some(post_canonical_dir.as_path()) {
                anyhow::bail!(
                    "report output {} escaped canonical output directory {}",
                    report_path.display(),
                    post_canonical_dir.display()
                );
            }
        }

        Ok(())
    }
}

fn is_macos_system_root_symlink(
    candidate: &std::path::Path,
    raw_dir: &std::path::Path,
    full_dir: &std::path::Path,
) -> bool {
    #[cfg(target_os = "macos")]
    {
        candidate != raw_dir
            && candidate != full_dir
            && ((candidate == std::path::Path::new("/var")
                && std::fs::read_link(candidate).ok().as_deref()
                    == Some(std::path::Path::new("private/var")))
                || (candidate == std::path::Path::new("/tmp")
                    && std::fs::read_link(candidate).ok().as_deref()
                        == Some(std::path::Path::new("private/tmp")))
                || (candidate == std::path::Path::new("/etc")
                    && std::fs::read_link(candidate).ok().as_deref()
                        == Some(std::path::Path::new("private/etc"))))
    }
    #[cfg(not(target_os = "macos"))]
    {
        let _ = (candidate, raw_dir, full_dir);
        false
    }
}

fn inspect_no_symlink_dir_candidate(
    candidate: &std::path::Path,
    is_target_leaf: bool,
    raw_dir: &std::path::Path,
    full_dir: &std::path::Path,
) -> anyhow::Result<()> {
    match std::fs::symlink_metadata(candidate) {
        Ok(meta) => {
            if meta.file_type().is_symlink() {
                if is_target_leaf
                    || !is_macos_system_root_symlink(candidate, raw_dir, full_dir)
                    || !std::fs::metadata(candidate).is_ok_and(|m| m.is_dir())
                {
                    anyhow::bail!(
                        "refusing symlinked output directory or ancestor: {}",
                        candidate.display()
                    );
                }
            } else if !meta.is_dir() {
                anyhow::bail!(
                    "refusing non-directory output path or ancestor: {}",
                    candidate.display()
                );
            }
            Ok(())
        }
        Err(err) if err.kind() == std::io::ErrorKind::NotFound => Ok(()),
        Err(err) => anyhow::bail!(
            "failed to inspect output directory or ancestor {}: {err}",
            candidate.display()
        ),
    }
}

fn validate_no_symlink_output_dir(dir: &std::path::Path) -> anyhow::Result<()> {
    if dir.as_os_str().is_empty() {
        anyhow::bail!("output directory path must not be empty");
    }
    let full_dir = if dir.is_absolute() {
        dir.to_path_buf()
    } else {
        std::env::current_dir()?.join(dir)
    };

    let mut cur = std::path::PathBuf::new();
    let comps: Vec<_> = dir.components().collect();
    for (idx, comp) in comps.iter().enumerate() {
        cur.push(comp.as_os_str());
        if cur.as_os_str() == "." || cur.as_os_str().is_empty() {
            continue;
        }
        let is_leaf = idx + 1 == comps.len();
        inspect_no_symlink_dir_candidate(&cur, is_leaf, dir, &full_dir)?;
    }

    for (idx, anc) in full_dir.ancestors().enumerate() {
        if anc.as_os_str().is_empty() {
            continue;
        }
        inspect_no_symlink_dir_candidate(anc, idx == 0, dir, &full_dir)?;
    }
    Ok(())
}

/// Format a token count with thousand separators.
fn format_tokens(n: u64) -> String {
    let s = n.to_string();
    let mut result = String::new();
    for (i, ch) in s.chars().rev().enumerate() {
        if i > 0 && i % 3 == 0 {
            result.push(',');
        }
        result.push(ch);
    }
    result.chars().rev().collect()
}

fn rating_with_emoji(rating: Rating) -> String {
    match rating {
        Rating::Bloom => "BLOOM \u{1F338}".into(),
        Rating::Grow => "GROW \u{1F33F}".into(),
        Rating::Wilt => "WILT \u{1F940}".into(),
        Rating::Frost => "FROST \u{2744}\u{FE0F}".into(),
    }
}

#[cfg(test)]
#[path = "../../tests/unit/vlm_bench/report/report_test.rs"]
mod tests;

#[cfg(all(test, unix))]
mod symlink_safety_tests {
    use super::*;
    use std::os::unix::fs::symlink;

    fn minimal_report() -> BenchReport {
        BenchReport {
            timestamp: "2026-12-12T00:00:00Z".into(),
            model: "test-vlm".into(),
            endpoint: "http://127.0.0.1:8787/v1".into(),
            levels: Vec::new(),
            overall_score: 1.0,
            overall_rating: Rating::Bloom,
            total_tokens: 42,
            total_duration_secs: 0.5,
        }
    }

    #[test]
    fn write_to_dir_rejects_symlink_dirs_ancestors_and_output_files() {
        let tmp = tempfile::tempdir().unwrap();
        let outside_dir = tmp.path().join("outside_dir");
        std::fs::create_dir(&outside_dir).unwrap();
        let outside_file = tmp.path().join("outside_sentinel.txt");
        std::fs::write(&outside_file, b"OUTSIDE_SENTINEL").unwrap();

        let report = minimal_report();

        // 1. Direct symlinked output directory -> rejected without writing into outside_dir
        let sym_out = tmp.path().join("sym_out");
        symlink(&outside_dir, &sym_out).unwrap();
        assert!(
            report.write_to_dir(&sym_out).is_err(),
            "symlinked output_dir must be rejected"
        );
        assert!(
            std::fs::read_dir(&outside_dir).unwrap().next().is_none(),
            "outside_dir must stay untouched"
        );

        // 2. Symlinked ancestor directory -> rejected BEFORE create_dir_all creates subdirs outside
        let nested_under_sym = sym_out.join("nested").join("reports");
        assert!(
            report.write_to_dir(&nested_under_sym).is_err(),
            "symlinked ancestor directory must be rejected"
        );
        assert!(
            !outside_dir.join("nested").exists(),
            "create_dir_all must not run through a symlinked ancestor"
        );

        // 3. Valid real output directory -> succeeds, creates single-link regular files inside dir
        let real_out = tmp.path().join("real_reports").join("run1");
        report
            .write_to_dir(&real_out)
            .expect("real output directory must succeed");
        assert!(real_out.join("vlm_benchmark_report.json").is_file());
        assert!(real_out.join("vlm_benchmark_report.md").is_file());

        // 4. Symlinked report file inside real output directory -> rejected without overwriting outside_file
        let real_with_sym_file = tmp.path().join("real_with_sym_file");
        std::fs::create_dir(&real_with_sym_file).unwrap();
        symlink(
            &outside_file,
            real_with_sym_file.join("vlm_benchmark_report.json"),
        )
        .unwrap();
        assert!(
            report.write_to_dir(&real_with_sym_file).is_err(),
            "symlinked report output file must be rejected"
        );
        assert_eq!(
            std::fs::read(&outside_file).unwrap(),
            b"OUTSIDE_SENTINEL",
            "outside target of symlinked report file must not be modified"
        );
    }
}
