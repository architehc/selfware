use std::collections::{BTreeMap, BTreeSet, HashSet};
use std::path::{Path, PathBuf};
use std::sync::Arc;

use anyhow::{Context, Result};
use sha2::{Digest, Sha256};

use crate::config::SafetyConfig;
use crate::evolve::{Graph, GraphIndex, Node, NodeLayer};

use super::types::{
    valid_focus_symbol, validate_relative_artifact_path, ActivationPlan, AllowedRoute, GraphStatus,
    PrimitiveAssignment, ReadAttestationSummary, RepositoryBinding,
};

const MAX_ARTIFACT_BYTES: u64 = 2 * 1024 * 1024;
#[cfg(unix)]
const MAX_GRAPH_BYTES: u64 = 16 * 1024 * 1024;

#[derive(Debug, Clone)]
pub(crate) struct PreparedArtifact {
    pub key: String,
    pub path: String,
    pub content: String,
    pub base_sha256: String,
    pub focus_symbol: Option<String>,
}

pub(crate) struct PreparedActivation {
    pub root: PathBuf,
    pub plan: ActivationPlan,
    pub artifacts: BTreeMap<String, PreparedArtifact>,
}

#[derive(Debug, Clone)]
struct CandidateDraft {
    path: String,
    graph_node_id: Option<String>,
    classification: String,
    focus_symbol: Option<String>,
    reasons: Vec<String>,
}

struct AdvisoryGraph {
    status: GraphStatus,
    digest: Option<String>,
    index: Option<Arc<GraphIndex>>,
}

pub(crate) async fn build_activation_plan(
    task: &str,
    requested_root: &Path,
    safety: &SafetyConfig,
    max_rounds: u8,
    max_artifacts: usize,
) -> Result<PreparedActivation> {
    anyhow::ensure!(!task.trim().is_empty(), "artifact harness task is empty");
    anyhow::ensure!(
        (1..=super::types::MAX_ROUNDS).contains(&max_rounds),
        "artifact harness rounds must be between 1 and {}",
        super::types::MAX_ROUNDS
    );
    anyhow::ensure!(
        (1..=super::types::MAX_ARTIFACTS).contains(&max_artifacts),
        "artifact harness max_artifacts must be between 1 and {}",
        super::types::MAX_ARTIFACTS
    );

    let root = resolve_root(requested_root, safety)?;
    let graph = load_advisory_graph(&root, safety).await;
    let (census, query_rewritten) = localized_census(task, &root, safety, max_artifacts).await?;
    let ordered = candidate_order(
        task,
        &root,
        &census.candidates,
        &census.eligible_relative_paths,
        graph.index.as_deref(),
        max_artifacts,
    );

    let mut warnings = Vec::new();
    let mut omitted_warnings = 0usize;
    let mut post_census_skips = 0usize;
    if query_rewritten {
        push_warning(
            &mut warnings,
            &mut omitted_warnings,
            "activation localization query exceeded bounded query limits and was rewritten; ranking covers only the bounded query subset".to_string(),
        );
    }
    if census.truncated {
        push_warning(
            &mut warnings,
            &mut omitted_warnings,
            format!(
                "activation census stopped at a configured resource ceiling after admitting {} file(s) and reading {} bytes; graph suggestions remain confined to the admitted census",
                census.files.len(), census.scanned_bytes
            ),
        );
    }
    if census.walk_errors > 0 || census.read_errors > 0 {
        push_warning(
            &mut warnings,
            &mut omitted_warnings,
            format!(
                "activation census was incomplete after {} walk error(s) and {} checked-read error(s); omitted source is not covered by this run",
                census.walk_errors, census.read_errors
            ),
        );
    }
    if census.ranking_truncated {
        push_warning(
            &mut warnings,
            &mut omitted_warnings,
            "activation ranking reached its measured token ceiling; selected artifacts cover only completely ranked census entries".to_string(),
        );
    }
    let mut prepared = Vec::new();
    for candidate in ordered {
        if prepared.len() >= max_artifacts {
            break;
        }
        if let Err(error) = validate_relative_artifact_path(&candidate.path) {
            post_census_skips = post_census_skips.saturating_add(1);
            push_warning(
                &mut warnings,
                &mut omitted_warnings,
                format!("skipped {}: {error}", candidate.path),
            );
            continue;
        }
        let read = super::safe_read::read_relative_regular(
            &root,
            Path::new(&candidate.path),
            safety,
            MAX_ARTIFACT_BYTES,
        )
        .await;
        let (content, bytes) = match read {
            Ok(value) => value,
            Err(error) => {
                post_census_skips = post_census_skips.saturating_add(1);
                push_warning(
                    &mut warnings,
                    &mut omitted_warnings,
                    format!("skipped {}: {}", candidate.path, safe_error(&error, &root)),
                );
                continue;
            }
        };
        if std::str::from_utf8(&bytes).is_err() {
            post_census_skips = post_census_skips.saturating_add(1);
            push_warning(
                &mut warnings,
                &mut omitted_warnings,
                format!("skipped {}: source is not valid UTF-8", candidate.path),
            );
            continue;
        }
        let base_sha256 = sha256(&bytes);
        prepared.push((candidate, content, base_sha256));
    }

    let run_id = uuid::Uuid::new_v4().to_string();
    let mut assignments = Vec::with_capacity(prepared.len());
    let mut artifacts = BTreeMap::new();
    for (position, (candidate, content, base_sha256)) in prepared.into_iter().enumerate() {
        let key = format!("artifact-{:03}", position + 1);
        let assignment = PrimitiveAssignment {
            key: key.clone(),
            graph_node_id: candidate.graph_node_id,
            path: candidate.path.clone(),
            classification: candidate.classification,
            base_sha256: base_sha256.clone(),
            focus_symbol: candidate.focus_symbol.clone(),
            reasons: candidate.reasons,
            read_attestation: ReadAttestationSummary {
                attestation_id: uuid::Uuid::new_v4().to_string(),
                exact_snapshot_read: true,
                write: false,
                execute: false,
                network: false,
            },
        };
        artifacts.insert(
            key.clone(),
            PreparedArtifact {
                key,
                path: candidate.path,
                content,
                base_sha256,
                focus_symbol: candidate.focus_symbol,
            },
        );
        assignments.push(assignment);
    }

    let allowed_routes = trusted_routes_for_assignments(&assignments, max_rounds);
    let working_set_sha256 = working_set_digest(&assignments);
    let repository_id = sha256(root.to_string_lossy().as_bytes());
    let task_sha256 = sha256(task.as_bytes());
    let activation_census_complete =
        census.census_complete() && omitted_warnings == 0 && post_census_skips == 0;
    let selection_mode = match &graph.status {
        GraphStatus::Loaded { .. } => "trusted_census_plus_frozen_graph",
        GraphStatus::Missing => "trusted_census_graph_missing",
        GraphStatus::Rejected { .. } => "trusted_census_graph_rejected",
    };
    let mut plan = ActivationPlan {
        run_id,
        task_sha256,
        selection_mode: selection_mode.into(),
        max_rounds,
        graph: graph.status,
        binding: RepositoryBinding {
            repository_id,
            head_tree: git_head_tree(&root),
            graph_sha256: graph.digest,
            activation_census_sha256: census.manifest_sha256,
            activation_census_complete,
            activation_ranking_complete: !census.ranking_truncated && !query_rewritten,
            working_set_sha256,
            plan_sha256: "0".repeat(64),
        },
        assignments,
        allowed_routes,
        warnings,
    };
    plan.binding.plan_sha256 = plan_digest(&plan)?;
    plan.validate()?;

    Ok(PreparedActivation {
        root,
        plan,
        artifacts,
    })
}

