//! Project types and scaffolding for long-running tests.

use crate::safety::git_exec::{GitScope, SanitizedGitExt};
use std::path::Path;
use std::process::Command;

/// The type of project to create.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum ProjectType {
    /// Rust project (Cargo).
    Rust,
    /// Python project.
    Python,
    /// Go project.
    Go,
    /// Template-based project.
    Template,
}

impl ProjectType {
    /// Detect the project type from a directory.
    pub fn detect(dir: &Path) -> Option<Self> {
        if dir.join("Cargo.toml").exists() {
            Some(Self::Rust)
        } else if dir.join("go.mod").exists() {
            Some(Self::Go)
        } else if dir.join("setup.py").exists()
            || dir.join("pyproject.toml").exists()
            || dir.read_dir().ok()?.any(|e| {
                e.ok()
                    .map(|e| e.path().extension().map(|e| e == "py").unwrap_or(false))
                    .unwrap_or(false)
            })
        {
            Some(Self::Python)
        } else {
            None
        }
    }

    /// Get the file extension for source files.
    pub fn source_extension(&self) -> &'static str {
        match self {
            Self::Rust => "rs",
            Self::Python => "py",
            Self::Go => "go",
            Self::Template => "",
        }
    }

    /// Get the test command for this project type.
    pub fn test_command(&self) -> Vec<&'static str> {
        match self {
            Self::Rust => vec!["cargo", "test"],
            Self::Python => vec!["python3", "-m", "pytest", "-v"],
            Self::Go => vec!["go", "test", "-v", "./..."],
            Self::Template => vec!["cargo", "test"],
        }
    }

    /// Get the check/compile command for this project type.
    pub fn check_command(&self) -> Vec<&'static str> {
        match self {
            Self::Rust => vec!["cargo", "check"],
            Self::Python => vec!["python3", "-m", "compileall", "-q", "."],
            Self::Go => vec!["go", "build", "./..."],
            Self::Template => vec!["cargo", "check"],
        }
    }
}

fn init_scaffold_git_repo(dir: &Path, initial_commit: bool) {
    let _ = Command::new("git")
        .sanitized_git(dir, GitScope::Internal)
        .args(["init", "-q"])
        .current_dir(dir)
        .output();

    if initial_commit {
        let _ = Command::new("git")
            .sanitized_git(dir, GitScope::Internal)
            .args(["add", "-A"])
            .current_dir(dir)
            .output();

        let _ = Command::new("git")
            .sanitized_git(dir, GitScope::Internal)
            .args([
                "-c",
                "user.name=selfware",
                "-c",
                "user.email=selfware@local",
                "-c",
                "commit.gpgsign=false",
                "commit",
                "-q",
                "-m",
                "init",
            ])
            .current_dir(dir)
            .output();
    }
}

/// Scaffolds a new greenfield Rust project.
pub fn scaffold_rust(name: &str, dir: &Path) -> std::io::Result<()> {
    let src_dir = dir.join("src");
    crate::session::checkpoint::validate_no_symlink_dir_and_ancestors(&src_dir)?;
    std::fs::create_dir_all(&src_dir)?;
    crate::session::checkpoint::validate_no_symlink_dir_and_ancestors(&src_dir)?;

    // Cargo.toml
    let cargo_toml = format!(
        r#"[package]
name = "{name}"
version = "0.1.0"
edition = "2021"
"#,
        name = name.replace("-", "_")
    );
    crate::session::checkpoint::write_bytes_atomically(
        &dir.join("Cargo.toml"),
        cargo_toml.as_bytes(),
        0o644,
    )?;

    // src/lib.rs
    crate::session::checkpoint::write_bytes_atomically(
        &src_dir.join("lib.rs"),
        b"// Implement here\n",
        0o644,
    )?;

    init_scaffold_git_repo(dir, true);

    Ok(())
}

/// Scaffolds a new Python project.
pub fn scaffold_python(dir: &Path) -> std::io::Result<()> {
    crate::session::checkpoint::validate_no_symlink_dir_and_ancestors(dir)?;
    std::fs::create_dir_all(dir)?;
    crate::session::checkpoint::validate_no_symlink_dir_and_ancestors(dir)?;

    init_scaffold_git_repo(dir, false);

    Ok(())
}

