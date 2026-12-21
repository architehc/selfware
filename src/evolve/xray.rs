//! Concept X-ray: the grounded ontological neighborhood of a selected type.
//!
//! Select a concept (a `struct` / `enum` / `trait` / `type`) and get where it is
//! defined, which traits it implements, who implements it, where it is
//! referenced, and which concepts co-occur with it. Every fact is derived from
//! real source lines — no inferred or hallucinated relationships.
//!
//! The index is built once by scanning the source tree; co-occurrence uses a
//! per-file identifier set (O(source size)) rather than a regex-per-concept
//! sweep, so a concept lookup is fast enough to drive an interactive panel.

use anyhow::Result;
use regex::Regex;
use serde::Serialize;
use std::collections::{BTreeMap, HashMap, HashSet};
use std::path::Path;
use std::sync::OnceLock;

fn def_re() -> &'static Regex {
    static RE: OnceLock<Regex> = OnceLock::new();
    RE.get_or_init(|| {
        Regex::new(
            r"^\s*(?:pub(?:\s*\([^)]*\))?\s+)?(?:(?:unsafe|auto)\s+)*(struct|enum|trait|type)\s+([A-Z][A-Za-z0-9_]*)",
        )
        .expect("valid def regex")
    })
}

fn impl_header_re() -> &'static Regex {
    static RE: OnceLock<Regex> = OnceLock::new();
    RE.get_or_init(|| {
        Regex::new(r"^\s*(?:(?:default|unsafe)\s+)*impl(?:\s+|<)").expect("valid impl header regex")
    })
}

fn ident_re() -> &'static Regex {
    static RE: OnceLock<Regex> = OnceLock::new();
    RE.get_or_init(|| Regex::new(r"\b[A-Z][A-Za-z0-9_]*\b").expect("valid ident regex"))
}

/// One place a concept is declared.
#[derive(Debug, Clone, Serialize)]
pub struct DefinitionSite {
    pub kind: String,
    pub path: String,
    pub line: usize,
}

/// A module that mentions the concept, with a mention count.
#[derive(Debug, Clone, Serialize)]
pub struct ConceptRef {
    pub module: String,
    pub mentions: usize,
}

/// Another concept that co-occurs (appears in the same files).
#[derive(Debug, Clone, Serialize)]
pub struct RelatedConcept {
    pub name: String,
    pub kind: String,
    pub cooccurring_files: usize,
}

/// The full grounded x-ray of one concept.
#[derive(Debug, Clone, Serialize)]
pub struct ConceptXray {
    pub concept: String,
    pub definitions: Vec<DefinitionSite>,
    /// Traits implemented *for* this concept (`impl Trait for Concept`).
    pub implemented_traits: Vec<String>,
    /// Types that implement this concept as a trait (`impl Concept for Type`).
    pub implementors: Vec<String>,
    pub references: Vec<ConceptRef>,
    pub total_mentions: usize,
    pub related: Vec<RelatedConcept>,
    pub footprint_modules: usize,
    pub walk_errors: usize,
    pub skipped_symlinks: usize,
    pub skipped_private_dirs: usize,
    pub truncated: bool,
    pub complete: bool,
    pub partial: bool,
}

/// Ranked ontology hubs together with explicit index walk-omission counts.
#[derive(Debug, Clone, Serialize)]
pub struct ConceptHubsReport {
    pub concept_count: usize,
    pub hubs: Vec<RelatedConcept>,
    pub walk_errors: usize,
    pub skipped_symlinks: usize,
    pub skipped_private_dirs: usize,
    pub truncated: bool,
    pub complete: bool,
    pub partial: bool,
}

struct FileEntry {
    module: String,
    /// Distinct capitalized identifiers present in the file mapped to their word-bounded mention count.
    ident_counts: HashMap<String, usize>,
}

/// A prebuilt index over the source tree; answers concept x-ray queries.
pub struct ConceptIndex {
    defs: HashMap<String, Vec<DefinitionSite>>,
    /// (trait_opt, target) for every `impl` line.
    impls: Vec<(Option<String>, String)>,
    files: Vec<FileEntry>,
    concept_names: HashSet<String>,
    walk_errors: usize,
    skipped_symlinks: usize,
    skipped_private_dirs: usize,
    truncated: bool,
}