fn resolve_root(requested: &Path, safety: &SafetyConfig) -> Result<PathBuf> {
    let anchored = if requested.is_absolute() {
        requested.to_path_buf()
    } else {
        crate::tools::workspace_root::current_path().join(requested)
    };
    reject_private_root(&anchored, "requested")?;
    let raw = anchored.to_string_lossy();
    crate::tools::file::validate_tool_path(&raw, safety)
        .with_context(|| format!("artifact harness root is outside path policy: {raw}"))?;
    let metadata = std::fs::symlink_metadata(&anchored).with_context(|| {
        format!(
            "cannot inspect artifact harness root: {}",
            anchored.display()
        )
    })?;
    anyhow::ensure!(
        metadata.is_dir(),
        "artifact harness root is not a directory"
    );
    anyhow::ensure!(
        !metadata.file_type().is_symlink(),
        "artifact harness root may not be a symlink"
    );
    let canonical = std::fs::canonicalize(&anchored).with_context(|| {
        format!(
            "cannot resolve artifact harness root: {}",
            anchored.display()
        )
    })?;
    reject_private_root(&canonical, "canonical")?;
    crate::tools::file::validate_tool_path(&canonical.to_string_lossy(), safety)
        .context("canonical artifact harness root is outside path policy")?;
    Ok(canonical)
}

fn reject_private_root(root: &Path, form: &str) -> Result<()> {
    for component in root.components() {
        let std::path::Component::Normal(name) = component else {
            continue;
        };
        let lowered = name.to_string_lossy().to_ascii_lowercase();
        anyhow::ensure!(
            !crate::safety::source_context::is_private_discovery_dir_name(name),
            "artifact harness {form} root contains forbidden private-state component '{lowered}'"
        );
    }
    Ok(())
}