/// Scaffolds a new Go project.
pub fn scaffold_go(module: &str, dir: &Path) -> std::io::Result<()> {
    crate::session::checkpoint::validate_no_symlink_dir_and_ancestors(dir)?;
    std::fs::create_dir_all(dir)?;
    crate::session::checkpoint::validate_no_symlink_dir_and_ancestors(dir)?;

    // go.mod
    let go_mod = format!(
        r#"module {module}

go 1.21
"#,
        module = module
    );
    crate::session::checkpoint::write_bytes_atomically(
        &dir.join("go.mod"),
        go_mod.as_bytes(),
        0o644,
    )?;

    init_scaffold_git_repo(dir, true);

    Ok(())
}

/// Copies a template project.
pub fn scaffold_template(template: &str, templates_dir: &Path, dir: &Path) -> std::io::Result<()> {
    if template.is_empty()
        || template.contains('/')
        || template.contains('\\')
        || template.contains('\0')
        || template.contains("..")
    {
        return Err(std::io::Error::new(
            std::io::ErrorKind::InvalidInput,
            format!("Invalid template name: {}", template),
        ));
    }
    let src = templates_dir.join(template);
    if !src.exists() {
        return Err(std::io::Error::new(
            std::io::ErrorKind::NotFound,
            format!("Template not found: {}", src.display()),
        ));
    }

    // Copy template
    copy_dir_all(&src, dir)?;

    // Clean up build artifacts and any embedded git metadata
    let _ = std::fs::remove_dir_all(dir.join(".git"));
    let _ = std::fs::remove_dir_all(dir.join("target"));
    let _ = std::fs::remove_file(dir.join("Cargo.lock"));
    let _ = std::fs::remove_dir_all(dir.join("node_modules"));

    init_scaffold_git_repo(dir, true);

    Ok(())
}

fn read_regular_file_no_symlink(src: &Path) -> std::io::Result<(Vec<u8>, u32)> {
    #[cfg(unix)]
    {
        use std::io::Read;
        use std::os::unix::fs::{OpenOptionsExt, PermissionsExt};
        let mut file = std::fs::OpenOptions::new()
            .read(true)
            .custom_flags(libc::O_NOFOLLOW | libc::O_CLOEXEC)
            .open(src)?;
        let meta = file.metadata()?;
        if !meta.file_type().is_file() {
            return Err(std::io::Error::new(
                std::io::ErrorKind::InvalidInput,
                format!(
                    "Refusing to copy non-regular file in template: {}",
                    src.display()
                ),
            ));
        }
        let mode = meta.permissions().mode() & 0o777;
        let mut buf = Vec::with_capacity(meta.len() as usize);
        file.read_to_end(&mut buf)?;
        Ok((buf, if mode == 0 { 0o644 } else { mode }))
    }
    #[cfg(not(unix))]
    {
        let meta = std::fs::symlink_metadata(src)?;
        if meta.file_type().is_symlink() || !meta.file_type().is_file() {
            return Err(std::io::Error::new(
                std::io::ErrorKind::InvalidInput,
                format!(
                    "Refusing to copy non-regular file in template: {}",
                    src.display()
                ),
            ));
        }
        Ok((std::fs::read(src)?, 0o644))
    }
}

