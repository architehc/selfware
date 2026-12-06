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

pub struct StructureAnalyzer {
    root: PathBuf,
}

impl StructureAnalyzer {
    pub fn new(root: impl AsRef<Path>) -> Self {
        Self {
            root: root.as_ref().to_path_buf(),
        }
    }

    /// Extract the module → class → method outline for every source file that
    /// has any classes or free functions.
    pub fn outline(&self) -> Result<Vec<FileStructure>> {
        let mut out = Vec::new();
        for entry in WalkDir::new(&self.root)
            .follow_links(false)
            .into_iter()
            .filter_entry(super::graph::retain_repository_entry)
            .filter_map(|e| e.ok())
        {
            let p = entry.path();
            if entry.file_type().is_file()
                && !entry.path_is_symlink()
                && p.extension().is_some_and(|e| e == "rs")
                && !p.to_string_lossy().ends_with("_test.rs")
            {
                if let Ok(text) = super::graph::read_broad_discovery_utf8(p) {
                    let rel = p
                        .strip_prefix(&self.root)
                        .unwrap_or(p)
                        .to_string_lossy()
                        .replace('\\', "/");
                    if let Some(fs) = file_structure(&rel, &text) {
                        out.push(fs);
                    }
                }
            }
        }
        out.sort_by(|a, b| a.path.cmp(&b.path));
        Ok(out)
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