const LOCALIZE_STOP_WORDS: &[&str] = &[
    "the", "and", "for", "are", "but", "not", "you", "all", "can", "had", "her", "was", "one",
    "our", "out", "day", "get", "has", "him", "his", "how", "its", "may", "new", "now", "old",
    "see", "two", "who", "boy", "did", "she", "use", "her", "way", "many",
];

fn normalize_localize_term(raw: &str) -> Option<String> {
    let norm = raw.trim_matches('_').to_lowercase();
    (norm.len() > 2 && !LOCALIZE_STOP_WORDS.contains(&norm.as_str())).then_some(norm)
}

fn bounded_localization_query(task: &str) -> (String, bool) {
    use crate::tools::localize_issue::{
        MAX_LOCALIZE_QUERY_BYTES, MAX_LOCALIZE_QUERY_TOKENS, MAX_LOCALIZE_QUERY_UNIQUE_TERMS,
    };

    if task.len() <= MAX_LOCALIZE_QUERY_BYTES {
        let mut total = 0usize;
        let mut unique = HashSet::new();
        let mut within_limits = true;
        for norm in task
            .split(|c: char| !c.is_alphanumeric() && c != '_')
            .filter_map(normalize_localize_term)
        {
            total += 1;
            unique.insert(norm);
            if total > MAX_LOCALIZE_QUERY_TOKENS || unique.len() > MAX_LOCALIZE_QUERY_UNIQUE_TERMS {
                within_limits = false;
                break;
            }
        }
        if within_limits {
            return (task.to_string(), false);
        }
    }

    // Collect bounded unique-term order and frequencies across normalized non-stopword tokens.
    let mut unique_order: Vec<String> = Vec::new();
    let mut freq: std::collections::HashMap<String, usize> = std::collections::HashMap::new();
    let mut total_tokens = 0usize;
    let mut unique_overflow = false;
    for norm in task
        .split(|c: char| !c.is_alphanumeric() && c != '_')
        .filter_map(normalize_localize_term)
    {
        if norm.len() > MAX_LOCALIZE_QUERY_BYTES {
            unique_overflow = true;
            continue;
        }
        total_tokens = total_tokens.saturating_add(1);
        if let Some(count) = freq.get_mut(&norm) {
            *count = count.saturating_add(1);
        } else if unique_order.len() < MAX_LOCALIZE_QUERY_UNIQUE_TERMS {
            unique_order.push(norm.clone());
            freq.insert(norm, 1);
        } else {
            unique_overflow = true;
        }
    }

    let mut out = String::new();
    let mut emitted_tokens = 0usize;
    let push_term = |out: &mut String, emitted_tokens: &mut usize, term: &str| -> bool {
        if *emitted_tokens >= MAX_LOCALIZE_QUERY_TOKENS {
            return false;
        }
        let add_len = if out.is_empty() {
            term.len()
        } else {
            term.len() + 1
        };
        if out.len() + add_len > MAX_LOCALIZE_QUERY_BYTES {
            return false;
        }
        if !out.is_empty() {
            out.push(' ');
        }
        out.push_str(term);
        *emitted_tokens += 1;
        true
    };

    if !unique_overflow {
        // `unique <= MAX_LOCALIZE_QUERY_UNIQUE_TERMS`: preserve term frequencies!
        // First guarantee every unique term appears once (while within byte/token limits),
        // then distribute remaining token/byte capacity proportionally to extra occurrences.
        let base = unique_order.len();
        for term in &unique_order {
            if !push_term(&mut out, &mut emitted_tokens, term) {
                break;
            }
        }
        let rem_slots = MAX_LOCALIZE_QUERY_TOKENS.saturating_sub(emitted_tokens);
        let extra_total = total_tokens.saturating_sub(base);
        if rem_slots > 0 && extra_total > 0 {
            for term in &unique_order {
                let extra = freq.get(term).copied().unwrap_or(1).saturating_sub(1);
                if extra == 0 {
                    continue;
                }
                let target_extra = if extra_total <= rem_slots {
                    extra
                } else {
                    ((extra as u128 * rem_slots as u128) / extra_total as u128) as usize
                };
                for _ in 0..target_extra {
                    if !push_term(&mut out, &mut emitted_tokens, term) {
                        return (out, true);
                    }
                }
            }
        }
        return (out, true);
    }

    for term in &unique_order {
        if !push_term(&mut out, &mut emitted_tokens, term) {
            break;
        }
    }
    (out, true)
}