/// Recursively copy a directory, refusing symlinks on source, destination, and ancestors.
fn copy_dir_all(src: impl AsRef<Path>, dst: impl AsRef<Path>) -> std::io::Result<()> {
    let src = src.as_ref();
    let dst = dst.as_ref();
    let src_meta = std::fs::symlink_metadata(src)?;
    if src_meta.file_type().is_symlink() || !src_meta.is_dir() {
        return Err(std::io::Error::new(
            std::io::ErrorKind::InvalidInput,
            format!(
                "Refusing to copy symlink or non-directory template directory: {}",
                src.display()
            ),
        ));
    }
    crate::session::checkpoint::validate_no_symlink_dir_and_ancestors(dst)?;
    std::fs::create_dir_all(dst)?;
    crate::session::checkpoint::validate_no_symlink_dir_and_ancestors(dst)?;
    for entry in std::fs::read_dir(src)? {
        let entry = entry?;
        let entry_path = entry.path();
        let src_entry_meta = std::fs::symlink_metadata(&entry_path)?;
        let ty = src_entry_meta.file_type();
        if ty.is_symlink() {
            return Err(std::io::Error::new(
                std::io::ErrorKind::InvalidInput,
                format!(
                    "Refusing to copy symlink in template: {}",
                    entry_path.display()
                ),
            ));
        }
        let dst_entry = dst.join(entry.file_name());
        match std::fs::symlink_metadata(&dst_entry) {
            Ok(dst_meta) if dst_meta.file_type().is_symlink() => {
                return Err(std::io::Error::new(
                    std::io::ErrorKind::InvalidInput,
                    format!(
                        "Refusing to overwrite symlink destination: {}",
                        dst_entry.display()
                    ),
                ));
            }
            Ok(dst_meta) if ty.is_dir() && !dst_meta.is_dir() => {
                return Err(std::io::Error::new(
                    std::io::ErrorKind::InvalidInput,
                    format!(
                        "Refusing to replace non-directory destination with directory: {}",
                        dst_entry.display()
                    ),
                ));
            }
            Ok(dst_meta) if !ty.is_dir() && !dst_meta.file_type().is_file() => {
                return Err(std::io::Error::new(
                    std::io::ErrorKind::InvalidInput,
                    format!(
                        "Refusing to overwrite non-regular destination: {}",
                        dst_entry.display()
                    ),
                ));
            }
            Ok(_) => {}
            Err(e) if e.kind() == std::io::ErrorKind::NotFound => {}
            Err(e) => return Err(e),
        }
        if ty.is_dir() {
            copy_dir_all(&entry_path, &dst_entry)?;
        } else if ty.is_file() {
            let (bytes, mode) = read_regular_file_no_symlink(&entry_path)?;
            crate::session::checkpoint::write_bytes_atomically(&dst_entry, &bytes, mode)?;
        } else {
            return Err(std::io::Error::new(
                std::io::ErrorKind::InvalidInput,
                format!(
                    "Refusing to copy special file in template: {}",
                    entry_path.display()
                ),
            ));
        }
    }
    Ok(())
}

/// Test project evaluation result.
#[derive(Debug, Clone, PartialEq, Eq, Hash)]
pub enum ProjectStatus {
    /// All tests passed.
    Green,
    /// Some tests passed.
    Partial,
    /// Compiles but no tests or tests failed.
    Compiles,
    /// Code was written but doesn't compile.
    Wrote,
    /// Failed to produce code.
    Fail,
}

impl ProjectStatus {
    /// Determine status from test results.
    pub fn from_results(compiles: bool, passed: usize, failed: usize, src_lines: usize) -> Self {
        if compiles && passed > 0 && failed == 0 {
            Self::Green
        } else if compiles && passed > 0 {
            Self::Partial
        } else if compiles {
            Self::Compiles
        } else if src_lines > 2 {
            Self::Wrote
        } else {
            Self::Fail
        }
    }
}

impl std::fmt::Display for ProjectStatus {
    fn fmt(&self, f: &mut std::fmt::Formatter<'_>) -> std::fmt::Result {
        match self {
            Self::Green => write!(f, "GREEN"),
            Self::Partial => write!(f, "PARTIAL"),
            Self::Compiles => write!(f, "COMPILES"),
            Self::Wrote => write!(f, "WROTE"),
            Self::Fail => write!(f, "FAIL"),
        }
    }
}

/// Results from evaluating a project.
#[derive(Debug, Clone)]
pub struct ProjectResult {
    pub name: String,
    pub status: ProjectStatus,
    pub duration_secs: u64,
    pub steps: usize,
    pub src_lines: usize,
    pub compiles: bool,
    pub tests_passed: usize,
    pub tests_failed: usize,
    pub outcome_label: String,
}

