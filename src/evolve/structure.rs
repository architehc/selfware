//! Structural outline of the codebase for navigation: module → class → method.
//!
//! The graph shows module dependencies; this shows what's *inside* — every
//! `struct`/`enum`/`trait` (a "class") with the methods defined in its `impl`
//! blocks, plus free functions. It gives users a granular, visual way to drill
//! from a component into its types and their behavior.

use std::collections::BTreeMap;
use std::path::{Path, PathBuf};

use anyhow::Result;
use regex::Regex;
use serde::Serialize;
use std::sync::OnceLock;

use walkdir::WalkDir;

fn type_re() -> &'static Regex {
    static RE: OnceLock<Regex> = OnceLock::new();
    RE.get_or_init(|| {
        Regex::new(
            r"^\s*(?:pub(?:\s*\([^)]*\))?\s+)?(?:(?:unsafe|auto)\s+)*(struct|enum|trait)\s+(?:r#)?([A-Za-z_]\w*)",
        )
        .expect("type regex")
    })
}
fn impl_header_re() -> &'static Regex {
    static RE: OnceLock<Regex> = OnceLock::new();
    RE.get_or_init(|| {
        Regex::new(r"^\s*(?:(?:default|unsafe)\s+)*impl(?:\s+|<)").expect("impl header regex")
    })
}
fn fn_re() -> &'static Regex {
    static RE: OnceLock<Regex> = OnceLock::new();
    RE.get_or_init(|| {
        Regex::new(
            r##"^\s*(?:pub(?:\s*\([^)]*\))?\s+)?(?:(?:default|const|async|unsafe|safe|extern(?:\s+r?#*"[^"]*"#*)?)\s+)*fn\s+(?:r#)?([A-Za-z_]\w*)"##,
        )
        .expect("fn regex")
    })
}

#[derive(Debug, Clone, Serialize)]
pub struct Method {
    pub name: String,
    pub line: usize,
    pub is_pub: bool,
}

#[derive(Debug, Clone, Serialize)]
pub struct ClassEntry {
    pub name: String,
    /// struct | enum | trait
    pub kind: String,
    pub line: usize,
    pub methods: Vec<Method>,
}

#[derive(Debug, Clone, Serialize)]
pub struct FileStructure {
    pub module: String,
    pub path: String,
    pub classes: Vec<ClassEntry>,
    pub free_functions: Vec<Method>,
}

/// Complete structural outline together with explicit directory-walk omission counts.
#[derive(Debug, Clone, Serialize)]
pub struct StructureOutlineReport {
    pub files: Vec<FileStructure>,
    pub walk_errors: usize,
    pub skipped_symlinks: usize,
    pub skipped_private_dirs: usize,
    pub truncated: bool,
    pub complete: bool,
    pub partial: bool,
}