async fn localized_census(
    task: &str,
    root: &Path,
    safety: &SafetyConfig,
    max_artifacts: usize,
) -> Result<(crate::tools::localize_issue::LocalizationCensus, bool)> {
    let (query, query_rewritten) = bounded_localization_query(task);
    let root_string = root.to_string_lossy().into_owned();
    let safety = safety.clone();
    let max_candidates = max_artifacts
        .saturating_mul(8)
        .max(crate::tools::localize_issue::DEFAULT_LOCALIZE_CANDIDATES);
    let census = crate::tools::workspace_root::spawn_blocking(move || {
        crate::tools::localize_issue::localize_issue_with_census_and_limit_sync(
            &query,
            &root_string,
            Some(&safety),
            max_candidates,
        )
    })
    .await
    .context("artifact localization task panicked")??;
    Ok((census, query_rewritten))
}

async fn recomputed_localization_census(
    root: &Path,
    safety: &SafetyConfig,
) -> Result<crate::tools::localize_issue::LocalizationCensus> {
    let root_string = root.to_string_lossy().into_owned();
    let safety = safety.clone();
    crate::tools::workspace_root::spawn_blocking(move || {
        crate::tools::localize_issue::recompute_localization_census_sync(
            &root_string,
            Some(&safety),
        )
    })
    .await
    .context("artifact localization census task panicked")?
}

async fn load_advisory_graph(root: &Path, _safety: &SafetyConfig) -> AdvisoryGraph {
    let path = crate::evolve::graph_cache::graph_path(root);
    match std::fs::symlink_metadata(&path) {
        Err(error) if error.kind() == std::io::ErrorKind::NotFound => {
            return AdvisoryGraph {
                status: GraphStatus::Missing,
                digest: None,
                index: None,
            };
        }
        Err(error) => {
            return AdvisoryGraph {
                status: GraphStatus::Rejected {
                    reason: format!("graph metadata unavailable: {error}"),
                    sha256: None,
                },
                digest: None,
                index: None,
            };
        }
        Ok(_) => {}
    }
    let bytes = match read_advisory_graph_bytes(root).await {
        Ok(bytes) => bytes,
        Err(error) => {
            return AdvisoryGraph {
                status: GraphStatus::Rejected {
                    reason: format!("graph read rejected: {}", short_error(&error)),
                    sha256: None,
                },
                digest: None,
                index: None,
            };
        }
    };
    let digest = sha256(&bytes);
    let graph: Graph = match serde_yaml::from_slice(&bytes) {
        Ok(graph) => graph,
        Err(error) => {
            return AdvisoryGraph {
                status: GraphStatus::Rejected {
                    reason: format!("graph parse failed: {error}"),
                    sha256: Some(digest.clone()),
                },
                digest: Some(digest),
                index: None,
            };
        }
    };
    if let Err(reason) = validate_graph_input(&graph) {
        return AdvisoryGraph {
            status: GraphStatus::Rejected {
                reason,
                sha256: Some(digest.clone()),
            },
            digest: Some(digest),
            index: None,
        };
    }
    let index = Arc::new(GraphIndex::from_graph(Arc::new(graph), &digest));
    AdvisoryGraph {
        status: GraphStatus::Loaded {
            revision: index.revision.clone(),
            sha256: digest.clone(),
        },
        digest: Some(digest),
        index: Some(index),
    }
}

fn validate_graph_input(graph: &Graph) -> Result<(), String> {
    let mut ids = HashSet::new();
    for node in &graph.nodes {
        if !safe_graph_label(&node.id) {
            return Err("graph contains an unsafe node label".into());
        }
        if !ids.insert(node.id.as_str()) {
            return Err(format!("duplicate graph node id: {}", node.id));
        }
        if node.path.as_deref().is_some_and(|path| {
            crate::safety::source_context::path_contains_private_discovery_state(Path::new(path))
        }) {
            return Err("graph contains private coding-agent state".into());
        }
    }
    for edge in &graph.edges {
        if !safe_graph_label(&edge.from) || !safe_graph_label(&edge.to) {
            return Err("graph contains an unsafe edge label".into());
        }
    }
    Ok(())
}

fn safe_graph_label(label: &str) -> bool {
    !label.is_empty()
        && label.len() <= 1024
        && !label.chars().any(|character| {
            character.is_control() || crate::evolve::context_trust::is_hidden_unicode(character)
        })
        && !label.split(['/', '\\', ':']).any(|part| {
            crate::safety::source_context::is_private_tool_state_dir_name(std::ffi::OsStr::new(
                part,
            ))
        })
}