impl ProjectResult {
    /// True when the runner subprocess finished rather than failing to spawn or panicking (`P1.4`).
    pub fn runner_process_finished(&self) -> bool {
        !self.outcome_label.starts_with("spawn error:") && self.outcome_label != "task panicked"
    }

    /// Reconcile project status and timeout checkpoint/outcome labels into a
    /// disambiguated [`crate::errors::TaskExecutionStatus`] (`P1.4`).
    pub fn task_status(&self) -> crate::errors::TaskExecutionStatus {
        use crate::errors::TaskExecutionStatus;
        if self.outcome_label == "timeout"
            || self.outcome_label == "task_timed_out"
            || crate::errors::is_timeout_error_text(&self.outcome_label)
        {
            return TaskExecutionStatus::TaskTimedOut;
        }
        match self.status {
            ProjectStatus::Green => TaskExecutionStatus::TaskSucceeded,
            ProjectStatus::Partial | ProjectStatus::Compiles | ProjectStatus::Wrote => {
                TaskExecutionStatus::TaskPartial
            }
            ProjectStatus::Fail => TaskExecutionStatus::TaskFailed,
        }
    }
}

#[cfg(test)]
#[path = "../../../tests/unit/bench_harness/long_running/project/project_test.rs"]
mod tests;

#[cfg(all(test, unix))]
mod symlink_safety_tests {
    use super::*;
    use std::os::unix::fs::symlink;

    #[test]
    fn scaffolds_and_copy_dir_all_reject_symlink_ancestors_and_planted_destinations() {
        let tmp = tempfile::tempdir().unwrap();
        let outside_dir = tmp.path().join("outside_dir");
        std::fs::create_dir(&outside_dir).unwrap();
        let outside_file = tmp.path().join("outside_sentinel.txt");
        std::fs::write(&outside_file, b"OUTSIDE_SENTINEL").unwrap();

        let sym_anc = tmp.path().join("sym_anc");
        symlink(&outside_dir, &sym_anc).unwrap();

        assert!(scaffold_rust("calc", &sym_anc.join("rust_proj")).is_err());
        assert!(!outside_dir.join("rust_proj").exists());

        assert!(scaffold_python(&sym_anc.join("py_proj")).is_err());
        assert!(!outside_dir.join("py_proj").exists());

        assert!(scaffold_go("example.com/app", &sym_anc.join("go_proj")).is_err());
        assert!(!outside_dir.join("go_proj").exists());

        let src_tpl = tmp.path().join("src_tpl");
        std::fs::create_dir_all(src_tpl.join("sub")).unwrap();
        std::fs::write(src_tpl.join("README.md"), b"hello\n").unwrap();
        std::fs::write(src_tpl.join("sub").join("lib.rs"), b"pub fn ok() {}\n").unwrap();

        // copy_dir_all under symlinked ancestor -> rejected before create_dir_all.
        assert!(copy_dir_all(&src_tpl, sym_anc.join("copied")).is_err());
        assert!(!outside_dir.join("copied").exists());

        // copy_dir_all over planted destination symlink -> rejected without modifying outside_file.
        let planted_dst = tmp.path().join("planted_dst");
        std::fs::create_dir_all(&planted_dst).unwrap();
        symlink(&outside_file, planted_dst.join("README.md")).unwrap();
        assert!(copy_dir_all(&src_tpl, &planted_dst).is_err());
        assert_eq!(std::fs::read(&outside_file).unwrap(), b"OUTSIDE_SENTINEL");

        // Valid copy_dir_all -> succeeds.
        let clean_dst = tmp.path().join("clean_dst");
        copy_dir_all(&src_tpl, &clean_dst).unwrap();
        assert_eq!(
            std::fs::read(clean_dst.join("README.md")).unwrap(),
            b"hello\n"
        );
        assert_eq!(
            std::fs::read(clean_dst.join("sub").join("lib.rs")).unwrap(),
            b"pub fn ok() {}\n"
        );
    }
}