pub(crate) fn module_of(path: &str) -> String {
    let norm = path.replace('\\', "/");
    // Path may be absolute (`/…/src/tools/mod.rs`) or repo-relative (`src/…`).
    // Take the segment after the last `/src/`, else strip a leading `src/`.
    let rel = norm
        .rsplit_once("/src/")
        .map(|(_, tail)| tail)
        .or_else(|| norm.strip_prefix("src/"))
        .unwrap_or(&norm);
    let rel = rel.strip_suffix(".rs").unwrap_or(rel);
    let parts: Vec<&str> = rel
        .split('/')
        .filter(|s| !s.is_empty() && *s != "mod")
        .collect();
    if parts.is_empty() {
        "crate".to_string()
    } else {
        parts.join("::")
    }
}

impl ConceptIndex {
    /// An index over no sources — every query returns `None`.
    pub fn empty() -> Self {
        Self {
            defs: HashMap::new(),
            impls: Vec::new(),
            files: Vec::new(),
            concept_names: HashSet::new(),
            walk_errors: 0,
            skipped_symlinks: 0,
            skipped_private_dirs: 0,
            truncated: false,
        }
    }

    /// Fallback empty index recording a walk error so callers never report a
    /// failed scan as `complete: true`.
    pub fn failed_walk() -> Self {
        Self {
            walk_errors: 1,
            ..Self::empty()
        }
    }

    /// Scan `root` (e.g. `"src"`) and build the concept index with explicit
    /// walk-error, symlink, and private-directory omission counts.
    pub fn build(root: impl AsRef<Path>) -> Result<Self> {
        let mut defs: HashMap<String, Vec<DefinitionSite>> = HashMap::new();
        let mut impls: Vec<(Option<String>, String)> = Vec::new();
        let mut files: Vec<FileEntry> = Vec::new();

        let (sources, walk_errors, skipped_symlinks, skipped_private_dirs) =
            super::structure::collect_rust_sources_with_walk_stats(root.as_ref(), false, false);

        for (p, text) in sources {
            let path = p.to_string_lossy().replace('\\', "/");
            let module = module_of(&path);
            let masked = crate::tools::introspect::parser::mask_code_preserving_layout(
                &text,
                crate::tools::introspect::parser::Language::Rust,
            );
            let mut line_starts = vec![0usize];
            for (idx, b) in masked.bytes().enumerate() {
                if b == b'\n' {
                    line_starts.push(idx + 1);
                }
            }
            for (i, masked_line) in masked.lines().enumerate() {
                let line_offset = line_starts.get(i).copied().unwrap_or(0);
                if let Some(c) = def_re().captures(masked_line) {
                    defs.entry(c[2].to_string())
                        .or_default()
                        .push(DefinitionSite {
                            kind: c[1].to_string(),
                            path: path.clone(),
                            line: i + 1,
                        });
                }
                if impl_header_re().is_match(masked_line) {
                    if let Some((tr, target)) =
                        crate::tools::introspect::parser::parse_rust_impl_targets(
                            &masked,
                            line_offset,
                        )
                    {
                        if target.starts_with(|c: char| c.is_ascii_uppercase()) {
                            let tr = tr.filter(|t| t.starts_with(|c: char| c.is_ascii_uppercase()));
                            impls.push((tr, target));
                        }
                    }
                }
            }
            let mut ident_counts: HashMap<String, usize> = HashMap::new();
            for m in ident_re().find_iter(&text) {
                *ident_counts.entry(m.as_str().to_string()).or_default() += 1;
            }
            files.push(FileEntry {
                module,
                ident_counts,
            });
        }
        let concept_names: HashSet<String> = defs.keys().cloned().collect();
        Ok(Self {
            defs,
            impls,
            files,
            concept_names,
            walk_errors,
            skipped_symlinks,
            skipped_private_dirs,
            truncated: false,
        })
    }

    pub fn walk_errors(&self) -> usize {
        self.walk_errors
    }

    pub fn skipped_symlinks(&self) -> usize {
        self.skipped_symlinks
    }

    pub fn skipped_private_dirs(&self) -> usize {
        self.skipped_private_dirs
    }

    pub fn truncated(&self) -> bool {
        self.truncated
    }

    pub fn is_complete(&self) -> bool {
        self.walk_errors == 0
            && self.skipped_symlinks == 0
            && self.skipped_private_dirs == 0
            && !self.truncated
    }