fn candidate_order(
    task: &str,
    root: &Path,
    localized: &[crate::tools::localize_issue::Candidate],
    eligible_relative_paths: &BTreeSet<String>,
    graph: Option<&GraphIndex>,
    max_artifacts: usize,
) -> Vec<CandidateDraft> {
    let terms = crate::evolve::graph_index::split_terms(task);
    let mut seeds = Vec::new();
    for candidate in localized {
        let Some(path) = normalize_candidate_path(root, &candidate.file) else {
            continue;
        };
        if validate_relative_artifact_path(&path).is_err() {
            continue;
        }
        if !eligible_relative_paths.contains(&path) {
            continue;
        }
        let node = graph.and_then(|index| file_node_for_path(index, &path));
        let classification = classification_from_path(&path);
        let focus_symbol = valid_focus_symbol(&candidate.function)
            .then(|| candidate.function.clone())
            .or_else(|| {
                node.and_then(|file_node| {
                    graph.and_then(|index| {
                        best_graph_focus_symbol(index, &file_node.id, None, &terms)
                    })
                })
            });
        seeds.push(CandidateDraft {
            path,
            graph_node_id: node.map(|node| node.id.clone()),
            classification,
            focus_symbol,
            reasons: vec![candidate.reason.clone()],
        });
    }

    let mut ordered = Vec::new();
    let mut seen = BTreeSet::new();
    let seed_quota = max_artifacts.div_ceil(2).min(seeds.len());
    for seed in seeds.iter().take(seed_quota) {
        push_candidate(&mut ordered, &mut seen, seed.clone());
    }
    if let Some(index) = graph {
        let primary: Vec<String> = ordered
            .iter()
            .filter_map(|draft| draft.graph_node_id.clone())
            .collect();
        for node_id in primary {
            let mut neighbors = Vec::new();
            neighbors.extend(index.tests_for(&node_id));
            neighbors.extend(index.dependencies(&node_id).iter().cloned());
            neighbors.extend(index.dependents(&node_id).iter().cloned());
            neighbors.sort();
            neighbors.dedup();
            for neighbor in neighbors {
                let Some(node) = owning_file_node(index, &neighbor) else {
                    continue;
                };
                let Some(path) = node.path.as_deref().and_then(normalize_graph_path) else {
                    continue;
                };
                if !eligible_relative_paths.contains(&path) {
                    continue;
                }
                let classification = classification_from_path(&path);
                let focus_symbol =
                    best_graph_focus_symbol(index, &node.id, Some(&neighbor), &terms);
                push_candidate(
                    &mut ordered,
                    &mut seen,
                    CandidateDraft {
                        path,
                        graph_node_id: Some(node.id.clone()),
                        classification,
                        focus_symbol,
                        reasons: vec![format!("graph neighbor of {node_id}")],
                    },
                );
            }
        }
    }
    for seed in seeds.into_iter().skip(seed_quota) {
        push_candidate(&mut ordered, &mut seen, seed);
    }

    if let Some(index) = graph {
        let mut lexical: Vec<(usize, &Node)> = index
            .graph
            .nodes
            .iter()
            .filter(|node| node.layer != NodeLayer::Symbol && node.path.is_some())
            .filter_map(|node| {
                let hits = crate::evolve::graph_index::lexical_hits(node, &terms);
                (hits > 0).then_some((hits, node))
            })
            .collect();
        lexical.sort_by(|left, right| {
            right
                .0
                .cmp(&left.0)
                .then_with(|| left.1.id.cmp(&right.1.id))
        });
        for (hits, node) in lexical {
            let Some(path) = node.path.as_deref().and_then(normalize_graph_path) else {
                continue;
            };
            if !eligible_relative_paths.contains(&path) {
                continue;
            }
            let classification = classification_from_path(&path);
            let focus_symbol = best_graph_focus_symbol(index, &node.id, None, &terms);
            push_candidate(
                &mut ordered,
                &mut seen,
                CandidateDraft {
                    path,
                    graph_node_id: Some(node.id.clone()),
                    classification,
                    focus_symbol,
                    reasons: vec![format!("{hits} graph lexical match(es)")],
                },
            );
        }
    }
    ordered.truncate(max_artifacts.saturating_mul(8));
    ordered
}

fn best_graph_focus_symbol(
    index: &GraphIndex,
    file_node_id: &str,
    neighbor_id: Option<&str>,
    terms: &[String],
) -> Option<String> {
    let neighbor_symbol = neighbor_id.and_then(|target_id| {
        let target = index.node(target_id)?;
        if target.layer != NodeLayer::Symbol || target.parent_id.as_deref() != Some(file_node_id) {
            return None;
        }
        let sym = target.id.rsplit("::").next().unwrap_or(&target.id);
        valid_focus_symbol(sym).then(|| (target, sym.to_string()))
    });

    if let Some((target, sym)) = &neighbor_symbol {
        if !terms.is_empty() && crate::evolve::graph_index::lexical_hits(target, terms) > 0 {
            return Some(sym.clone());
        }
    }

    if !terms.is_empty() {
        let mut best: Option<(usize, usize, &str, String)> = None;
        for node in &index.graph.nodes {
            if node.layer != NodeLayer::Symbol || node.parent_id.as_deref() != Some(file_node_id) {
                continue;
            }
            let sym = node.id.rsplit("::").next().unwrap_or(&node.id);
            if !valid_focus_symbol(sym) {
                continue;
            }
            let sym_lower = sym.to_ascii_lowercase();
            let mut score = crate::evolve::graph_index::lexical_hits(node, terms);
            if terms.contains(&sym_lower) {
                score = score.saturating_add(2);
            }
            if score == 0 {
                continue;
            }
            let start_line = node
                .line_range
                .map(|(start, _)| start)
                .unwrap_or(usize::MAX);
            let replace = match &best {
                None => true,
                Some((best_score, best_line, best_id, _)) => {
                    score > *best_score
                        || (score == *best_score
                            && (start_line < *best_line
                                || (start_line == *best_line && node.id.as_str() < *best_id)))
                }
            };
            if replace {
                best = Some((score, start_line, node.id.as_str(), sym.to_string()));
            }
        }
        if let Some((_, _, _, sym)) = best {
            return Some(sym);
        }
    }

    neighbor_symbol.map(|(_, sym)| sym)
}