/// Walk `scan_dir` without following symlinks, collecting readable `.rs` source
/// files while recording exact `walk_errors`, `skipped_symlinks`, and
/// `skipped_private_dirs` counts instead of silently dropping omissions.
pub(crate) fn collect_rust_sources_with_walk_stats(
    scan_dir: &Path,
    optional_missing: bool,
    skip_test_suffix: bool,
) -> (Vec<(PathBuf, String)>, usize, usize, usize) {
    let mut files = Vec::new();
    let mut walk_errors = 0usize;
    let mut skipped_symlinks = 0usize;
    let mut skipped_private_dirs = 0usize;

    match std::fs::symlink_metadata(scan_dir) {
        Err(e) if e.kind() == std::io::ErrorKind::NotFound => {
            if !optional_missing {
                walk_errors = walk_errors.saturating_add(1);
            }
            return (files, walk_errors, skipped_symlinks, skipped_private_dirs);
        }
        Err(_) => {
            walk_errors = walk_errors.saturating_add(1);
            return (files, walk_errors, skipped_symlinks, skipped_private_dirs);
        }
        Ok(meta) => {
            if meta.file_type().is_symlink() {
                skipped_symlinks = skipped_symlinks.saturating_add(1);
                return (files, walk_errors, skipped_symlinks, skipped_private_dirs);
            }
            if !meta.is_dir() {
                walk_errors = walk_errors.saturating_add(1);
                return (files, walk_errors, skipped_symlinks, skipped_private_dirs);
            }
        }
    }

    if crate::safety::source_context::path_contains_private_discovery_state(scan_dir)
        || std::fs::canonicalize(scan_dir).ok().is_some_and(|c| {
            crate::safety::source_context::path_contains_private_discovery_state(&c)
        })
    {
        skipped_private_dirs = skipped_private_dirs.saturating_add(1);
        return (files, walk_errors, skipped_symlinks, skipped_private_dirs);
    }
    if crate::safety::source_context::discovery_root_is_private(scan_dir) {
        walk_errors = walk_errors.saturating_add(1);
        return (files, walk_errors, skipped_symlinks, skipped_private_dirs);
    }

    let mut it = WalkDir::new(scan_dir).follow_links(false).into_iter();
    while let Some(entry_res) = it.next() {
        let entry = match entry_res {
            Ok(entry) => entry,
            Err(_) => {
                walk_errors = walk_errors.saturating_add(1);
                continue;
            }
        };
        if entry.depth() == 0 {
            continue;
        }
        if entry.path_is_symlink() || entry.file_type().is_symlink() {
            skipped_symlinks = skipped_symlinks.saturating_add(1);
            if entry.file_type().is_dir() {
                it.skip_current_dir();
            }
            continue;
        }
        if entry.file_type().is_dir() {
            if crate::safety::source_context::is_private_discovery_dir_name(entry.file_name())
                || super::graph::is_dot_directory_name(entry.file_name())
            {
                let is_active_root_git = entry.depth() == 1
                    && entry.file_name() == std::ffi::OsStr::new(".git")
                    && entry.path().join("HEAD").is_file()
                    && scan_dir
                        .file_name()
                        .and_then(|n| n.to_str())
                        .is_none_or(|n| !matches!(n, "src" | "tests" | "examples"));
                if !is_active_root_git {
                    skipped_private_dirs = skipped_private_dirs.saturating_add(1);
                }
                it.skip_current_dir();
                continue;
            }
            if super::graph::is_excluded_repository_directory(entry.file_name())
                || entry.path().join("pyvenv.cfg").is_file()
            {
                it.skip_current_dir();
                continue;
            }
            continue;
        }
        if !entry.file_type().is_file() {
            walk_errors = walk_errors.saturating_add(1);
            continue;
        }
        let p = entry.path();
        if p.extension().is_none_or(|e| e != "rs") {
            continue;
        }
        if skip_test_suffix && p.to_string_lossy().ends_with("_test.rs") {
            continue;
        }
        match super::graph::read_broad_discovery_utf8(p) {
            Ok(text) => files.push((p.to_path_buf(), text)),
            Err(err) => {
                #[cfg(unix)]
                if err.raw_os_error() == Some(libc::ELOOP) {
                    skipped_symlinks = skipped_symlinks.saturating_add(1);
                    continue;
                }
                let _ = err;
                walk_errors = walk_errors.saturating_add(1);
            }
        }
    }

    (files, walk_errors, skipped_symlinks, skipped_private_dirs)
}

pub struct StructureAnalyzer {
    root: PathBuf,
}

impl StructureAnalyzer {
    pub fn new(root: impl AsRef<Path>) -> Self {
        Self {
            root: root.as_ref().to_path_buf(),
        }
    }