    pub fn is_partial(&self) -> bool {
        !self.is_complete()
    }

    /// Number of distinct concepts in the vocabulary.
    pub fn concept_count(&self) -> usize {
        self.concept_names.len()
    }

    /// Ranked ontology hubs bundled with explicit completeness and walk-omission counts.
    pub fn hubs_report(&self, limit: usize) -> ConceptHubsReport {
        let complete = self.is_complete();
        ConceptHubsReport {
            concept_count: self.concept_count(),
            hubs: self.hubs(limit),
            walk_errors: self.walk_errors,
            skipped_symlinks: self.skipped_symlinks,
            skipped_private_dirs: self.skipped_private_dirs,
            truncated: self.truncated,
            complete,
            partial: !complete,
        }
    }

    /// Concepts ranked by how many files they appear in (ontology hubs).
    pub fn hubs(&self, limit: usize) -> Vec<RelatedConcept> {
        let mut counts: HashMap<&str, usize> = HashMap::new();
        for f in &self.files {
            for c in f.ident_counts.keys() {
                if self.concept_names.contains(c) {
                    *counts.entry(c.as_str()).or_default() += 1;
                }
            }
        }
        let mut ranked: Vec<_> = counts.into_iter().collect();
        ranked.sort_by(|a, b| b.1.cmp(&a.1).then(a.0.cmp(b.0)));
        ranked
            .into_iter()
            .take(limit)
            .map(|(name, n)| RelatedConcept {
                name: name.to_string(),
                kind: self.kind_of(name),
                cooccurring_files: n,
            })
            .collect()
    }

    fn kind_of(&self, name: &str) -> String {
        self.defs
            .get(name)
            .and_then(|v| v.first())
            .map(|d| d.kind.clone())
            .unwrap_or_default()
    }

    /// Produce the x-ray for `concept`, or `None` if it is not a defined type.
    pub fn xray(&self, concept: &str) -> Option<ConceptXray> {
        let definitions = self.defs.get(concept)?.clone();

        let mut refs: BTreeMap<String, usize> = BTreeMap::new();
        let mut total = 0usize;
        let mut cooccur: HashMap<&str, usize> = HashMap::new();
        for f in &self.files {
            let Some(&n) = f.ident_counts.get(concept) else {
                continue;
            };
            if n == 0 {
                continue;
            }
            *refs.entry(f.module.clone()).or_default() += n;
            total += n;
            for c in f.ident_counts.keys() {
                if c != concept && self.concept_names.contains(c) {
                    *cooccur.entry(c.as_str()).or_default() += 1;
                }
            }
        }

        let implemented_traits: Vec<String> = self
            .impls
            .iter()
            .filter(|(t, target)| target == concept && t.is_some())
            .filter_map(|(t, _)| t.clone())
            .collect();
        let implementors: Vec<String> = self
            .impls
            .iter()
            .filter(|(t, _)| t.as_deref() == Some(concept))
            .map(|(_, target)| target.clone())
            .collect::<HashSet<_>>()
            .into_iter()
            .collect();

        let mut references: Vec<ConceptRef> = refs
            .into_iter()
            .map(|(module, mentions)| ConceptRef { module, mentions })
            .collect();
        references.sort_by(|a, b| b.mentions.cmp(&a.mentions).then(a.module.cmp(&b.module)));
        let footprint_modules = references
            .iter()
            .map(|r| r.module.split("::").next().unwrap_or("").to_string())
            .collect::<HashSet<_>>()
            .len();

        let mut related: Vec<RelatedConcept> = cooccur
            .into_iter()
            .map(|(name, n)| RelatedConcept {
                name: name.to_string(),
                kind: self.kind_of(name),
                cooccurring_files: n,
            })
            .collect();
        related.sort_by(|a, b| {
            b.cooccurring_files
                .cmp(&a.cooccurring_files)
                .then(a.name.cmp(&b.name))
        });

        let complete = self.is_complete();
        Some(ConceptXray {
            concept: concept.to_string(),
            definitions,
            implemented_traits,
            implementors,
            references,
            total_mentions: total,
            related,
            footprint_modules,
            walk_errors: self.walk_errors,
            skipped_symlinks: self.skipped_symlinks,
            skipped_private_dirs: self.skipped_private_dirs,
            truncated: self.truncated,
            complete,
            partial: !complete,
        })
    }
}