fn push_candidate(
    ordered: &mut Vec<CandidateDraft>,
    seen: &mut BTreeSet<String>,
    candidate: CandidateDraft,
) {
    if seen.insert(candidate.path.clone()) {
        ordered.push(candidate);
    }
}

fn normalize_candidate_path(root: &Path, candidate: &str) -> Option<String> {
    let path = Path::new(candidate);
    let relative = if path.is_absolute() {
        path.strip_prefix(root).ok()?
    } else {
        path
    };
    normalize_graph_path(&relative.to_string_lossy())
}

fn normalize_graph_path(path: &str) -> Option<String> {
    let normalized = path.replace('\\', "/");
    validate_relative_artifact_path(&normalized).ok()?;
    Some(normalized)
}

fn file_node_for_path<'a>(index: &'a GraphIndex, path: &str) -> Option<&'a Node> {
    index
        .graph
        .nodes
        .iter()
        .filter(|node| node.layer != NodeLayer::Symbol && node.path.as_deref() == Some(path))
        .min_by(|left, right| left.id.cmp(&right.id))
}

fn owning_file_node<'a>(index: &'a GraphIndex, id: &str) -> Option<&'a Node> {
    let node = index.node(id)?;
    if node.layer == NodeLayer::Symbol {
        node.parent_id
            .as_deref()
            .and_then(|parent| index.node(parent))
    } else {
        Some(node)
    }
}

const MAX_ROUTES_PER_ARTIFACT: usize = 32;

fn trusted_routes_for_assignments(
    assignments: &[PrimitiveAssignment],
    max_rounds: u8,
) -> BTreeSet<AllowedRoute> {
    if max_rounds <= 1 || assignments.len() <= 1 {
        return BTreeSet::new();
    }

    let mut routes = BTreeSet::new();
    let n = assignments.len();
    if n <= MAX_ROUTES_PER_ARTIFACT + 1 {
        for source in assignments {
            for destination in assignments {
                if source.key == destination.key {
                    continue;
                }
                routes.insert(AllowedRoute {
                    from: source.key.clone(),
                    to: destination.key.clone(),
                });
            }
        }
        return routes;
    }

    for (idx, source) in assignments.iter().enumerate() {
        let mut selected = HashSet::with_capacity(MAX_ROUTES_PER_ARTIFACT);
        let mut try_add = |target_idx: usize| -> bool {
            if selected.len() < MAX_ROUTES_PER_ARTIFACT
                && target_idx != idx
                && selected.insert(target_idx)
            {
                routes.insert(AllowedRoute {
                    from: source.key.clone(),
                    to: assignments[target_idx].key.clone(),
                });
            }
            selected.len() >= MAX_ROUTES_PER_ARTIFACT
        };

        for offset in 1..=16 {
            try_add((idx + offset) % n);
        }
        for offset in 1..=8 {
            try_add((idx + n - (offset % n)) % n);
        }
        let mut chord = 32usize;
        while chord < n {
            try_add((idx + chord) % n);
            chord = chord.saturating_mul(2);
        }
        for offset in 17..n {
            if try_add((idx + offset) % n) {
                break;
            }
        }
    }
    routes
}

fn classification_from_path(path: &str) -> String {
    match Path::new(path)
        .extension()
        .and_then(|extension| extension.to_str())
        .unwrap_or_default()
        .to_ascii_lowercase()
        .as_str()
    {
        "rs" => "rust_source",
        "py" => "python_source",
        "js" | "mjs" | "cjs" => "javascript_source",
        "ts" | "tsx" => "typescript_source",
        "go" => "go_source",
        _ => "source",
    }
    .to_string()
}