    /// Extract the module → class → method outline together with explicit walk
    /// omission counts and completeness flags (`complete` / `partial`).
    pub fn outline_report(&self) -> Result<StructureOutlineReport> {
        let (sources, walk_errors, skipped_symlinks, skipped_private_dirs) =
            collect_rust_sources_with_walk_stats(&self.root, false, true);
        let mut out = Vec::new();
        for (p, text) in sources {
            let rel = p
                .strip_prefix(&self.root)
                .unwrap_or(&p)
                .to_string_lossy()
                .replace('\\', "/");
            if let Some(fs) = file_structure(&rel, &text) {
                out.push(fs);
            }
        }
        out.sort_by(|a, b| a.path.cmp(&b.path));
        let truncated = false;
        let complete =
            walk_errors == 0 && skipped_symlinks == 0 && skipped_private_dirs == 0 && !truncated;
        Ok(StructureOutlineReport {
            files: out,
            walk_errors,
            skipped_symlinks,
            skipped_private_dirs,
            truncated,
            complete,
            partial: !complete,
        })
    }

    /// Extract the module → class → method outline for every source file that
    /// has any classes or free functions.
    pub fn outline(&self) -> Result<Vec<FileStructure>> {
        Ok(self.outline_report()?.files)
    }
}

fn module_of(path: &str) -> String {
    super::xray::module_of(path)
}

/// Parse one file: types → classes, `impl` bodies → methods on the target type,
/// module-level fns → free functions. Impl targets are tracked by brace depth.
fn file_structure(rel_path: &str, text: &str) -> Option<FileStructure> {
    let mut classes: BTreeMap<String, ClassEntry> = BTreeMap::new();
    let mut free = Vec::new();
    // stack of (impl_target, brace_depth_at_open)
    let mut impl_stack: Vec<(String, i32)> = Vec::new();
    let mut depth: i32 = 0;

    let masked = crate::tools::introspect::parser::mask_code_preserving_layout(
        text,
        crate::tools::introspect::parser::Language::Rust,
    );
    let mut line_starts = vec![0usize];
    for (idx, b) in masked.bytes().enumerate() {
        if b == b'\n' {
            line_starts.push(idx + 1);
        }
    }

    for (i, masked_line) in masked.lines().enumerate() {
        let ln = i + 1;
        let line_offset = line_starts.get(i).copied().unwrap_or(0);
        if let Some(c) = type_re().captures(masked_line) {
            let name = c[2].to_string();
            classes.entry(name.clone()).or_insert(ClassEntry {
                name,
                kind: c[1].to_string(),
                line: ln,
                methods: Vec::new(),
            });
        } else if impl_header_re().is_match(masked_line) {
            if let Some((_, target)) =
                crate::tools::introspect::parser::parse_rust_impl_targets(&masked, line_offset)
            {
                impl_stack.push((target, depth));
            }
        } else if let Some(c) = fn_re().captures(masked_line) {
            let method = Method {
                name: c[1].to_string(),
                line: ln,
                is_pub: masked_line.trim_start().starts_with("pub"),
            };
            match impl_stack.last() {
                Some((target, _)) => classes
                    .entry(target.clone())
                    .or_insert(ClassEntry {
                        name: target.clone(),
                        kind: "impl".to_string(),
                        line: ln,
                        methods: Vec::new(),
                    })
                    .methods
                    .push(method),
                None => free.push(method),
            }
        }

        // Track brace depth on the masked line; pop impl contexts when their block closes.
        for ch in masked_line.chars() {
            match ch {
                '{' => depth += 1,
                '}' => {
                    depth -= 1;
                    if let Some((_, open_depth)) = impl_stack.last() {
                        if depth <= *open_depth {
                            impl_stack.pop();
                        }
                    }
                }
                _ => {}
            }
        }
    }

    if classes.is_empty() && free.is_empty() {
        return None;
    }
    Some(FileStructure {
        module: module_of(rel_path),
        path: rel_path.to_string(),
        classes: classes
            .into_values()
            .filter(|c| !c.methods.is_empty() || c.kind != "impl")
            .collect(),
        free_functions: free,
    })
}