fn working_set_digest(assignments: &[PrimitiveAssignment]) -> String {
    let mut hasher = Sha256::new();
    for assignment in assignments {
        hasher.update(assignment.path.as_bytes());
        hasher.update([0]);
        hasher.update(assignment.base_sha256.as_bytes());
        hasher.update([0]);
    }
    format!("{:x}", hasher.finalize())
}

fn plan_digest(plan: &ActivationPlan) -> Result<String> {
    #[derive(serde::Serialize)]
    struct DigestView<'a> {
        run_id: &'a str,
        task_sha256: &'a str,
        selection_mode: &'a str,
        max_rounds: u8,
        repository_id: &'a str,
        head_tree: &'a Option<String>,
        graph_sha256: &'a Option<String>,
        activation_census_sha256: &'a str,
        activation_census_complete: bool,
        activation_ranking_complete: bool,
        working_set_sha256: &'a str,
        assignments: &'a [PrimitiveAssignment],
        allowed_routes: &'a BTreeSet<AllowedRoute>,
    }
    let bytes = serde_json::to_vec(&DigestView {
        run_id: &plan.run_id,
        task_sha256: &plan.task_sha256,
        selection_mode: &plan.selection_mode,
        max_rounds: plan.max_rounds,
        repository_id: &plan.binding.repository_id,
        head_tree: &plan.binding.head_tree,
        graph_sha256: &plan.binding.graph_sha256,
        activation_census_sha256: &plan.binding.activation_census_sha256,
        activation_census_complete: plan.binding.activation_census_complete,
        activation_ranking_complete: plan.binding.activation_ranking_complete,
        working_set_sha256: &plan.binding.working_set_sha256,
        assignments: &plan.assignments,
        allowed_routes: &plan.allowed_routes,
    })?;
    Ok(sha256(&bytes))
}

fn git_head_tree(root: &Path) -> Option<String> {
    let repository = git2::Repository::discover(root).ok()?;
    let tree = repository.head().ok()?.peel_to_tree().ok()?;
    Some(tree.id().to_string())
}

pub(crate) async fn binding_changes(
    prepared: &PreparedActivation,
    safety: &SafetyConfig,
) -> Vec<String> {
    let mut changes = Vec::new();
    if git_head_tree(&prepared.root) != prepared.plan.binding.head_tree {
        changes.push("Git HEAD tree changed".to_string());
    }
    if current_graph_digest(&prepared.root, safety).await != prepared.plan.binding.graph_sha256 {
        changes.push("advisory graph bytes changed".to_string());
    }
    match recomputed_localization_census(&prepared.root, safety).await {
        Ok(census) if census.manifest_sha256 == prepared.plan.binding.activation_census_sha256 => {}
        Ok(_) => changes.push("activation census changed".to_string()),
        Err(error) => changes.push(format!(
            "activation census is no longer reproducible: {}",
            safe_error(&error, &prepared.root)
        )),
    }
    for assignment in &prepared.plan.assignments {
        let current = super::safe_read::read_relative_regular(
            &prepared.root,
            Path::new(&assignment.path),
            safety,
            MAX_ARTIFACT_BYTES,
        )
        .await;
        match current {
            Ok((_text, bytes)) if sha256(&bytes) == assignment.base_sha256 => {}
            Ok(_) => changes.push(format!("{} content changed", assignment.path)),
            Err(error) => changes.push(format!(
                "{} is no longer readable: {}",
                assignment.path,
                short_error(&error)
            )),
        }
    }
    changes
}

async fn current_graph_digest(root: &Path, _safety: &SafetyConfig) -> Option<String> {
    let path = crate::evolve::graph_cache::graph_path(root);
    if std::fs::symlink_metadata(&path).is_err() {
        return None;
    }
    read_advisory_graph_bytes(root)
        .await
        .ok()
        .map(|bytes| sha256(&bytes))
}

async fn read_advisory_graph_bytes(root: &Path) -> Result<Vec<u8>> {
    let root = root.to_path_buf();
    crate::tools::workspace_root::spawn_blocking(move || read_advisory_graph_bytes_sync(&root))
        .await
        .context("advisory graph read task panicked")?
}

#[cfg(unix)]
fn read_advisory_graph_bytes_sync(root: &Path) -> Result<Vec<u8>> {
    use std::io::Read;
    use std::os::unix::ffi::OsStrExt;
    use std::os::unix::fs::{MetadataExt, OpenOptionsExt};
    use std::os::unix::io::{AsRawFd, FromRawFd};

    let meta = std::fs::symlink_metadata(root)
        .with_context(|| format!("cannot pin artifact harness root: {}", root.display()))?;
    anyhow::ensure!(!meta.file_type().is_symlink(), "root is a symlink");
    let expected = std::fs::canonicalize(root)?;
    let root_dir = std::fs::OpenOptions::new()
        .read(true)
        .custom_flags(libc::O_DIRECTORY | libc::O_NOFOLLOW | libc::O_CLOEXEC)
        .open(root)?;
    let real_root = crate::safety::path_validator::fd_real_path(&root_dir, &expected)?;
    anyhow::ensure!(real_root == expected, "root changed during open");
    let root_dev = root_dir.metadata()?.dev();

    let openat_step =
        |parent: &std::fs::File, name: &str, directory: bool| -> Result<std::fs::File> {
            let c_name = std::ffi::CString::new(std::ffi::OsStr::new(name).as_bytes())?;
            let flags = libc::O_RDONLY
                | libc::O_NOFOLLOW
                | libc::O_CLOEXEC
                | if directory {
                    libc::O_DIRECTORY
                } else {
                    libc::O_NONBLOCK
                };
            let fd = unsafe { libc::openat(parent.as_raw_fd(), c_name.as_ptr(), flags) };
            if fd < 0 {
                return Err(std::io::Error::last_os_error().into());
            }
            Ok(unsafe { std::fs::File::from_raw_fd(fd) })
        };

    let dot_selfware = openat_step(&root_dir, ".selfware", true)?;
    anyhow::ensure!(
        dot_selfware.metadata()?.dev() == root_dev,
        "graph directory crossed device"
    );
    let mut file = openat_step(&dot_selfware, "evolve-graph.yaml", false)?;
    let metadata = file.metadata()?;
    anyhow::ensure!(metadata.dev() == root_dev, "graph file crossed device");
    anyhow::ensure!(metadata.is_file(), "graph entry is not a regular file");
    anyhow::ensure!(metadata.nlink() == 1, "graph file has multiple hard links");
    unsafe {
        let fd = file.as_raw_fd();
        let flags = libc::fcntl(fd, libc::F_GETFL);
        if flags != -1 {
            libc::fcntl(fd, libc::F_SETFL, flags & !libc::O_NONBLOCK);
        }
    }
    let lexical = expected.join(".selfware/evolve-graph.yaml");
    let real = crate::safety::path_validator::fd_real_path(&file, &lexical)?;
    anyhow::ensure!(
        real.starts_with(&real_root) && real != real_root,
        "graph file resolved outside root"
    );
    anyhow::ensure!(metadata.len() <= MAX_GRAPH_BYTES, "graph file exceeds cap");
    let mut bytes = Vec::with_capacity(metadata.len().min(MAX_GRAPH_BYTES) as usize);
    file.by_ref()
        .take(MAX_GRAPH_BYTES.saturating_add(1))
        .read_to_end(&mut bytes)?;
    anyhow::ensure!(
        bytes.len() as u64 <= MAX_GRAPH_BYTES,
        "graph file grew beyond cap"
    );
    Ok(bytes)
}

#[cfg(not(unix))]
fn read_advisory_graph_bytes_sync(_root: &Path) -> Result<Vec<u8>> {
    anyhow::bail!("advisory graph secure component-relative reads are unavailable on this platform")
}

fn sha256(bytes: &[u8]) -> String {
    format!("{:x}", Sha256::digest(bytes))
}

fn safe_error(error: &anyhow::Error, root: &Path) -> String {
    let redacted = crate::observability::telemetry::redact_secrets(&error.to_string());
    let local = redacted.replace(&root.to_string_lossy().to_string(), ".");
    display_safe(&local).chars().take(300).collect()
}

fn short_error(error: &anyhow::Error) -> String {
    display_safe(&crate::observability::telemetry::redact_secrets(
        &error.to_string(),
    ))
    .chars()
    .take(300)
    .collect()
}

fn display_safe(value: &str) -> String {
    value
        .chars()
        .map(|character| {
            if character.is_control() && !matches!(character, '\n' | '\r' | '\t') {
                '\u{fffd}'
            } else {
                character
            }
        })
        .collect()
}

const MAX_ACTIVATION_WARNINGS: usize = 20;

fn push_warning(warnings: &mut Vec<String>, omitted_warnings: &mut usize, warning: String) {
    if *omitted_warnings == 0 && warnings.len() < MAX_ACTIVATION_WARNINGS {
        warnings.push(warning);
    } else if *omitted_warnings == 0 {
        // Reserve the final slot for a non-droppable summary warning so callers
        // never silently lose post-census skip notices past the 20-warning cap.
        warnings.pop();
        *omitted_warnings = 2;
        warnings.push(format!(
            "... and {} additional activation warnings omitted",
            *omitted_warnings
        ));
    } else {
        *omitted_warnings = omitted_warnings.saturating_add(1);
        if let Some(last) = warnings.last_mut() {
            *last = format!(
                "... and {} additional activation warnings omitted",
                *omitted_warnings
            );
        }
    }
}

#[cfg(test)]
#[path = "../../../tests/unit/orchestration/primitives/activation_test.rs"]
mod tests;
