//! Local HTTP workspace for the self-evolve graph, IDE, and grounded actions.

use anyhow::{Context, Result};
use axum::{
    extract::{Path as AxumPath, Query, Request, State},
    http::{HeaderMap, HeaderValue, StatusCode},
    middleware::{self, Next},
    response::{IntoResponse, Response},
    routing::{get, post},
    Json, Router,
};
use serde::Deserialize;
use serde_json::{json, Value};
use sha2::{Digest, Sha256};
use std::collections::{HashMap, HashSet};
use std::path::{Path, PathBuf};
use std::sync::{Arc, RwLock};
use tokio::net::TcpListener;
use tokio::sync::Mutex as AsyncMutex;

use super::assistant::{
    evidence_from_document, evidence_from_document_excluding_ranges, GroundedAssistant,
    ReviewProtocolError,
};
use super::context_fit::{fit_tier, FitBudget, FitOutcome, RequestedMode, TierMeasurer};
use super::deletion::preview_deletion;
use super::diagnostics::{AnalysisKind, DiagnosticsEngine};
use super::envelope::{build_envelope_with_root, ContextEnvelope, ProjectedDocument};
use super::git::GitEngine;
use super::readiness::ReadinessEngine;
use super::{
    validate_graph, Action, ActionEngine, AstAnalyzer, ComponentPersona, ContextComposer,
    ContextMode, DocumentSnapshot, EdgeType, Graph, GraphBuilder, IdeEngine, NodeLayer,
    OntologyStore,
};
use crate::config::Config;

pub mod device_mesh;
pub mod engine_panel;
mod friction;
pub(crate) mod phi_activity;
pub mod phi_panel;
mod speech;

#[cfg_attr(not(feature = "tui"), allow(unused_imports))]
pub(crate) use phi_activity::read_workspace_activity;

/// Opt-in for UI iteration: names the `src/evolve/web` of a selfware source
/// checkout to serve from disk instead of the embedded assets. Never derived
/// from the working directory: that is the project under analysis, and a
/// checkout shipping its own `src/evolve/web/` would otherwise replace the
/// UI with a script that runs in the server's origin and holds the session
/// token.
const DEV_WEB_DIR_ENV: &str = "SELFWARE_EVOLVE_WEB_DIR";
const SESSION_HEADER: &str = "x-selfware-session";
const CONTENT_SECURITY_POLICY: &str = "default-src 'self'; script-src 'self'; style-src 'self' 'unsafe-inline'; img-src 'self' data:; media-src 'self' blob:; font-src 'self' data:; connect-src 'self'; worker-src 'self' blob:; object-src 'none'; base-uri 'none'; frame-ancestors 'none'; form-action 'self'";

/// Maximum number of retained review jobs in memory (`Queued`, `Running`, `Done`, `Failed`).
/// Oldest terminal (`Done` / `Failed`) entries are evicted FIFO when inserting new jobs.
pub(crate) const MAX_RETAINED_REVIEW_RUNS: usize = 256;
/// Maximum concurrent non-terminal (`Queued` / `Running`) background review jobs before HTTP 429.
pub(crate) const MAX_ACTIVE_REVIEW_RUNS: usize = 16;
/// Maximum concurrent active/waiting synchronous assistant task/chat requests before HTTP 429.
pub(crate) const MAX_ACTIVE_ASSISTANT_TASKS: usize = 16;

type ApiError = (StatusCode, Json<Value>);
type ApiResult<T> = std::result::Result<T, ApiError>;

/// Default time-to-live (`5s`) for a cached [`super::ConceptIndex`] snapshot backing
/// `/api/xray` and `/api/xray/hubs`.
pub const DEFAULT_XRAY_CACHE_TTL: std::time::Duration = std::time::Duration::from_secs(5);

#[derive(Debug, Clone, Copy, PartialEq, Eq)]
struct SrcFreshnessStamp {
    file_count: u64,
    total_len: u64,
    max_mtime_ns: i128,
    tree_digest: u64,
    skipped_symlinks: u64,
    skipped_private_dirs: u64,
    walk_errors: u64,
}

#[derive(Clone)]
pub(crate) struct CachedXraySnapshot {
    pub(crate) index: Arc<super::ConceptIndex>,
    stamp: SrcFreshnessStamp,
    cached_at: tokio::time::Instant,
    ttl: std::time::Duration,
}

impl CachedXraySnapshot {
    #[inline]
    fn is_within_ttl(&self) -> bool {
        self.cached_at.elapsed() < self.ttl
    }
}

#[derive(Debug, Clone, Copy, Default)]
struct ConceptIndexCacheMeta {
    stamp: Option<SrcFreshnessStamp>,
    has_usable_index: bool,
}

fn fnv1a_mix(mut state: u64, bytes: &[u8]) -> u64 {
    for &b in bytes {
        state ^= u64::from(b);
        state = state.wrapping_mul(0x1000_0000_01b3);
    }
    state
}

fn compute_src_freshness_stamp(src_root: &Path) -> std::result::Result<SrcFreshnessStamp, String> {
    let root_meta = std::fs::symlink_metadata(src_root)
        .map_err(|e| format!("src root '{}' stat failed: {e}", src_root.display()))?;
    if root_meta.file_type().is_symlink() || !root_meta.is_dir() {
        return Err(format!(
            "src root '{}' is not a regular directory",
            src_root.display()
        ));
    }
    if crate::safety::source_context::path_contains_private_discovery_state(src_root)
        || std::fs::canonicalize(src_root).ok().is_some_and(|c| {
            crate::safety::source_context::path_contains_private_discovery_state(&c)
        })
        || crate::safety::source_context::discovery_root_is_private(src_root)
    {
        return Err(format!(
            "src root '{}' overlaps private discovery state",
            src_root.display()
        ));
    }
    std::fs::read_dir(src_root)
        .map_err(|e| format!("src root '{}' is not readable: {e}", src_root.display()))?;

    let mut file_count = 0u64;
    let mut total_len = 0u64;
    let mut max_mtime_ns = i128::MIN;
    let mut tree_digest = 0xcbf2_9ce4_8422_2325_u64;
    let mut skipped_symlinks = 0u64;
    let mut skipped_private_dirs = 0u64;
    let mut walk_errors = 0u64;

    let mut it = walkdir::WalkDir::new(src_root)
        .sort_by_file_name()
        .follow_links(false)
        .into_iter();
    while let Some(entry_res) = it.next() {
        let entry = match entry_res {
            Ok(entry) => entry,
            Err(_) => {
                walk_errors = walk_errors.saturating_add(1);
                tree_digest = fnv1a_mix(tree_digest, b"!walk_err!");
                continue;
            }
        };
        if entry.depth() == 0 {
            continue;
        }
        let rel_lossy = entry
            .path()
            .strip_prefix(src_root)
            .unwrap_or(entry.path())
            .to_string_lossy();
        if entry.path_is_symlink() || entry.file_type().is_symlink() {
            skipped_symlinks = skipped_symlinks.saturating_add(1);
            tree_digest = fnv1a_mix(tree_digest, b"sym:");
            tree_digest = fnv1a_mix(tree_digest, rel_lossy.as_bytes());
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
                    && src_root
                        .file_name()
                        .and_then(|n| n.to_str())
                        .is_none_or(|n| !matches!(n, "src" | "tests" | "examples"));
                if !is_active_root_git {
                    skipped_private_dirs = skipped_private_dirs.saturating_add(1);
                    tree_digest = fnv1a_mix(tree_digest, b"priv:");
                    tree_digest = fnv1a_mix(tree_digest, rel_lossy.as_bytes());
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
            tree_digest = fnv1a_mix(tree_digest, b"nonfile:");
            tree_digest = fnv1a_mix(tree_digest, rel_lossy.as_bytes());
            continue;
        }
        if entry.path().extension().is_none_or(|e| e != "rs") {
            continue;
        }
        let Ok(meta) = entry.metadata() else {
            walk_errors = walk_errors.saturating_add(1);
            tree_digest = fnv1a_mix(tree_digest, b"meta_err:");
            tree_digest = fnv1a_mix(tree_digest, rel_lossy.as_bytes());
            continue;
        };
        file_count = file_count.saturating_add(1);
        total_len = total_len.saturating_add(meta.len());
        let mtime_ns = meta
            .modified()
            .ok()
            .and_then(|t| {
                t.duration_since(std::time::UNIX_EPOCH)
                    .ok()
                    .map(|d| d.as_nanos() as i128)
            })
            .unwrap_or(0);
        if mtime_ns > max_mtime_ns {
            max_mtime_ns = mtime_ns;
        }
        tree_digest = fnv1a_mix(tree_digest, b"rs:");
        tree_digest = fnv1a_mix(tree_digest, rel_lossy.as_bytes());
        tree_digest = fnv1a_mix(tree_digest, &meta.len().to_le_bytes());
        tree_digest = fnv1a_mix(tree_digest, &mtime_ns.to_le_bytes());
        #[cfg(unix)]
        {
            use std::os::unix::fs::MetadataExt;
            tree_digest = fnv1a_mix(tree_digest, &meta.ino().to_le_bytes());
            tree_digest = fnv1a_mix(tree_digest, &meta.mode().to_le_bytes());
            tree_digest = fnv1a_mix(tree_digest, &meta.ctime().to_le_bytes());
            tree_digest = fnv1a_mix(tree_digest, &meta.ctime_nsec().to_le_bytes());
        }
    }
    if max_mtime_ns == i128::MIN {
        max_mtime_ns = 0;
    }
    Ok(SrcFreshnessStamp {
        file_count,
        total_len,
        max_mtime_ns,
        tree_digest,
        skipped_symlinks,
        skipped_private_dirs,
        walk_errors,
    })
}

fn build_verified_concept_index(src_root: &Path) -> Result<super::ConceptIndex> {
    let root_meta = std::fs::symlink_metadata(src_root)
        .with_context(|| format!("failed stating src root '{}'", src_root.display()))?;
    if root_meta.file_type().is_symlink() || !root_meta.is_dir() {
        anyhow::bail!(
            "src root '{}' is not a regular directory",
            src_root.display()
        );
    }
    std::fs::read_dir(src_root)
        .with_context(|| format!("failed reading src root '{}'", src_root.display()))?;
    let idx = super::ConceptIndex::build(src_root)?;
    if idx.walk_errors() > 0 && idx.concept_count() == 0 {
        anyhow::bail!(
            "ConceptIndex scan of '{}' encountered {} walk error(s) with 0 readable concepts",
            src_root.display(),
            idx.walk_errors()
        );
    }
    Ok(idx)
}

#[derive(Clone)]
pub struct EvolveServer {
    graph: Arc<RwLock<Graph>>,
    composer: Arc<RwLock<ContextComposer>>,
    actions: Arc<ActionEngine>,
    persona: Arc<ComponentPersona>,
    ide: Arc<IdeEngine>,
    ast: Arc<AstAnalyzer>,
    diagnostics: Arc<DiagnosticsEngine>,
    git: Arc<GitEngine>,
    readiness: Arc<ReadinessEngine>,
    assistant: Arc<GroundedAssistant>,
    concept_index: Arc<RwLock<Arc<super::ConceptIndex>>>,
    concept_index_meta: Arc<RwLock<ConceptIndexCacheMeta>>,
    xray_cache: Arc<RwLock<Option<CachedXraySnapshot>>>,
    xray_cache_ttl: std::time::Duration,
    concept_index_refresh_lock: Arc<AsyncMutex<()>>,
    concept_index_build_count: Arc<std::sync::atomic::AtomicU64>,
    #[cfg(feature = "self-improvement")]
    apply_runs: super::ApplyRegistry,
    ontology: Option<Arc<OntologyStore>>,
    project_root: Arc<PathBuf>,
    configured_model: Arc<String>,
    endpoint_host: Arc<String>,
    context_length: usize,
    requested_mode: Arc<RwLock<RequestedMode>>,
    fit_budget: FitBudget,
    last_fit: Arc<RwLock<Option<FitOutcome>>>,
    envelope: Arc<RwLock<Option<ContextEnvelope>>>,
    evidence_token_budget: usize,
    session_token: Arc<String>,
    write_lock: Arc<AsyncMutex<()>>,
    analysis_lock: Arc<AsyncMutex<()>>,
    assistant_lock: Arc<AsyncMutex<()>>,
    assistant_task_permits: Arc<tokio::sync::Semaphore>,
    review_job_permits: Arc<tokio::sync::Semaphore>,
    git_lock: Arc<AsyncMutex<()>>,
    review_jobs: Arc<AsyncMutex<HashMap<String, ReviewJob>>>,
    review_job_seq: Arc<std::sync::atomic::AtomicU64>,
    speech: speech::SpeechBridge,
    friction: friction::FrictionFeed,
    mesh_hub: Arc<device_mesh::DeviceMeshHub>,
    run_supervisor: Arc<crate::supervision::RunSupervisor>,
    project_tracker: Arc<RwLock<crate::phi::project_tracker::ProjectTracker>>,
    phi_project_policy: Arc<RwLock<crate::phi::project_policy::PhiProjectPolicy>>,
    phi_runtime_policy: Arc<RwLock<crate::phi::policy::PhiPolicy>>,
    phi_presence: Arc<AsyncMutex<crate::phi::policy::PhiPresence>>,
    agent_tier_overrides:
        Arc<RwLock<HashMap<String, crate::supervision::run_supervisor::CascadeTier>>>,
    approval_broker: Arc<crate::safety::jit_access::PendingApprovalBroker>,
    engine_panel_state: Arc<AsyncMutex<engine_panel::EnginePanelState>>,
    bound_port: Arc<std::sync::atomic::AtomicU16>,
    bound_mesh_tls_port: Arc<std::sync::atomic::AtomicU16>,
    mesh_tls_bind_addr: Option<std::net::SocketAddr>,
    mesh_tls_san_ips: Vec<std::net::IpAddr>,
}

impl EvolveServer {
    /// Test and compatibility constructor using the repository root and default
    /// model configuration. No model request is made during construction.
    pub fn new(graph: Graph) -> Self {
        Self::build(graph, ".", &Config::default(), false)
            .expect("default evolve server configuration must be valid")
    }

    /// Construct an isolated server for an explicit project root without
    /// loading or persisting the repository ontology cache.
    pub fn for_project(graph: Graph, project_root: impl AsRef<Path>) -> Result<Self> {
        Self::build(graph, project_root, &Config::default(), false)
    }

    pub fn with_config(
        derived_graph: Graph,
        project_root: impl AsRef<Path>,
        config: &Config,
    ) -> Result<Self> {
        Self::build(derived_graph, project_root, config, true)
    }

    fn build(
        derived_graph: Graph,
        project_root: impl AsRef<Path>,
        config: &Config,
        persist_ontology: bool,
    ) -> Result<Self> {
        let project_root = std::fs::canonicalize(project_root.as_ref()).with_context(|| {
            format!("invalid project root: {}", project_root.as_ref().display())
        })?;
        let ontology_path = project_root.join(".selfware/evolve-graph.yaml");
        let ontology = OntologyStore::new(&ontology_path);
        let graph = if persist_ontology && ontology_path.exists() {
            let persisted = ontology
                .load()
                .with_context(|| format!("failed to load {}", ontology_path.display()))?;
            merge_derived_with_ontology(derived_graph, persisted)
        } else {
            derived_graph
        };
        let requested = RequestedMode::parse(&config.context_mode).map_err(anyhow::Error::msg)?;
        if !(0.1..=1.0).contains(&config.context_fit_ratio) {
            anyhow::bail!(
                "context_fit_ratio must be within 0.1..=1.0, got {}",
                config.context_fit_ratio
            );
        }
        let assistant = Arc::new(GroundedAssistant::new(config)?);
        let review_overhead_tokens = compute_review_framing_overhead_tokens();
        let fit_budget = if !config.sources.is_empty()
            && !crate::config::unpack::provenance_is_user_set(config, "context_fit_ratio")
        {
            FitBudget::from_measured_overhead(
                config.context_length,
                config.max_tokens,
                review_overhead_tokens,
                None,
            )
        } else {
            FitBudget::new(
                config.context_length,
                config.max_tokens,
                config.context_fit_ratio,
            )
        };
        let mut composer = ContextComposer::with_root(graph.clone(), &project_root);
        let (initial_mode, initial_fit) = fit_mode(&requested, &graph, &project_root, &fit_budget);
        composer.set_mode(initial_mode);
        let endpoint_host = url::Url::parse(&config.endpoint)
            .ok()
            .and_then(|url| url.host_str().map(str::to_string))
            .unwrap_or_else(|| "configured endpoint".to_string());
        let review_max_tokens = assistant.effective_max_tokens();
        let evidence_token_budget = config
            .context_length
            .saturating_sub(review_max_tokens)
            .saturating_sub(review_overhead_tokens);

        let src_root = project_root.join("src");
        let initial_stamp = compute_src_freshness_stamp(&src_root).ok();
        let (concept_index, concept_index_meta, initial_xray_cache) =
            match build_verified_concept_index(&src_root) {
                Ok(idx) => {
                    let idx_arc = Arc::new(idx);
                    let cached_snap = initial_stamp.map(|stamp| CachedXraySnapshot {
                        index: Arc::clone(&idx_arc),
                        stamp,
                        cached_at: tokio::time::Instant::now(),
                        ttl: DEFAULT_XRAY_CACHE_TTL,
                    });
                    (
                        idx_arc,
                        ConceptIndexCacheMeta {
                            stamp: initial_stamp,
                            has_usable_index: true,
                        },
                        cached_snap,
                    )
                }
                Err(_) => (
                    Arc::new(super::ConceptIndex::failed_walk()),
                    ConceptIndexCacheMeta {
                        stamp: None,
                        has_usable_index: false,
                    },
                    None,
                ),
            };
        let mesh_hub = device_mesh::DeviceMeshHub::new_for_workspace(
            &project_root,
            config.endpoint.clone(),
            config.model.clone(),
        );
        let approval_broker = Arc::new(crate::safety::jit_access::PendingApprovalBroker::new());
        register_active_approval_broker_for_workspace(&project_root, &approval_broker);
        let project_tracker =
            crate::phi::project_tracker::ProjectTracker::load_for_workspace(&project_root)
                .unwrap_or_default();
        let phi_project_policy = config.phi.policy.clone();
        let phi_runtime_policy = crate::phi::policy::PhiPolicy::from_env();
        let phi_presence = crate::phi::policy::PhiPresence::new(&phi_runtime_policy);
        let engine_panel_state = engine_panel::EnginePanelState::from_config(config);

        let server = Self {
            graph: Arc::new(RwLock::new(graph)),
            composer: Arc::new(RwLock::new(composer)),
            actions: Arc::new(ActionEngine::new()),
            persona: Arc::new(ComponentPersona::new()),
            ide: Arc::new(IdeEngine::for_project(&project_root)),
            ast: Arc::new(AstAnalyzer::new()),
            diagnostics: Arc::new(DiagnosticsEngine::new(&project_root)),
            git: Arc::new(GitEngine::new(&project_root)),
            readiness: Arc::new(ReadinessEngine::new(&project_root)),
            assistant,
            concept_index: Arc::new(RwLock::new(concept_index)),
            concept_index_meta: Arc::new(RwLock::new(concept_index_meta)),
            xray_cache: Arc::new(RwLock::new(initial_xray_cache)),
            xray_cache_ttl: DEFAULT_XRAY_CACHE_TTL,
            concept_index_refresh_lock: Arc::new(AsyncMutex::new(())),
            concept_index_build_count: Arc::new(std::sync::atomic::AtomicU64::new(1)),
            #[cfg(feature = "self-improvement")]
            apply_runs: super::apply::new_registry(),
            ontology: persist_ontology.then(|| Arc::new(ontology)),
            project_root: Arc::new(project_root),
            configured_model: Arc::new(config.model.clone()),
            endpoint_host: Arc::new(endpoint_host),
            context_length: config.context_length,
            requested_mode: Arc::new(RwLock::new(requested)),
            fit_budget,
            last_fit: Arc::new(RwLock::new(initial_fit)),
            envelope: Arc::new(RwLock::new(None)),
            evidence_token_budget,
            session_token: Arc::new(uuid::Uuid::new_v4().to_string()),
            write_lock: Arc::new(AsyncMutex::new(())),
            analysis_lock: Arc::new(AsyncMutex::new(())),
            assistant_lock: Arc::new(AsyncMutex::new(())),
            assistant_task_permits: Arc::new(tokio::sync::Semaphore::new(
                MAX_ACTIVE_ASSISTANT_TASKS,
            )),
            review_job_permits: Arc::new(tokio::sync::Semaphore::new(MAX_ACTIVE_REVIEW_RUNS)),
            git_lock: Arc::new(AsyncMutex::new(())),
            review_jobs: Arc::new(AsyncMutex::new(HashMap::new())),
            review_job_seq: Arc::new(std::sync::atomic::AtomicU64::new(1)),
            speech: speech::SpeechBridge::from_env()?,
            friction: friction::FrictionFeed::default(),
            mesh_hub,
            run_supervisor: Arc::new(crate::supervision::RunSupervisor::new()),
            project_tracker: Arc::new(RwLock::new(project_tracker)),
            phi_project_policy: Arc::new(RwLock::new(phi_project_policy)),
            phi_runtime_policy: Arc::new(RwLock::new(phi_runtime_policy)),
            phi_presence: Arc::new(AsyncMutex::new(phi_presence)),
            agent_tier_overrides: Arc::new(RwLock::new(HashMap::new())),
            approval_broker,
            engine_panel_state: Arc::new(AsyncMutex::new(engine_panel_state)),
            bound_port: Arc::new(std::sync::atomic::AtomicU16::new(0)),
            bound_mesh_tls_port: Arc::new(std::sync::atomic::AtomicU16::new(0)),
            mesh_tls_bind_addr: None,
            mesh_tls_san_ips: Vec::new(),
        };
        let initial_envelope = server.rebuild_envelope()?;
        if matches!(server.requested_mode()?, RequestedMode::Fixed(_)) {
            validate_pinned_envelope(&initial_envelope, server.fit_budget.usable())?;
        }
        Ok(server)
    }

    pub fn session_token(&self) -> &str {
        self.session_token.as_str()
    }

    pub(crate) fn try_acquire_assistant_task_permit(
        &self,
    ) -> ApiResult<tokio::sync::OwnedSemaphorePermit> {
        self.assistant_task_permits
            .clone()
            .try_acquire_owned()
            .map_err(|_| {
                (
                    StatusCode::TOO_MANY_REQUESTS,
                    Json(json!({
                        "error": "assistant_queue_busy",
                        "detail": format!(
                            "too many concurrent assistant tasks (max {MAX_ACTIVE_ASSISTANT_TASKS})"
                        ),
                        "max_active_runs": MAX_ACTIVE_ASSISTANT_TASKS,
                    })),
                )
            })
    }

    async fn admit_review_job(&self) -> ApiResult<tokio::sync::OwnedSemaphorePermit> {
        let mut jobs = self.review_jobs.lock().await;
        let active = prune_and_count_active_review_jobs(&mut jobs);
        if active >= MAX_ACTIVE_REVIEW_RUNS {
            return Err(review_queue_busy_error(active));
        }
        self.review_job_permits
            .clone()
            .try_acquire_owned()
            .map_err(|_| {
                let in_flight = MAX_ACTIVE_REVIEW_RUNS
                    .saturating_sub(self.review_job_permits.available_permits())
                    .max(active)
                    .max(MAX_ACTIVE_REVIEW_RUNS);
                review_queue_busy_error(in_flight)
            })
    }

    /// Access the Sovereign Zero-Cloud Device Mesh Hub attached to this server.
    pub fn mesh_hub(&self) -> &Arc<device_mesh::DeviceMeshHub> {
        &self.mesh_hub
    }

    /// Alias for [`Self::mesh_hub`] returning the attached [`device_mesh::DeviceMeshHub`].
    pub fn device_mesh_hub(&self) -> &Arc<device_mesh::DeviceMeshHub> {
        &self.mesh_hub
    }

    /// Replace the [`device_mesh::DeviceMeshHub`] attached to this server.
    pub fn with_device_mesh_hub(mut self, mesh_hub: Arc<device_mesh::DeviceMeshHub>) -> Self {
        device_mesh::DeviceMeshHub::register_active_for_workspace(&self.project_root, &mesh_hub);
        self.mesh_hub = mesh_hub;
        self
    }

    /// Wire this server's shared [`crate::safety::jit_access::PendingApprovalBroker`] and
    /// [`device_mesh::DeviceMeshHub`] onto `agent` so interactive R4 prompts and remote
    /// hardware-biometric `/api/mesh/approvals` decisions settle end-to-end (`P0 #3`).
    pub fn attach_to_agent(&self, agent: &mut crate::agent::Agent) {
        device_mesh::DeviceMeshHub::register_active_for_workspace(
            &self.project_root,
            &self.mesh_hub,
        );
        register_active_approval_broker_for_workspace(&self.project_root, &self.approval_broker);
        agent.set_approval_broker(Some(Arc::clone(&self.approval_broker)));
        agent.set_device_mesh_hub(Some(Arc::clone(&self.mesh_hub)));
    }

    /// Access the shared [`crate::supervision::RunSupervisor`] backing `/api/phi/agents`.
    pub fn run_supervisor(&self) -> &Arc<crate::supervision::RunSupervisor> {
        &self.run_supervisor
    }

    /// Access the shared [`crate::phi::project_tracker::ProjectTracker`] backing `/api/phi/projects`.
    pub fn project_tracker(&self) -> &Arc<RwLock<crate::phi::project_tracker::ProjectTracker>> {
        &self.project_tracker
    }

    /// Access the shared [`crate::phi::project_policy::PhiProjectPolicy`] backing `/api/phi/policy`.
    pub fn phi_project_policy(&self) -> &Arc<RwLock<crate::phi::project_policy::PhiProjectPolicy>> {
        &self.phi_project_policy
    }

    /// Access the shared [`crate::safety::jit_access::PendingApprovalBroker`] backing `/api/phi/approvals`.
    pub fn approval_broker(&self) -> &Arc<crate::safety::jit_access::PendingApprovalBroker> {
        &self.approval_broker
    }

    /// Attach external runtime bridges (supervisor, tracker, policy, approval broker)
    /// when embedding `EvolveServer` inside an active agent/TUI session.
    pub fn with_runtime_bridges(
        mut self,
        run_supervisor: Arc<crate::supervision::RunSupervisor>,
        project_tracker: Arc<RwLock<crate::phi::project_tracker::ProjectTracker>>,
        phi_project_policy: Arc<RwLock<crate::phi::project_policy::PhiProjectPolicy>>,
        approval_broker: Arc<crate::safety::jit_access::PendingApprovalBroker>,
    ) -> Self {
        register_active_approval_broker_for_workspace(&self.project_root, &approval_broker);
        self.run_supervisor = run_supervisor;
        self.project_tracker = project_tracker;
        self.phi_project_policy = phi_project_policy;
        self.approval_broker = approval_broker;
        self
    }
}

/// Default TCP port for the dedicated `tokio-rustls` pinned-HTTPS Sovereign Device Mesh listener.
pub const DEFAULT_MESH_TLS_PORT: u16 = 8443;

fn format_mesh_https_ip_endpoint(ip: std::net::IpAddr, port: u16) -> String {
    let effective_ip = match ip {
        std::net::IpAddr::V4(v4) if v4.is_unspecified() => {
            std::net::IpAddr::V4(std::net::Ipv4Addr::LOCALHOST)
        }
        std::net::IpAddr::V6(v6) if v6.is_unspecified() => {
            std::net::IpAddr::V6(std::net::Ipv6Addr::LOCALHOST)
        }
        other => other,
    };
    match effective_ip {
        std::net::IpAddr::V4(v4) => format!("https://{v4}:{port}"),
        std::net::IpAddr::V6(v6) => format!("https://[{v6}]:{port}"),
    }
}

fn active_workspace_approval_brokers_registry() -> &'static std::sync::Mutex<
    HashMap<PathBuf, std::sync::Weak<crate::safety::jit_access::PendingApprovalBroker>>,
> {
    static REGISTRY: std::sync::OnceLock<
        std::sync::Mutex<
            HashMap<PathBuf, std::sync::Weak<crate::safety::jit_access::PendingApprovalBroker>>,
        >,
    > = std::sync::OnceLock::new();
    REGISTRY.get_or_init(|| std::sync::Mutex::new(HashMap::new()))
}

/// Register a live [`crate::safety::jit_access::PendingApprovalBroker`] for `workspace_root`.
pub fn register_active_approval_broker_for_workspace(
    workspace_root: &Path,
    broker: &Arc<crate::safety::jit_access::PendingApprovalBroker>,
) {
    if workspace_root.as_os_str().is_empty() {
        return;
    }
    let key =
        std::fs::canonicalize(workspace_root).unwrap_or_else(|_| workspace_root.to_path_buf());
    if let Ok(mut map) = active_workspace_approval_brokers_registry().lock() {
        map.retain(|_, weak| weak.strong_count() > 0);
        map.insert(key, Arc::downgrade(broker));
    }
}

/// Resolve the live in-process [`crate::safety::jit_access::PendingApprovalBroker`] for `workspace_root`, if any.
pub fn active_approval_broker_for_workspace(
    workspace_root: &Path,
) -> Option<Arc<crate::safety::jit_access::PendingApprovalBroker>> {
    if workspace_root.as_os_str().is_empty() {
        return None;
    }
    let canon =
        std::fs::canonicalize(workspace_root).unwrap_or_else(|_| workspace_root.to_path_buf());
    if let Ok(mut map) = active_workspace_approval_brokers_registry().lock() {
        map.retain(|_, weak| weak.strong_count() > 0);
        for ancestor in canon.ancestors() {
            if let Some(weak) = map.get(ancestor) {
                if let Some(live) = weak.upgrade() {
                    return Some(live);
                }
            }
        }
    }
    None
}

impl EvolveServer {
    /// Enable or disable private LAN / USB mesh endpoints and surface isolation on this server.
    pub fn set_lan_mesh_enabled(&self, enabled: bool) {
        self.mesh_hub.set_lan_mesh_enabled(enabled);
    }

    /// Configure an explicit bind `SocketAddr` for the dedicated `tokio-rustls` pinned-HTTPS
    /// Device Mesh listener (`MC1`). Defaults to `SELFWARE_MESH_TLS_ADDR` or `127.0.0.1:0`.
    pub fn with_mesh_tls_bind_addr(mut self, addr: std::net::SocketAddr) -> Self {
        self.mesh_tls_bind_addr = Some(addr);
        self
    }

    /// Pre-configure additional sovereign loopback/LAN SubjectAlternativeName IP addresses
    /// to embed in the pinned mesh TLS certificate on `start_with_shutdown` (`P3-1`).
    pub fn with_mesh_tls_san_ips<I>(mut self, ips: I) -> Self
    where
        I: IntoIterator<Item = std::net::IpAddr>,
    {
        for ip in ips {
            if !ip.is_unspecified()
                && device_mesh::is_allowed_mesh_peer_ip(ip)
                && !self.mesh_tls_san_ips.contains(&ip)
            {
                self.mesh_tls_san_ips.push(ip);
            }
        }
        self
    }

    /// Configure the TTL for cached `/api/xray` and `/api/xray/hubs` snapshots (defaults to `5s`).
    pub fn with_xray_cache_ttl(mut self, ttl: std::time::Duration) -> Self {
        self.xray_cache_ttl = ttl;
        if let Ok(mut guard) = self.xray_cache.write() {
            if let Some(ref mut snap) = *guard {
                snap.ttl = ttl;
            }
        }
        self
    }

    /// Explicitly invalidate the cached `Xray` / `ConceptIndex` snapshot so the next
    /// `/api/xray` or `/api/xray/hubs` request rebuilds from `src/`.
    pub fn invalidate_xray_cache(&self) {
        if let Ok(mut cache) = self.xray_cache.write() {
            *cache = None;
        }
        if let Ok(mut meta) = self.concept_index_meta.write() {
            meta.stamp = None;
        }
    }

    /// Explicitly invalidate the cached `ConceptIndex` freshness stamp so the next
    /// `/api/xray` or `/api/xray/hubs` request re-indexes `src/` while retaining the
    /// prior valid `ConceptIndex` as a fallback on transient read errors (`P3-3`).
    pub fn invalidate_concept_index_cache(&self) {
        self.invalidate_xray_cache();
    }

    /// Measured count of `ConceptIndex::build` invocations performed by this server (`P3-3`).
    pub fn concept_index_build_count(&self) -> u64 {
        self.concept_index_build_count
            .load(std::sync::atomic::Ordering::Acquire)
    }

    /// Return the live port bound by this server's dedicated `tokio-rustls` pinned-HTTPS
    /// Device Mesh listener (`0` when not currently serving).
    pub fn bound_mesh_tls_port(&self) -> u16 {
        self.bound_mesh_tls_port
            .load(std::sync::atomic::Ordering::Acquire)
    }

    /// Return the active `https://<host>:<bound_mesh_tls_port>` base URL when the dedicated
    /// `tokio-rustls` pinned-HTTPS Device Mesh listener is bound (`bound_mesh_tls_port > 0`).
    pub fn mesh_tls_endpoint(&self) -> Option<String> {
        let port = self.bound_mesh_tls_port();
        if port == 0 {
            return None;
        }
        if let Some(active) = self.mesh_hub.active_tls_endpoint() {
            return Some(active);
        }
        let fallback_ip = self
            .mesh_tls_bind_addr
            .map(|a| a.ip())
            .unwrap_or(std::net::IpAddr::V4(std::net::Ipv4Addr::LOCALHOST));
        Some(format_mesh_https_ip_endpoint(fallback_ip, port))
    }

    /// Persist `<project_root>/.selfware/mesh_hub_identity.json` and
    /// `<project_root>/.selfware/mesh_lan_tls_identity.json` (`0600`, `O_NOFOLLOW`, `nlink == 1`),
    /// enable LAN mesh when `advertise_host` is a private-LAN IP/host, and return the QR-ready
    /// [`device_mesh::MeshBootstrap`] embedding `&tls_fp=<64-hex>` (`MC1`).
    pub fn enable_persisted_mesh_tls_pairing(
        &self,
        advertise_host: Option<&str>,
    ) -> Result<device_mesh::MeshBootstrap> {
        let tls_port = match self.bound_mesh_tls_port() {
            0 => self
                .mesh_tls_bind_addr
                .map(|a| a.port())
                .filter(|&p| p > 0)
                .ok_or_else(|| {
                    anyhow::anyhow!(
                        "EvolveServer pinned HTTPS mesh listener is not bound yet (bound_mesh_tls_port == 0)"
                    )
                })?,
            bound => bound,
        };

        let (https_ep, san_ips, enable_lan) = match advertise_host
            .map(str::trim)
            .filter(|s| !s.is_empty())
        {
            Some(raw_host) => {
                if raw_host.contains('/')
                    || raw_host.contains('\\')
                    || raw_host.contains('?')
                    || raw_host.contains('#')
                    || raw_host.contains('@')
                    || raw_host
                        .chars()
                        .any(|c| c.is_whitespace() || c.is_control())
                {
                    anyhow::bail!(
                        "advertise_host '{raw_host}' must be a bare IP literal or sovereign LAN hostname without path, backslash, query, or userinfo"
                    );
                }
                let unbracketed = raw_host.trim_matches(|c| c == '[' || c == ']');
                if let Ok(ip) = unbracketed.parse::<std::net::IpAddr>() {
                    if !device_mesh::is_allowed_mesh_peer_ip(ip) {
                        anyhow::bail!(
                            "advertise_host IP '{ip}' is outside sovereign loopback/RFC1918/Tailscale-CGNAT/ULA mesh boundary"
                        );
                    }
                    let is_lan = !device_mesh::is_loopback_peer_ip(ip);
                    (
                        format_mesh_https_ip_endpoint(ip, tls_port),
                        vec![ip],
                        is_lan,
                    )
                } else {
                    let raw_candidate = format!("https://{raw_host}:{tls_port}");
                    let canonical = device_mesh::validate_and_canonicalize_sovereign_mesh_endpoint(
                        &raw_candidate,
                    )
                    .map_err(|e| anyhow::anyhow!("invalid advertise_host '{raw_host}': {e}"))?;
                    let parsed = url::Url::parse(&canonical)
                        .map_err(|e| anyhow::anyhow!("invalid advertise_host '{raw_host}': {e}"))?;
                    if parsed.port() != Some(tls_port) || parsed.path() != "/" {
                        anyhow::bail!(
                            "advertise_host '{raw_host}' must not embed an overriding port or path"
                        );
                    }
                    let tier =
                        crate::boot::endpoint_scout::classify_endpoint_privacy_tier(&canonical);
                    match tier {
                        crate::boot::endpoint_scout::PrivacyTier::SovereignLoopback => {
                            (canonical, Vec::new(), false)
                        }
                        crate::boot::endpoint_scout::PrivacyTier::PrivateLanCompute => {
                            let resolved_ips =
                                if !crate::boot::offline_fallback::is_process_offline_mode() {
                                    use std::net::ToSocketAddrs;
                                    (raw_host, tls_port)
                                        .to_socket_addrs()
                                        .map(|addrs| {
                                            let mut out = Vec::new();
                                            for sa in addrs {
                                                let ip = sa.ip();
                                                if !ip.is_unspecified()
                                                    && device_mesh::is_allowed_mesh_peer_ip(ip)
                                                    && !out.contains(&ip)
                                                {
                                                    out.push(ip);
                                                }
                                            }
                                            out
                                        })
                                        .unwrap_or_default()
                                } else {
                                    Vec::new()
                                };
                            (canonical, resolved_ips, true)
                        }
                        other => {
                            anyhow::bail!(
                                "advertise_host '{raw_host}' classified as non-sovereign tier {other:?}; refusing cloud/public mesh pairing URI"
                            );
                        }
                    }
                }
            }
            None => {
                let ep = self
                    .mesh_tls_endpoint()
                    .unwrap_or_else(|| format!("https://127.0.0.1:{tls_port}"));
                let ips = device_mesh::parse_endpoint_san_ips(&ep);
                let is_lan = ips.iter().any(|&ip| {
                    !device_mesh::is_loopback_peer_ip(ip)
                        && device_mesh::is_allowed_mesh_peer_ip(ip)
                });
                (ep, ips, is_lan)
            }
        };

        let is_running = self.bound_mesh_tls_port() > 0;
        if is_running {
            // Verify listener reachability BEFORE mutating `lan_mesh_enabled` or disk state (`P3-1`).
            self.mesh_hub
                .expand_and_hot_swap_live_lan_tls_identity(&https_ep, &san_ips, enable_lan)
                .map_err(|e| {
                    anyhow::anyhow!("failed hot-swapping live sovereign mesh LAN TLS identity: {e}")
                })?;
            if enable_lan {
                self.set_lan_mesh_enabled(true);
            }
        } else {
            if enable_lan {
                self.set_lan_mesh_enabled(true);
            }
            self.mesh_hub.persist_identity_to_workspace().map_err(|e| {
                anyhow::anyhow!("failed persisting sovereign mesh hub identity: {e}")
            })?;
            let mut combined_sans = self.mesh_tls_san_ips.clone();
            for ip in san_ips {
                if !combined_sans.contains(&ip) {
                    combined_sans.push(ip);
                }
            }
            let _tls_identity = self
                .mesh_hub
                .load_or_create_pinned_lan_tls_identity(&combined_sans)
                .map_err(|e| {
                    anyhow::anyhow!("failed persisting sovereign mesh LAN TLS identity: {e}")
                })?;
        }

        self.mesh_hub
            .try_bootstrap_for_endpoint(&https_ep)
            .map_err(|e| anyhow::anyhow!("failed building sovereign mesh TLS bootstrap: {e}"))
    }

    fn resolve_mesh_tls_bind_addr(&self, http_port: u16) -> Result<(std::net::SocketAddr, bool)> {
        #[cfg(test)]
        let raw_env_res = if crate::test_support::state_lock_held_by_other_caller() {
            Err(std::env::VarError::NotPresent)
        } else {
            std::env::var("SELFWARE_MESH_TLS_ADDR")
        };
        #[cfg(not(test))]
        let raw_env_res = std::env::var("SELFWARE_MESH_TLS_ADDR");
        let (addr, explicit_target) = if let Some(explicit) = self.mesh_tls_bind_addr {
            (explicit, true)
        } else if let Ok(raw_env) = raw_env_res {
            let trimmed = raw_env.trim();
            if trimmed.is_empty() {
                let default_port = if http_port != 0 {
                    DEFAULT_MESH_TLS_PORT
                } else {
                    0
                };
                (
                    std::net::SocketAddr::from(([127, 0, 0, 1], default_port)),
                    false,
                )
            } else {
                let parsed = trimmed.parse::<std::net::SocketAddr>().map_err(|e| {
                    anyhow::anyhow!(
                        "invalid SELFWARE_MESH_TLS_ADDR '{trimmed}' (expected <ip>:<port>): {e}"
                    )
                })?;
                if parsed.port() == 0 {
                    anyhow::bail!(
                        "invalid SELFWARE_MESH_TLS_ADDR '{trimmed}': port :0 is not permitted in SELFWARE_MESH_TLS_ADDR (expected explicit non-zero port 1..=65535)"
                    );
                }
                (parsed, true)
            }
        } else {
            let default_port = if http_port != 0 {
                DEFAULT_MESH_TLS_PORT
            } else {
                0
            };
            (
                std::net::SocketAddr::from(([127, 0, 0, 1], default_port)),
                false,
            )
        };

        let ip = addr.ip();
        if ip.is_unspecified() {
            if !self.mesh_hub.is_lan_mesh_enabled() {
                anyhow::bail!(
                    "refusing wildcard mesh TLS bind address '{addr}' while LAN mesh is disabled"
                );
            }
        } else if device_mesh::is_loopback_peer_ip(ip) {
            // Loopback unicast is always permitted.
        } else if device_mesh::is_allowed_mesh_peer_ip(ip) {
            if !self.mesh_hub.is_lan_mesh_enabled() {
                anyhow::bail!(
                    "refusing non-loopback LAN mesh TLS bind address '{addr}' while LAN mesh is disabled"
                );
            }
        } else {
            anyhow::bail!(
                "mesh TLS bind IP '{ip}' is outside sovereign loopback/RFC1918/Tailscale-CGNAT/ULA boundary"
            );
        }

        Ok((addr, explicit_target))
    }

    /// The apply-run registry. Exposed so tests can stage runs directly
    /// (spawning the agent subprocess is not test-viable); production callers
    /// go through the HTTP endpoints.
    #[cfg(feature = "self-improvement")]
    pub fn apply_registry(&self) -> super::ApplyRegistry {
        self.apply_runs.clone()
    }

    fn refresh_concept_index_sync(&self) {
        let src_root = self.project_root.join("src");
        let stamp_opt = compute_src_freshness_stamp(&src_root).ok();
        let had_usable = self
            .concept_index_meta
            .read()
            .map(|m| m.has_usable_index)
            .unwrap_or(false);
        self.concept_index_build_count
            .fetch_add(1, std::sync::atomic::Ordering::SeqCst);
        match build_verified_concept_index(&src_root) {
            Ok(fresh_index) => {
                let idx_arc = Arc::new(fresh_index);
                let resolved_stamp =
                    stamp_opt.or_else(|| compute_src_freshness_stamp(&src_root).ok());
                let cached_snap = resolved_stamp.map(|stamp| CachedXraySnapshot {
                    index: Arc::clone(&idx_arc),
                    stamp,
                    cached_at: tokio::time::Instant::now(),
                    ttl: self.xray_cache_ttl,
                });
                if let Ok(mut idx_guard) = self.concept_index.write() {
                    *idx_guard = idx_arc;
                }
                if let Ok(mut cache_guard) = self.xray_cache.write() {
                    *cache_guard = cached_snap;
                }
                if let Ok(mut meta_guard) = self.concept_index_meta.write() {
                    meta_guard.stamp = resolved_stamp;
                    meta_guard.has_usable_index = true;
                }
            }
            Err(err) => {
                if let Ok(mut cache_guard) = self.xray_cache.write() {
                    *cache_guard = None;
                }
                if had_usable {
                    tracing::warn!(
                        error = %err,
                        src_root = %src_root.display(),
                        "ConceptIndex refresh failed during graph refresh; preserving prior valid ConceptIndex"
                    );
                    if let Ok(mut meta_guard) = self.concept_index_meta.write() {
                        meta_guard.stamp = None;
                    }
                } else {
                    tracing::warn!(
                        error = %err,
                        src_root = %src_root.display(),
                        "ConceptIndex refresh failed with no prior valid cache; recording failed_walk"
                    );
                    if let Ok(mut idx_guard) = self.concept_index.write() {
                        *idx_guard = Arc::new(super::ConceptIndex::failed_walk());
                    }
                    if let Ok(mut meta_guard) = self.concept_index_meta.write() {
                        meta_guard.stamp = None;
                        meta_guard.has_usable_index = false;
                    }
                }
            }
        }
    }

    async fn ensure_fresh_concept_index(&self) -> ApiResult<Arc<super::ConceptIndex>> {
        let src_root = self.project_root.join("src");
        let fast_src = src_root.clone();
        let fast_stamp =
            tokio::task::spawn_blocking(move || compute_src_freshness_stamp(&fast_src))
                .await
                .map_err(join_error)?;
        if let Ok(stamp) = fast_stamp {
            if let Ok(cache_guard) = self.xray_cache.read() {
                if let Some(ref snap) = *cache_guard {
                    if snap.is_within_ttl() && snap.stamp == stamp {
                        return Ok(Arc::clone(&snap.index));
                    }
                }
            }
        }

        let _refresh_guard = self.concept_index_refresh_lock.lock().await;
        let refresh_server = self.clone();
        tokio::task::spawn_blocking(move || {
            let had_usable = refresh_server
                .concept_index_meta
                .read()
                .map(|m| m.has_usable_index)
                .unwrap_or(false);
            let rechecked_stamp = compute_src_freshness_stamp(&src_root).ok();
            if let Some(stamp) = rechecked_stamp {
                if let Ok(cache_guard) = refresh_server.xray_cache.read() {
                    if let Some(ref snap) = *cache_guard {
                        if snap.is_within_ttl() && snap.stamp == stamp {
                            return Ok(Arc::clone(&snap.index));
                        }
                    }
                }
            }
            refresh_server
                .concept_index_build_count
                .fetch_add(1, std::sync::atomic::Ordering::SeqCst);
            match build_verified_concept_index(&src_root) {
                Ok(fresh_index) => {
                    let idx_arc = Arc::new(fresh_index);
                    let resolved_stamp =
                        rechecked_stamp.or_else(|| compute_src_freshness_stamp(&src_root).ok());
                    if let Ok(mut idx_guard) = refresh_server.concept_index.write() {
                        *idx_guard = Arc::clone(&idx_arc);
                    }
                    let next_cached = resolved_stamp.map(|stamp| CachedXraySnapshot {
                        index: Arc::clone(&idx_arc),
                        stamp,
                        cached_at: tokio::time::Instant::now(),
                        ttl: refresh_server.xray_cache_ttl,
                    });
                    if let Ok(mut cache_guard) = refresh_server.xray_cache.write() {
                        *cache_guard = next_cached;
                    }
                    if let Ok(mut meta_guard) = refresh_server.concept_index_meta.write() {
                        meta_guard.stamp = resolved_stamp;
                        meta_guard.has_usable_index = true;
                    }
                    Ok(idx_arc)
                }
                Err(err) => {
                    if let Ok(mut cache_guard) = refresh_server.xray_cache.write() {
                        *cache_guard = None;
                    }
                    if had_usable {
                        tracing::warn!(
                            error = %err,
                            src_root = %src_root.display(),
                            "ConceptIndex refresh failed; preserving prior valid ConceptIndex"
                        );
                        if let Ok(mut meta_guard) = refresh_server.concept_index_meta.write() {
                            meta_guard.stamp = None;
                        }
                        refresh_server
                            .concept_index
                            .read()
                            .map(|g| Arc::clone(&*g))
                            .map_err(|_| {
                                internal_error(anyhow::anyhow!("concept index lock poisoned"))
                            })
                    } else {
                        tracing::warn!(
                            error = %err,
                            src_root = %src_root.display(),
                            "ConceptIndex refresh failed with no prior valid cache; recording failed_walk"
                        );
                        let failed = Arc::new(super::ConceptIndex::failed_walk());
                        if let Ok(mut idx_guard) = refresh_server.concept_index.write() {
                            *idx_guard = Arc::clone(&failed);
                        }
                        if let Ok(mut meta_guard) = refresh_server.concept_index_meta.write() {
                            meta_guard.stamp = None;
                            meta_guard.has_usable_index = false;
                        }
                        Ok(failed)
                    }
                }
            }
        })
        .await
        .map_err(join_error)?
    }

    pub async fn graph_json(&self) -> Result<String> {
        Ok(serde_json::to_string_pretty(&self.graph_snapshot()?)?)
    }

    pub fn save_graph(&self) -> Result<()> {
        if let Some(ontology) = &self.ontology {
            ontology.save(&self.graph_snapshot()?)?;
        }
        Ok(())
    }

    pub fn router(&self) -> Router {
        let router = Router::new()
            .merge(speech::routes())
            .merge(friction::routes())
            .merge(phi_activity::routes())
            .merge(engine_panel::routes())
            .merge(phi_panel::routes())
            .merge(device_mesh::routes(Arc::clone(&self.mesh_hub)))
            .route("/api/workspace", get(workspace_handler))
            .route("/api/graph", get(graph_handler))
            .route("/api/context", get(context_handler))
            .route("/api/context/mode", post(context_mode_handler))
            .route("/api/context/custom", post(context_custom_handler))
            .route("/api/context/sizes", get(context_sizes_handler))
            .route("/api/context/select", get(context_select_handler))
            .route(
                "/api/context/select/symbols",
                get(context_select_symbols_handler),
            )
            .route("/api/context/map", get(context_map_handler))
            .route("/api/context/expand", get(context_expand_handler))
            .route("/api/context/trust", get(context_trust_handler))
            .route("/api/context/reduce", get(context_reduce_handler))
            .route("/api/context/dedup", get(context_dedup_handler))
            .route("/api/structure", get(structure_handler))
            .route(
                "/api/analysis/duplicate-functions",
                get(duplicate_fns_handler),
            )
            .route("/api/analysis/dead-code", get(dead_code_handler))
            .route("/api/graph/findings", get(graph_findings_handler))
            .route("/api/graph/clustered", get(graph_clustered_handler))
            .route("/api/persona", get(persona_handler))
            .route("/api/xray", get(xray_handler))
            .route("/api/xray/hubs", get(xray_hubs_handler))
            .route("/api/actions", get(actions_handler))
            .route(
                "/api/actions/deletion/preview",
                post(deletion_preview_handler),
            )
            .route("/api/gates", get(gates_handler))
            .route("/api/ontology/validate", get(ontology_validate_handler))
            .route("/api/ide/files", get(ide_files_handler))
            .route("/api/ide/read", get(ide_read_handler))
            .route("/api/ide/document", get(ide_document_handler))
            .route("/api/ide/ast", get(ide_ast_handler))
            .route("/api/ide/summary", get(ide_summary_handler))
            .route("/api/ide/write", post(ide_write_handler))
            .route("/api/analysis/run", post(analysis_run_handler))
            .route("/api/readiness", get(readiness_handler))
            .route("/api/ide/recommendations", get(recommendations_handler))
            .route(
                "/api/assistant/evidence/preview",
                post(assistant_evidence_preview_handler),
            )
            .route("/api/assistant/review", post(assistant_review_handler))
            .route(
                "/api/assistant/review/status",
                get(assistant_review_status_handler),
            )
            .route("/api/assistant/task", post(assistant_task_handler))
            .route(
                "/api/assistant/orientation",
                get(assistant_orientation_handler),
            )
            .route("/api/graph/logical", get(graph_logical_handler))
            .route("/api/evolve/presets", get(evolve_presets_handler))
            .route("/api/graph/modules", get(graph_modules_handler))
            .route("/api/evolve/pairs", get(evolve_pairs_handler))
            .route(
                "/api/evolve/pairs/suggest",
                post(evolve_pair_suggest_handler),
            )
            .route("/api/git/status", get(git_status_handler))
            .route("/api/git/branch", post(git_branch_handler))
            .route("/api/expansion/index", get(expansion_index_handler))
            .route(
                "/api/expansion/:component",
                get(expansion_component_handler),
            )
            .route(
                "/api/expansion/:component/:example_id",
                get(expansion_example_handler),
            );
        // Apply endpoints exist only with the self-improvement feature: apply
        // staging rides on shadow worktrees from `evolution::ast_tools`, so
        // without the feature the routes (and the whole apply module) are
        // compiled out and no-default-features builds stay green.
        #[cfg(feature = "self-improvement")]
        let router = router
            .route("/api/actions/apply", post(apply_action_handler))
            .route("/api/actions/apply/commit", post(apply_commit_handler))
            .route("/api/actions/apply/status", get(apply_status_handler));
        let router = match std::env::var_os(DEV_WEB_DIR_ENV) {
            Some(web_dir) => with_web_fallback(router, Path::new(&web_dir)),
            None => router.fallback(embedded_web),
        };
        let state = Arc::new(self.clone());
        let mut router = router
            .with_state(Arc::clone(&state))
            .layer(middleware::from_fn_with_state(state, security_headers));
        if self.mesh_hub.is_lan_mesh_enabled() {
            router = router.layer(middleware::from_fn(
                device_mesh::enforce_lan_surface_isolation,
            ));
        }
        router
    }

    pub async fn start(&self, port: u16) -> Result<()> {
        // Graceful shutdown: `main` owns the SIGINT/SIGTERM handlers and flips
        // the process-global shutdown latch (`crate::shutdown_requested`); a
        // direct Ctrl-C covers embeddings that run the server without `main`.
        // Without this, the server served until `main`'s grace timer expired
        // and force-exited the process with code 1 — every "graceful" Evolve
        // shutdown was a forced exit 1.
        self.start_with_shutdown(port, async {
            tokio::select! {
                _ = crate::shutdown_requested() => {}
                _ = tokio::signal::ctrl_c() => {}
            }
        })
        .await
    }

    /// Serve until `shutdown` resolves, then return `Ok(())` so the caller
    /// exits 0. Split from `start` so tests can drive the shutdown branch
    /// without touching process-global signals or the shutdown latch.
    pub async fn start_with_shutdown(
        &self,
        port: u16,
        shutdown: impl std::future::Future<Output = ()> + Send + 'static,
    ) -> Result<()> {
        let (mesh_bind_addr, explicit_mesh_bind) = self.resolve_mesh_tls_bind_addr(port)?;
        let startup_guard = self
            .mesh_hub
            .acquire_server_startup_guard()
            .await
            .map_err(|e| {
                anyhow::anyhow!("failed acquiring sovereign mesh workspace startup lock: {e}")
            })?;
        self.mesh_hub
            .reap_stale_or_reject_live_active_listener_on_startup()
            .map_err(|e| anyhow::anyhow!("{e}"))?;
        let address = format!("127.0.0.1:{port}");
        let listener = TcpListener::bind(&address).await?;
        let mut fell_back_from_busy_default_mesh_port = false;
        let mesh_tls_listener = match TcpListener::bind(mesh_bind_addr).await {
            Ok(bound_listener) => bound_listener,
            Err(err)
                if !explicit_mesh_bind
                    && err.kind() == std::io::ErrorKind::AddrInUse
                    && mesh_bind_addr.port() != 0 =>
            {
                let fallback_addr = std::net::SocketAddr::new(mesh_bind_addr.ip(), 0);
                let bound_fallback = TcpListener::bind(fallback_addr).await?;
                fell_back_from_busy_default_mesh_port = true;
                bound_fallback
            }
            Err(err) => return Err(err.into()),
        };
        let mesh_local_addr = mesh_tls_listener.local_addr()?;
        let mesh_tls_bound = mesh_local_addr.port();
        let mut san_ips = self.mesh_tls_san_ips.clone();
        for loop_ip in [
            std::net::IpAddr::V4(std::net::Ipv4Addr::LOCALHOST),
            std::net::IpAddr::V6(std::net::Ipv6Addr::LOCALHOST),
        ] {
            if !san_ips.contains(&loop_ip) {
                san_ips.push(loop_ip);
            }
        }
        for lan_ip in device_mesh::DeviceMeshHub::discover_local_sovereign_lan_san_ips() {
            if !san_ips.contains(&lan_ip) {
                san_ips.push(lan_ip);
            }
        }
        if !mesh_local_addr.ip().is_unspecified() && !san_ips.contains(&mesh_local_addr.ip()) {
            san_ips.push(mesh_local_addr.ip());
        }
        self.mesh_hub
            .persist_identity_to_workspace()
            .map_err(|e| anyhow::anyhow!("failed persisting sovereign mesh hub identity: {e}"))?;
        let tls_identity = self
            .mesh_hub
            .load_or_create_pinned_lan_tls_identity(&san_ips)
            .map_err(|e| {
                anyhow::anyhow!("failed initializing mesh pinned LAN TLS identity: {e}")
            })?;
        let _ = self
            .mesh_hub
            .install_live_pinned_lan_tls_acceptor(mesh_local_addr, &tls_identity)
            .map_err(|e| anyhow::anyhow!("failed building mesh pinned LAN TLS acceptor: {e}"))?;
        let mesh_https_url = format_mesh_https_ip_endpoint(mesh_local_addr.ip(), mesh_tls_bound);

        // The bound port is this session's for as long as it serves; listed
        // by `selfware resources`, released once the listener is dropped.
        let registry = crate::resources::ResourceRegistry::global();
        let bound = listener.local_addr().map(|a| a.port()).unwrap_or(port);
        self.bound_port
            .store(bound, std::sync::atomic::Ordering::Release);
        println!("Evolve workspace listening on http://127.0.0.1:{bound}");
        println!(
            "Evolve Sovereign Device Mesh TLS listening on {} (tls_fp={})",
            mesh_https_url, tls_identity.cert_sha256_hex
        );
        if std::io::IsTerminal::is_terminal(&std::io::stdout()) {
            println!(
                "Evolve authenticated panel URL: http://127.0.0.1:{bound}/panel?token={}",
                self.session_token()
            );
        } else {
            tracing::info!(
                panel_url = %format!("http://127.0.0.1:{bound}/panel?token=[REDACTED]"),
                "Evolve workspace ready (bootstrap token redacted outside interactive terminal)"
            );
        }
        let entry = match registry.register_owned(
            crate::resources::NewResource::new(
                crate::resources::ResourceKind::Port,
                crate::resources::ResourceHandle::Port { port: bound },
                format!("evolve workspace http://127.0.0.1:{bound}"),
            )
            .keep(true),
            crate::resources::context::session_owner(),
            None,
        ) {
            Ok(id) => Some(id),
            Err(err) => {
                tracing::warn!(error = %err, "Failed to persist evolve workspace port resource");
                None
            }
        };

        let mesh_tls_entry = match registry.register_owned(
            crate::resources::NewResource::new(
                crate::resources::ResourceKind::Port,
                crate::resources::ResourceHandle::Port {
                    port: mesh_tls_bound,
                },
                format!("evolve mesh {mesh_https_url}"),
            )
            .keep(true),
            crate::resources::context::session_owner(),
            None,
        ) {
            Ok(id) => Some(id),
            Err(err) => {
                tracing::warn!(error = %err, "Failed to persist evolve mesh TLS port resource");
                None
            }
        };
        self.mesh_hub
            .set_active_tls_endpoint(Some(mesh_https_url.clone()));
        let mesh_hub_runner = Arc::clone(&self.mesh_hub);
        let mesh_tls_runner_id = tls_identity.clone();
        enum MeshTlsRunnerHandle {
            TokioTask(tokio::task::JoinHandle<()>),
            DedicatedThread {
                stop_tx: tokio::sync::oneshot::Sender<()>,
                join: std::thread::JoinHandle<()>,
            },
        }
        let mesh_tls_runner = if tokio::runtime::Handle::current().runtime_flavor()
            == tokio::runtime::RuntimeFlavor::CurrentThread
        {
            let std_mesh_listener = mesh_tls_listener.into_std()?;
            std_mesh_listener.set_nonblocking(true)?;
            let (stop_tx, mut stop_rx) = tokio::sync::oneshot::channel::<()>();
            let (ready_tx, ready_rx) =
                tokio::sync::oneshot::channel::<std::result::Result<(), String>>();
            let join = std::thread::Builder::new()
                .name("selfware-mesh-tls".to_string())
                .spawn(move || {
                    let rt = match tokio::runtime::Builder::new_multi_thread()
                        .worker_threads(2)
                        .enable_all()
                        .build()
                    {
                        Ok(rt) => rt,
                        Err(e) => {
                            let _ = ready_tx.send(Err(format!(
                                "failed building dedicated mesh TLS tokio runtime: {e}"
                            )));
                            return;
                        }
                    };
                    rt.block_on(async move {
                        let async_listener = match tokio::net::TcpListener::from_std(std_mesh_listener)
                        {
                            Ok(l) => {
                                let _ = ready_tx.send(Ok(()));
                                l
                            }
                            Err(e) => {
                                let _ = ready_tx.send(Err(format!(
                                    "failed registering mesh TLS listener on dedicated runtime: {e}"
                                )));
                                return;
                            }
                        };
                        tokio::select! {
                            res = mesh_hub_runner.serve_pinned_https_on_listener(
                                async_listener,
                                &mesh_tls_runner_id,
                            ) => {
                                if let Err(err) = res {
                                    tracing::warn!(error = %err, "Evolve mesh pinned HTTPS listener terminated");
                                }
                            }
                            _ = &mut stop_rx => {}
                        }
                    });
                    rt.shutdown_timeout(std::time::Duration::from_millis(250));
                })
                .map_err(|e| anyhow::anyhow!("failed spawning mesh TLS listener thread: {e}"))?;
            match ready_rx.await {
                Ok(Ok(())) => {}
                Ok(Err(msg)) => {
                    let _ = join.join();
                    self.mesh_hub.clear_live_pinned_lan_tls_acceptor();
                    self.mesh_hub.set_active_tls_endpoint(None);
                    anyhow::bail!("{msg}");
                }
                Err(_) => {
                    let _ = join.join();
                    self.mesh_hub.clear_live_pinned_lan_tls_acceptor();
                    self.mesh_hub.set_active_tls_endpoint(None);
                    anyhow::bail!("dedicated mesh TLS listener thread exited before ready");
                }
            }
            MeshTlsRunnerHandle::DedicatedThread { stop_tx, join }
        } else {
            let task = tokio::spawn(async move {
                if let Err(err) = mesh_hub_runner
                    .serve_pinned_https_on_listener(mesh_tls_listener, &mesh_tls_runner_id)
                    .await
                {
                    tracing::warn!(error = %err, "Evolve mesh pinned HTTPS listener terminated");
                }
            });
            MeshTlsRunnerHandle::TokioTask(task)
        };
        if let Err(err) = self
            .mesh_hub
            .write_active_tls_listener_record(&mesh_https_url, &tls_identity)
        {
            match mesh_tls_runner {
                MeshTlsRunnerHandle::TokioTask(mesh_tls_task) => {
                    mesh_tls_task.abort();
                    let _ = mesh_tls_task.await;
                }
                MeshTlsRunnerHandle::DedicatedThread { stop_tx, join } => {
                    let _ = stop_tx.send(());
                    let _ = tokio::task::spawn_blocking(move || {
                        let _ = join.join();
                    })
                    .await;
                }
            }
            self.mesh_hub.clear_live_pinned_lan_tls_acceptor();
            self.mesh_hub.set_active_tls_endpoint(None);
            if let Some(mesh_entry) = &mesh_tls_entry {
                registry.release(mesh_entry, "mesh TLS listener record write failed");
            }
            if let Some(entry) = &entry {
                registry.release(entry, "listener closed");
            }
            anyhow::bail!("failed writing sovereign mesh active TLS listener record: {err}");
        }
        if fell_back_from_busy_default_mesh_port {
            tracing::warn!(
                default_mesh_bind_addr = %mesh_bind_addr,
                fallback_mesh_https_url = %mesh_https_url,
                active_listener_record = ".selfware/mesh_active_listener.json",
                "Default Sovereign Device Mesh TLS port was occupied; bound fallback HTTPS port and recorded it in .selfware/mesh_active_listener.json"
            );
            eprintln!(
                "Warning: default Sovereign Device Mesh TLS port {mesh_bind_addr} was occupied; bound fallback {mesh_https_url} and recorded it in .selfware/mesh_active_listener.json"
            );
        }
        self.bound_mesh_tls_port
            .store(mesh_tls_bound, std::sync::atomic::Ordering::Release);
        drop(startup_guard);

        let served = axum::serve(
            listener,
            self.router()
                .into_make_service_with_connect_info::<std::net::SocketAddr>(),
        )
        .with_graceful_shutdown(shutdown)
        .await;

        match mesh_tls_runner {
            MeshTlsRunnerHandle::TokioTask(mesh_tls_task) => {
                mesh_tls_task.abort();
                let _ = mesh_tls_task.await;
            }
            MeshTlsRunnerHandle::DedicatedThread { stop_tx, join } => {
                let _ = stop_tx.send(());
                let _ = tokio::task::spawn_blocking(move || {
                    let _ = join.join();
                })
                .await;
            }
        }
        let active_ep_on_shutdown = self
            .mesh_hub
            .active_tls_endpoint()
            .unwrap_or_else(|| mesh_https_url.clone());
        if let Err(err) = self
            .mesh_hub
            .clear_active_tls_listener_record(&active_ep_on_shutdown)
        {
            tracing::warn!(
                error = %err,
                "Failed clearing sovereign mesh active TLS listener record on shutdown"
            );
        }
        if active_ep_on_shutdown != mesh_https_url {
            let _ = self
                .mesh_hub
                .clear_active_tls_listener_record(&mesh_https_url);
        }
        self.mesh_hub.clear_live_pinned_lan_tls_acceptor();
        self.mesh_hub.set_active_tls_endpoint(None);
        self.bound_mesh_tls_port
            .store(0, std::sync::atomic::Ordering::Release);
        if let Some(mesh_entry) = &mesh_tls_entry {
            registry.release(mesh_entry, "mesh TLS listener closed");
        }
        // `serve` consumed and dropped the listener: the port is closed.
        if let Some(entry) = &entry {
            registry.release(entry, "listener closed");
        }
        served?;
        Ok(())
    }

    fn graph_snapshot(&self) -> Result<Graph> {
        self.graph
            .read()
            .map(|graph| graph.clone())
            .map_err(|_| anyhow::anyhow!("graph lock poisoned"))
    }

    fn context_summary(&self) -> Result<super::ContextSummary> {
        self.composer
            .read()
            .map(|composer| composer.summary())
            .map_err(|_| anyhow::anyhow!("context lock poisoned"))
    }

    fn requested_mode(&self) -> Result<RequestedMode> {
        self.requested_mode
            .read()
            .map(|requested| requested.clone())
            .map_err(|_| anyhow::anyhow!("context lock poisoned"))
    }

    /// Record the latest auto-fit outcome (`None` for a pinned tier) so the
    /// workspace UI can render the budget bar.
    fn record_fit(&self, outcome: Option<FitOutcome>) -> Result<()> {
        *self
            .last_fit
            .write()
            .map_err(|_| anyhow::anyhow!("context lock poisoned"))? = outcome;
        Ok(())
    }

    fn last_fit(&self) -> Result<Option<FitOutcome>> {
        self.last_fit
            .read()
            .map(|fit| fit.clone())
            .map_err(|_| anyhow::anyhow!("context lock poisoned"))
    }

    /// Clone of the cached ContextEnvelope (`None` until the first rebuild).
    fn cached_envelope(&self) -> Result<Option<ContextEnvelope>> {
        self.envelope
            .read()
            .map(|envelope| envelope.clone())
            .map_err(|_| anyhow::anyhow!("context lock poisoned"))
    }

    /// Rebuild the cached ContextEnvelope for the composer's current mode and
    /// included set. Returns the fresh envelope (also stored on the server).
    fn rebuild_envelope(&self) -> Result<ContextEnvelope> {
        let graph = self.graph_snapshot()?;
        let revision = graph_revision(&graph)?;
        let (mode, included) = {
            let composer = self
                .composer
                .read()
                .map_err(|_| anyhow::anyhow!("context lock poisoned"))?;
            (composer.mode().clone(), composer.included_nodes())
        };
        let root = self.project_root.as_ref().clone();
        let read_root = root.clone();
        let envelope =
            build_envelope_with_root(&graph, &mode, &included, &revision, &root, move |rel| {
                read_envelope_source_under_root(&read_root, rel)
            });
        *self
            .envelope
            .write()
            .map_err(|_| anyhow::anyhow!("context lock poisoned"))? = Some(envelope.clone());
        Ok(envelope)
    }

    fn refresh_graph(&self) -> Result<String> {
        let derived = GraphBuilder::new(self.project_root.join("src")).scan_src()?;
        let existing = self.graph_snapshot()?;
        let refreshed = merge_derived_with_ontology(derived, existing);
        let revision = graph_revision(&refreshed)?;

        *self
            .graph
            .write()
            .map_err(|_| anyhow::anyhow!("graph lock poisoned"))? = refreshed.clone();
        self.invalidate_concept_index_cache();
        self.refresh_concept_index_sync();
        let mut requested = self.requested_mode()?;
        let mut current = self
            .composer
            .write()
            .map_err(|_| anyhow::anyhow!("context lock poisoned"))?;
        // A hand-picked custom selection must survive refreshes (the composer
        // is rebuilt from scratch on every save): carry it over before the
        // composer is replaced.
        let custom_selection = if matches!(requested, RequestedMode::Fixed(ContextMode::Custom)) {
            Some(current.included_nodes())
        } else {
            None
        };
        let mut composer =
            ContextComposer::with_root(refreshed.clone(), self.project_root.as_ref());
        let (mode, mut outcome) =
            fit_mode(&requested, &refreshed, &self.project_root, &self.fit_budget);
        if let Some(ids) = custom_selection {
            composer.set_custom(ids);
        } else {
            composer.set_mode(mode);
        }
        if matches!(requested, RequestedMode::Fixed(_)) {
            let root = self.project_root.as_ref().clone();
            let read_root = root.clone();
            let candidate = build_envelope_with_root(
                &refreshed,
                composer.mode(),
                &composer.included_nodes(),
                &revision,
                &root,
                move |rel| read_envelope_source_under_root(&read_root, rel),
            );
            if let Err(err) = validate_pinned_envelope(&candidate, self.fit_budget.usable()) {
                tracing::warn!(
                    "refresh_graph: pinned context mode '{}' no longer valid ({err:#}); falling back to auto",
                    candidate.mode.name()
                );
                requested = RequestedMode::Auto;
                let (auto_mode, auto_outcome) =
                    fit_mode(&requested, &refreshed, &self.project_root, &self.fit_budget);
                composer =
                    ContextComposer::with_root(refreshed.clone(), self.project_root.as_ref());
                composer.set_mode(auto_mode);
                outcome = auto_outcome;
                *self
                    .requested_mode
                    .write()
                    .map_err(|_| anyhow::anyhow!("context lock poisoned"))? = RequestedMode::Auto;
            }
        }
        *current = composer;
        drop(current);
        self.record_fit(outcome)?;
        self.rebuild_envelope()?;
        self.save_graph()?;
        Ok(revision)
    }
}

fn read_envelope_source_under_root(read_root: &Path, raw_path: &str) -> Option<String> {
    let raw = Path::new(raw_path);
    let rel_path = if raw.is_absolute() {
        raw.strip_prefix(read_root).ok()?
    } else {
        raw
    };
    if rel_path.as_os_str().is_empty()
        || !rel_path
            .components()
            .all(|c| matches!(c, std::path::Component::Normal(_)))
    {
        return None;
    }
    super::graph::read_broad_discovery_utf8(&read_root.join(rel_path)).ok()
}

fn validate_pinned_envelope(envelope: &ContextEnvelope, budget: usize) -> Result<()> {
    if !envelope.is_complete() {
        anyhow::bail!(
            "pinned context mode '{}' has an incomplete envelope (omitted_nodes={}, had_unreadable_nodes={})",
            envelope.mode.name(),
            envelope.omitted_nodes,
            envelope.had_unreadable_nodes
        );
    }
    if envelope.total_tokens > budget {
        anyhow::bail!(
            "pinned context mode '{}' exceeds usable context budget ({} > {} tokens)",
            envelope.mode.name(),
            envelope.total_tokens,
            budget
        );
    }
    Ok(())
}

/// Resolve a requested mode against the current graph. `Auto` measures the
/// tier ladder and logs the decision — a warning when even Map overflows.
/// Returns the resolved mode plus the fit outcome (`Some` for `Auto`, `None`
/// for a pinned tier) so callers can surface the budget in the UI.
fn fit_mode(
    requested: &RequestedMode,
    graph: &Graph,
    root: &Path,
    budget: &FitBudget,
) -> (ContextMode, Option<FitOutcome>) {
    match requested {
        RequestedMode::Fixed(mode) => (mode.clone(), None),
        RequestedMode::Auto => {
            let outcome: FitOutcome = fit_tier(&TierMeasurer::new(graph, root), budget);
            if outcome.fits {
                if outcome.used_fallback {
                    tracing::info!(
                        "auto context tier: {} (projected_with_fallback={} <= {} tokens; used_fallback=true)",
                        outcome.mode.name(),
                        outcome.measured_tokens,
                        outcome.budget_tokens
                    );
                } else {
                    tracing::info!(
                        "auto context tier: {} (measured={} <= {} tokens)",
                        outcome.mode.name(),
                        outcome.measured_tokens,
                        outcome.budget_tokens
                    );
                }
            } else if matches!(outcome.mode, ContextMode::Map)
                && outcome.measured_tokens > outcome.budget_tokens
            {
                tracing::warn!(
                    "auto context tier: selected {} (measured_tokens={}, used_fallback={}, budget_tokens={}); \
                     even map tier exceeds the {}-token budget, relying on the overflow backstop",
                    outcome.mode.name(),
                    outcome.measured_tokens,
                    outcome.used_fallback,
                    outcome.budget_tokens,
                    outcome.budget_tokens
                );
            } else {
                tracing::warn!(
                    "auto context tier: selected {} without verified fit (measured_tokens={}, used_fallback={}, budget_tokens={})",
                    outcome.mode.name(),
                    outcome.measured_tokens,
                    outcome.used_fallback,
                    outcome.budget_tokens
                );
            }
            (outcome.mode.clone(), Some(outcome))
        }
    }
}

/// Budget gate for pinned (non-auto) tiers: build the envelope the candidate
/// selection would produce on a throwaway composer and reject with a typed
/// 422 when it overflows the usable budget. The live composer is untouched,
/// so a rejected pin leaves the server's context state unchanged.
fn reject_over_budget(
    server: &EvolveServer,
    apply: impl FnOnce(&mut ContextComposer),
) -> ApiResult<()> {
    let graph = server.graph_snapshot().map_err(internal_error)?;
    let revision = graph_revision(&graph).map_err(internal_error)?;
    let mut composer = ContextComposer::with_root(graph.clone(), server.project_root.as_ref());
    apply(&mut composer);
    let root = server.project_root.as_ref().clone();
    let read_root = root.clone();
    let candidate = build_envelope_with_root(
        &graph,
        composer.mode(),
        &composer.included_nodes(),
        &revision,
        &root,
        move |rel| read_envelope_source_under_root(&read_root, rel),
    );
    let budget = server.fit_budget.usable();
    if !candidate.is_complete() {
        return Err(unprocessable(json!({
            "error": "context_incomplete",
            "mode": candidate.mode.name(),
            "omitted_nodes": candidate.omitted_nodes,
            "had_unreadable_nodes": candidate.had_unreadable_nodes,
            "measured_tokens": candidate.total_tokens,
            "budget_tokens": budget,
        })));
    }
    if candidate.total_tokens > budget {
        return Err(unprocessable(json!({
            "error": "context_over_budget",
            "mode": candidate.mode.name(),
            "measured_tokens": candidate.total_tokens,
            "budget_tokens": budget,
        })));
    }
    Ok(())
}

async fn workspace_handler(
    headers: HeaderMap,
    State(server): State<Arc<EvolveServer>>,
) -> ApiResult<Json<Value>> {
    let graph = server.graph_snapshot().map_err(internal_error)?;
    let context = server.context_summary().map_err(internal_error)?;
    // Editing and grounded review also work before a project has a Git HEAD.
    // Git metadata is optional here; guarded Git routes still enforce their
    // own repository and exact-HEAD requirements.
    let (git, git_available) = match server.git.status() {
        Ok(status) => (
            json!({
                "available": true,
                "branch": status.branch,
                "head": status.head,
                "dirty": status.dirty,
                "files": status.files
            }),
            true,
        ),
        Err(error) => (
            json!({
                "available": false,
                "branch": null,
                "head": null,
                "dirty": null,
                "files": null,
                "error": {
                    "code": "git_status_unavailable",
                    "detail": format!("{error:#}")
                }
            }),
            false,
        ),
    };
    let revision = graph_revision(&graph).map_err(internal_error)?;
    let workspace_name = server
        .project_root
        .file_name()
        .and_then(|name| name.to_str())
        .unwrap_or("selfware");
    let fit = server.last_fit().map_err(internal_error)?;
    let envelope = server.cached_envelope().map_err(internal_error)?;
    let context_value = context_json(
        &context,
        server.context_length,
        server.fit_budget.usable(),
        &server.requested_mode().map_err(internal_error)?,
        fit.as_ref(),
        envelope.as_ref(),
    )
    .map_err(internal_error)?;
    let mut payload = json!({
        "name": workspace_name,
        "root": server.project_root.to_string_lossy(),
        "model": server.configured_model.as_str(),
        "endpoint_host": server.endpoint_host.as_str(),
        "context_length": server.context_length,
        "graph_revision": revision,
        "graph": { "nodes": graph.nodes.len(), "edges": graph.edges.len() },
        "context": context_value,
        "git": git,
        "capabilities": {
            "checked_writes": true,
            "compiler_diagnostics": true,
            "ast": true,
            "deterministic_structural_summary": true,
            "grounded_review": true,
            "grounded_review_snapshot_binding": true,
            "evidence_preview": true,
            "full_context_inline_test_filter": true,
            "branch_creation": git_available,
            "deletion_preview": true,
            "deletion_execute": false
        }
    });
    if is_workspace_session_authenticated(&headers, &server) {
        if let Some(obj) = payload.as_object_mut() {
            obj.insert("session_token".into(), json!(server.session_token.as_str()));
        }
    }
    Ok(Json(payload))
}

async fn graph_handler(State(server): State<Arc<EvolveServer>>) -> ApiResult<Json<Value>> {
    Ok(Json(
        serde_json::to_value(server.graph_snapshot().map_err(internal_error)?)
            .map_err(internal_error)?,
    ))
}

async fn context_handler(State(server): State<Arc<EvolveServer>>) -> ApiResult<Json<Value>> {
    let summary = server.context_summary().map_err(internal_error)?;
    let fit = server.last_fit().map_err(internal_error)?;
    let envelope = server.cached_envelope().map_err(internal_error)?;
    let requested = server.requested_mode().map_err(internal_error)?;
    let usable_budget = server.fit_budget.usable();
    let mut value = context_json(
        &summary,
        server.context_length,
        usable_budget,
        &requested,
        fit.as_ref(),
        envelope.as_ref(),
    )
    .map_err(internal_error)?;
    // The Map tier's cost is a compiled artifact, not a per-node sum, so the
    // composer reports 0. Report the real measured map size instead.
    if matches!(summary.mode, ContextMode::Map) {
        let graph = server.graph_snapshot().map_err(internal_error)?;
        let root = server.project_root.as_ref().clone();
        let map = tokio::task::spawn_blocking(move || super::build_map(&graph, &root))
            .await
            .map_err(join_error)?;
        let env_complete =
            envelope.as_ref().is_none_or(ContextEnvelope::is_complete) && !map.had_unreadable_nodes;
        let auto_fallback = matches!(
            (&requested, fit.as_ref()),
            (RequestedMode::Auto, Some(f)) if f.used_fallback
        );
        let ceiling = usable_budget.min(server.context_length);
        if let Some(obj) = value.as_object_mut() {
            obj.insert("estimated_tokens".into(), json!(map.map_tokens));
            obj.insert("envelope_complete".into(), json!(env_complete));
            obj.insert(
                "envelope_had_unreadable_nodes".into(),
                json!(
                    envelope
                        .as_ref()
                        .is_some_and(|env| env.had_unreadable_nodes)
                        || map.had_unreadable_nodes
                ),
            );
            obj.insert(
                "fits_context_window".into(),
                json!(
                    !summary.used_fallback
                        && !auto_fallback
                        && env_complete
                        && map.map_tokens <= ceiling
                ),
            );
            obj.insert(
                "overflow_tokens".into(),
                json!(map.map_tokens.saturating_sub(ceiling)),
            );
            if let Some(prod) = obj.get_mut("production").and_then(|p| p.as_object_mut()) {
                prod.insert("tokens".into(), json!(map.map_tokens));
            }
        }
    }
    Ok(Json(value))
}

#[derive(Deserialize)]
struct ContextModeRequest {
    mode: String,
    preset: Option<String>,
}

#[derive(Deserialize)]
struct ContextCustomRequest {
    components: Vec<String>,
}

/// Function-level duplicate/near-duplicate clones across the source tree —
/// the "excess code" that whole-file dedup misses. Read-only.
async fn duplicate_fns_handler(State(server): State<Arc<EvolveServer>>) -> ApiResult<Json<Value>> {
    let root = server.project_root.join("src");
    let pairs = tokio::task::spawn_blocking(move || super::FnDedupAnalyzer::new(root).find())
        .await
        .map_err(join_error)?
        .map_err(internal_error)?;
    let exact = pairs.iter().filter(|p| p.kind == "exact").count();
    Ok(Json(json!({
        "total": pairs.len(),
        "exact": exact,
        "near": pairs.len() - exact,
        "pairs": pairs,
    })))
}

/// The code graph aggregated into the 10 architectural clusters (loop-role
/// super-nodes) with inter-cluster dependency edges — same shape as /api/graph,
/// so the D3 view can default to 10 nodes and expand on demand.
async fn graph_clustered_handler(
    State(server): State<Arc<EvolveServer>>,
) -> ApiResult<Json<Value>> {
    let graph = server.graph_snapshot().map_err(internal_error)?;
    let clustered = super::clustered(&graph);
    Ok(Json(json!({
        "nodes": clustered.nodes,
        "edges": clustered.edges,
        "cluster_count": clustered.nodes.len(),
    })))
}

/// Per-node graph findings with the actions each enables — dead symbols
/// (`promote_to_hotpath` / `stage_deletion`) and duplicate functions
/// (`merge_duplicate`), keyed by file path so the graph can overlay them.
async fn graph_findings_handler(State(server): State<Arc<EvolveServer>>) -> ApiResult<Json<Value>> {
    let root = server.project_root.as_ref().clone();
    let src = root.join("src");
    let (dead_report, dupes) = tokio::task::spawn_blocking(move || -> anyhow::Result<_> {
        let dead = super::DeadCodeAnalyzer::new(&root).find_report()?;
        let dupes = super::FnDedupAnalyzer::new(&src).find()?;
        Ok((dead, dupes))
    })
    .await
    .map_err(join_error)?
    .map_err(internal_error)?;
    let dead = &dead_report.symbols;

    // Accumulate per file path.
    use std::collections::BTreeMap;
    let mut nodes: BTreeMap<String, (Vec<Value>, Vec<Value>)> = BTreeMap::new();
    for d in dead {
        if d.cfg_gated {
            continue; // platform/feature code, not a hot-path candidate
        }
        nodes.entry(d.path.clone()).or_default().0.push(json!({
            "name": d.name, "kind": d.kind, "line": d.line, "is_pub": d.is_pub,
        }));
    }
    for p in &dupes {
        let entry = json!({
            "kind": p.kind, "similarity": p.similarity,
            "first": p.first, "second": p.second,
        });
        nodes
            .entry(p.first.path.clone())
            .or_default()
            .1
            .push(entry.clone());
        if p.second.path != p.first.path {
            nodes
                .entry(p.second.path.clone())
                .or_default()
                .1
                .push(entry);
        }
    }

    let entries: Vec<Value> = nodes
        .into_iter()
        .map(|(path, (dead_syms, dup_fns))| {
            let mut actions = Vec::new();
            if !dead_syms.is_empty() {
                actions.push("promote_to_hotpath");
                actions.push("stage_deletion");
            }
            if !dup_fns.is_empty() {
                actions.push("merge_duplicate");
            }
            json!({
                "path": path,
                "dead_symbols": dead_syms,
                "duplicate_functions": dup_fns,
                "actions": actions,
            })
        })
        .collect();

    Ok(Json(json!({
        "nodes_with_findings": entries.len(),
        "dead_symbols_total": dead.iter().filter(|d| !d.cfg_gated).count(),
        "duplicate_functions_total": dupes.len(),
        "nodes": entries,
        "walk_errors": dead_report.walk_errors,
        "skipped_symlinks": dead_report.skipped_symlinks,
        "skipped_private_dirs": dead_report.skipped_private_dirs,
        "truncated": dead_report.truncated,
        "complete": dead_report.complete,
        "partial": dead_report.partial,
    })))
}

#[cfg(feature = "self-improvement")]
#[derive(serde::Deserialize)]
struct ApplyActionRequest {
    kind: String,
    #[serde(default)]
    target: String,
    #[serde(default)]
    prompt: Option<String>,
}

/// Build the agent task prompt for a kind/target, or use a caller override.
#[cfg(feature = "self-improvement")]
fn apply_prompt(kind: &str, target: &str, custom: Option<&str>) -> String {
    if let Some(p) = custom.filter(|s| !s.trim().is_empty()) {
        return p.to_string();
    }
    let scope = if target.is_empty() {
        "the codebase".to_string()
    } else {
        format!("`{target}`")
    };
    match kind {
        "consolidate" => format!(
            "Find duplicated functions in {scope} and consolidate them: extract the shared logic \
             into a helper that both call sites use, preserving behavior exactly. Then run \
             `cargo build` and `cargo test` and make sure they pass."
        ),
        "cleanup" => format!(
            "Remove unused/dead public functions in {scope} that are referenced nowhere. After \
             removing, run `cargo build --all-targets` to confirm nothing breaks and revert any \
             removal that does."
        ),
        "refactor" => format!(
            "Refactor {scope} to improve clarity while preserving behavior. Keep `cargo build` \
             and `cargo test` green."
        ),
        "extend" => format!(
            "Extend {scope} with the requested capability, add tests, and keep the build green."
        ),
        _ => format!("Work on {scope}, keeping the build and tests green."),
    }
}

/// Apply an evolve action by driving the agent (`selfware run --yolo`) as a
/// subprocess. Requires a clean working tree so the resulting diff is exactly
/// the agent's work. POST /api/actions/apply {kind, target, prompt?}.
#[cfg(feature = "self-improvement")]
async fn apply_action_handler(
    State(server): State<Arc<EvolveServer>>,
    headers: HeaderMap,
    Json(body): Json<ApplyActionRequest>,
) -> ApiResult<Json<Value>> {
    require_session(&headers, &server)?;
    let status = server.git.status().map_err(internal_error)?;
    // `.worktrees/` holds this feature's own staged shadows, and `.selfware/`
    // is the server's own state directory (evolve-graph.yaml is written at
    // startup) — neither is user dirt. Without the .selfware exemption, Apply
    // blocks itself on a clean project with a misleading "uncommitted" error.
    let blocking: Vec<_> = status
        .files
        .iter()
        .filter(|f| !f.path.starts_with(".worktrees/") && !f.path.starts_with(".selfware/"))
        .collect();
    if !blocking.is_empty() {
        return Err(bad_request(format!(
            "working tree has {} uncommitted path(s); commit or stash first so the agent's diff \
             stays isolated and reviewable",
            blocking.len()
        )));
    }
    let prompt = apply_prompt(&body.kind, &body.target, body.prompt.as_deref());
    let root = server.project_root.as_ref().clone();
    let id = super::apply::spawn(prompt.clone(), root, server.apply_runs.clone())
        .await
        .map_err(apply_spawn_error)?;
    server.invalidate_xray_cache();
    server.friction.track_apply(&id, &body.kind, &body.target);
    Ok(Json(
        json!({ "id": id, "status": "running", "prompt": prompt }),
    ))
}

#[cfg(feature = "self-improvement")]
fn apply_spawn_error(error: anyhow::Error) -> ApiError {
    if let Some(super::apply::ApplyError::Busy {
        active_runs,
        max_active_runs,
        reason,
    }) = error
        .chain()
        .find_map(|c| c.downcast_ref::<super::apply::ApplyError>())
    {
        return (
            StatusCode::TOO_MANY_REQUESTS,
            Json(json!({
                "error": "apply_queue_busy",
                "detail": reason,
                "active_runs": active_runs,
                "max_active_runs": max_active_runs,
            })),
        );
    }
    internal_error(error)
}

/// Poll an apply run's status + streamed output. GET /api/actions/apply/status?id=X
#[cfg(feature = "self-improvement")]
async fn apply_status_handler(
    State(server): State<Arc<EvolveServer>>,
    Query(params): Query<HashMap<String, String>>,
) -> ApiResult<Json<Value>> {
    let id = params
        .get("id")
        .ok_or_else(|| bad_request("missing id parameter"))?;
    let run = super::apply::get(&server.apply_runs, id)
        .await
        .ok_or_else(|| not_found(format!("unknown apply run: {id}")))?;
    let mut payload = serde_json::to_value(run).map_err(internal_error)?;
    if let Some(cleanup_err) = super::apply::worktree_cleanup_error(&server.apply_runs, id) {
        if let Some(obj) = payload.as_object_mut() {
            obj.insert("worktree_cleanup_error".to_string(), json!(cleanup_err));
        }
    }
    Ok(Json(payload))
}

#[cfg(feature = "self-improvement")]
#[derive(serde::Deserialize)]
struct ApplyCommitRequest {
    run_id: String,
    diff_digest: String,
}

/// One-use merge of a staged apply run into the live checkout.
/// POST /api/actions/apply/commit {run_id, diff_digest} →
/// {merged: true, new_head, files_changed}. Typed errors per the isolation
/// spec §3: 404 `unknown_run` (bad/used id or wrong digest), 409 `base_moved`
/// (live HEAD changed since staging), 409 `not_staged` (run exists but is not
/// Staged — 409 because it is a state conflict, the same class as base_moved),
/// 500 for infra failures.
#[cfg(feature = "self-improvement")]
async fn apply_commit_handler(
    State(server): State<Arc<EvolveServer>>,
    headers: HeaderMap,
    Json(body): Json<ApplyCommitRequest>,
) -> ApiResult<Json<Value>> {
    require_session(&headers, &server)?;
    server.friction.observe_apply(&server.apply_runs).await;
    let root = server.project_root.as_ref().clone();
    let outcome =
        super::apply::commit_staged(&server.apply_runs, &body.run_id, &body.diff_digest, &root)
            .await
            .map_err(commit_error)?;
    server.invalidate_concept_index_cache();
    server
        .friction
        .applied(&body.run_id, &body.diff_digest, outcome.files_changed);
    let mut response = json!({
        "merged": true,
        "new_head": outcome.new_head,
        "files_changed": outcome.files_changed,
    });
    if let Some(cleanup_err) = outcome.worktree_cleanup_error {
        if let Some(obj) = response.as_object_mut() {
            obj.insert("worktree_cleanup_error".to_string(), json!(cleanup_err));
        }
    }
    Ok(Json(response))
}

/// Map a commit-step failure onto the isolation spec §3 taxonomy.
#[cfg(feature = "self-improvement")]
fn commit_error(error: super::apply::CommitError) -> ApiError {
    use super::apply::CommitError;
    match &error {
        CommitError::UnknownRun(_) => not_found(error.to_string()),
        CommitError::NotStaged(_) | CommitError::BaseMoved { .. } => conflict(error.to_string()),
        CommitError::Killswitch(reason) => (
            StatusCode::CONFLICT,
            Json(json!({
                "error": error.to_string(),
                "reason": reason,
                "code": "killswitch_active",
            })),
        ),
        CommitError::Git(_) => internal_error(error),
    }
}

/// Reachability-based dead code: symbols whose name appears only at their own
/// definition (text-based, so cfg-gated cross-platform code isn't false-flagged).
async fn dead_code_handler(State(server): State<Arc<EvolveServer>>) -> ApiResult<Json<Value>> {
    let root = server.project_root.as_ref().clone();
    let report =
        tokio::task::spawn_blocking(move || super::DeadCodeAnalyzer::new(root).find_report())
            .await
            .map_err(join_error)?
            .map_err(internal_error)?;
    let confident = report.symbols.iter().filter(|d| !d.cfg_gated).count();
    Ok(Json(json!({
        "total": report.symbols.len(),
        "confident": confident,
        "cfg_gated": report.symbols.len() - confident,
        "symbols": report.symbols,
        "walk_errors": report.walk_errors,
        "skipped_symlinks": report.skipped_symlinks,
        "skipped_private_dirs": report.skipped_private_dirs,
        "truncated": report.truncated,
        "complete": report.complete,
        "partial": report.partial,
    })))
}

/// Structural outline for navigation: every file's classes (struct/enum/trait)
/// with the methods in their impl blocks, plus free functions. Read-only.
async fn structure_handler(State(server): State<Arc<EvolveServer>>) -> ApiResult<Json<Value>> {
    let root = server.project_root.join("src");
    let report =
        tokio::task::spawn_blocking(move || super::StructureAnalyzer::new(root).outline_report())
            .await
            .map_err(join_error)?
            .map_err(internal_error)?;
    // Group by top-level component for the navigator.
    use std::collections::BTreeMap;
    let mut by_component: BTreeMap<String, Vec<Value>> = BTreeMap::new();
    let (mut class_total, mut method_total) = (0usize, 0usize);
    for f in &report.files {
        class_total += f.classes.len();
        method_total +=
            f.classes.iter().map(|c| c.methods.len()).sum::<usize>() + f.free_functions.len();
        let component = f
            .path
            .trim_start_matches("src/")
            .split('/')
            .next()
            .unwrap_or("")
            .replace(".rs", "");
        by_component
            .entry(component)
            .or_default()
            .push(serde_json::to_value(f).unwrap_or(Value::Null));
    }
    let components: Vec<Value> = by_component
        .into_iter()
        .map(|(name, files)| json!({ "component": name, "files": files }))
        .collect();
    Ok(Json(json!({
        "components": components,
        "class_count": class_total,
        "symbol_count": method_total,
        "walk_errors": report.walk_errors,
        "skipped_symlinks": report.skipped_symlinks,
        "skipped_private_dirs": report.skipped_private_dirs,
        "truncated": report.truncated,
        "complete": report.complete,
        "partial": report.partial,
    })))
}

/// Task-aware context selection: given a task kind (extend/refactor/consolidate/
/// cleanup/understand) and a target, return the source files that task needs and
/// the role each plays. `/api/context/select?kind=refactor&target=agent::execution`
async fn context_select_handler(
    State(server): State<Arc<EvolveServer>>,
    Query(params): Query<HashMap<String, String>>,
) -> ApiResult<Json<Value>> {
    let kind = super::TaskKind::parse(
        params
            .get("kind")
            .map(String::as_str)
            .unwrap_or("understand"),
    )
    .map_err(|e| bad_request(e.to_string()))?;
    let target = params.get("target").cloned().unwrap_or_default();
    let graph = server.graph_snapshot().map_err(internal_error)?;
    let root = server.project_root.as_ref().clone();
    let selection =
        tokio::task::spawn_blocking(move || super::select_context(kind, &target, &graph, &root))
            .await
            .map_err(join_error)?
            .map_err(internal_error)?;
    Ok(Json(json!({
        "task_kind": selection.task_kind,
        "target": selection.target,
        "rationale": selection.rationale,
        "file_count": selection.files.len(),
        "files": selection.files,
    })))
}

/// Cap on symbol matches returned by `/api/context/select/symbols` — the same
/// "bounded answer, more on request" discipline as the map's symbol cap.
const MAX_SYMBOL_MATCHES: usize = 50;

/// Task-aware SYMBOL selection: the file-level `select_context` pass, then for
/// each selected Rust file the skeleton symbols whose name or signature
/// mentions the target (case-insensitive). Exact name matches sort first.
/// `GET /api/context/select/symbols?kind=..&target=..`.
async fn context_select_symbols_handler(
    State(server): State<Arc<EvolveServer>>,
    Query(params): Query<HashMap<String, String>>,
) -> ApiResult<Json<Value>> {
    let kind = super::TaskKind::parse(
        params
            .get("kind")
            .map(String::as_str)
            .unwrap_or("understand"),
    )
    .map_err(|e| bad_request(e.to_string()))?;
    let target = params.get("target").cloned().unwrap_or_default();
    let graph = server.graph_snapshot().map_err(internal_error)?;
    let root = server.project_root.as_ref().clone();
    let report =
        tokio::task::spawn_blocking(move || symbol_selection_json(kind, &target, &graph, &root))
            .await
            .map_err(join_error)?
            .map_err(internal_error)?;
    Ok(Json(report))
}

/// The task's matching symbols as a JSON report: exact name matches first,
/// then substring matches, capped at [`MAX_SYMBOL_MATCHES`].
fn symbol_selection_json(
    kind: super::TaskKind,
    target: &str,
    graph: &Graph,
    root: &Path,
) -> Result<Value> {
    let selection = super::select_context(kind, target, graph, root)?;
    let needle = target.to_lowercase();
    // File path → graph node id, for honest component attribution.
    let component_of: HashMap<&str, &str> = graph
        .nodes
        .iter()
        .filter_map(|n| n.path.as_deref().map(|p| (p, n.id.as_str())))
        .collect();
    let mut files_scanned = 0usize;
    let mut exact: Vec<Value> = Vec::new();
    let mut substring: Vec<Value> = Vec::new();
    for file in &selection.files {
        let rel_path = Path::new(&file.path);
        if !file.path.ends_with(".rs")
            || rel_path.is_absolute()
            || !rel_path
                .components()
                .all(|c| matches!(c, std::path::Component::Normal(_)))
        {
            continue;
        }
        let Ok(src) = super::graph::read_broad_discovery_utf8(&root.join(rel_path)) else {
            continue;
        };
        files_scanned += 1;
        let component = component_of
            .get(file.path.as_str())
            .copied()
            .unwrap_or(file.path.as_str());
        let skeleton = super::extract_rust_skeleton(Path::new(&file.path), &src);
        for item in &skeleton.items {
            let Some((name, item_kind, line, signature)) = symbol_entry(item) else {
                continue;
            };
            if !needle.is_empty()
                && !name.to_lowercase().contains(&needle)
                && !signature.to_lowercase().contains(&needle)
            {
                continue;
            }
            let entry = json!({
                "component": component,
                "path": file.path,
                "symbol": name,
                "kind": item_kind,
                "line": line,
                "signature": signature,
            });
            if name.eq_ignore_ascii_case(target) {
                exact.push(entry);
            } else {
                substring.push(entry);
            }
        }
    }
    let mut symbols = exact;
    symbols.extend(substring);
    symbols.truncate(MAX_SYMBOL_MATCHES);
    Ok(json!({
        "kind": format!("{kind:?}").to_lowercase(),
        "target": target,
        "files_scanned": files_scanned,
        "symbols": symbols,
    }))
}

/// Flatten a skeleton item into `(name, kind, line, signature)` for symbol
/// search results. `use` items have no single name to search by and are
/// skipped.
fn symbol_entry(item: &super::SkeletonItem) -> Option<(String, &'static str, usize, String)> {
    use super::SkeletonItem as S;
    Some(match item {
        S::Function {
            name,
            signature,
            line,
        } => (name.clone(), "function", *line, signature.clone()),
        S::Struct { name, line, .. } => (name.clone(), "struct", *line, format!("struct {name}")),
        S::Enum { name, line, .. } => (name.clone(), "enum", *line, format!("enum {name}")),
        S::Trait { name, line, .. } => (name.clone(), "trait", *line, format!("trait {name}")),
        S::Impl { target, line, .. } => (target.clone(), "impl", *line, format!("impl {target}")),
        S::Module { name, line } => (name.clone(), "module", *line, format!("mod {name}")),
        S::Const {
            name,
            type_hint,
            line,
        } => (
            name.clone(),
            "const",
            *line,
            format!("const {name}: {type_hint}"),
        ),
        S::Use { .. } => return None,
    })
}

/// Node count and token size of every selectable context mode, so the picker
/// can show the cost of each option. Read-only; does not change the active mode.
async fn context_sizes_handler(State(server): State<Arc<EvolveServer>>) -> ApiResult<Json<Value>> {
    let mut sizes = {
        let composer = server
            .composer
            .read()
            .map_err(|_| internal_error(anyhow::anyhow!("context lock poisoned")))?;
        composer.mode_sizes()
    };
    // The Map tier is a compiled index, not a per-node projection, so its cost is
    // measured from the rendered artifact and prepended as the smallest option.
    let graph = server.graph_snapshot().map_err(internal_error)?;
    let root = server.project_root.as_ref().clone();
    let map = tokio::task::spawn_blocking(move || super::build_map(&graph, &root))
        .await
        .map_err(join_error)?;
    sizes.insert(
        0,
        super::ContextModeSize {
            mode: "map".to_string(),
            nodes: map.components,
            tokens: map.map_tokens,
            used_fallback: map.had_unreadable_nodes,
        },
    );
    let used_fallback = sizes.iter().any(|size| size.used_fallback);
    Ok(Json(json!({
        "sizes": sizes,
        "used_fallback": used_fallback,
        "context_length": server.context_length,
    })))
}

/// The full context-reduction pipeline for a task: select the files a task needs,
/// strip comments + inline tests, then elide duplicate function bodies across
/// them — reporting tokens saved at each stage. `GET /api/context/dedup?kind=..&target=..`.
async fn context_dedup_handler(
    State(server): State<Arc<EvolveServer>>,
    Query(params): Query<HashMap<String, String>>,
) -> ApiResult<Json<Value>> {
    let kind = super::TaskKind::parse(
        params
            .get("kind")
            .map(String::as_str)
            .unwrap_or("understand"),
    )
    .map_err(|e| bad_request(e.to_string()))?;
    let target = params.get("target").cloned().unwrap_or_default();
    let graph = server.graph_snapshot().map_err(internal_error)?;
    let root = server.project_root.as_ref().clone();
    let ide = server.ide.clone();

    let report = tokio::task::spawn_blocking(move || -> anyhow::Result<Value> {
        const MAX_DEDUP_FILES: usize = 20;
        let selection = super::select_context(kind, &target, &graph, &root)?;
        let tok = crate::token_count::estimate_content_tokens;
        let selected_files = selection.files.len();
        let mut original = 0usize;
        let mut reduced_files = Vec::new();
        let mut unreadable_paths = Vec::new();
        for file in selection.files.iter().take(MAX_DEDUP_FILES) {
            let Ok(doc) = ide.read_document(&file.path) else {
                unreadable_paths.push(file.path.clone());
                continue;
            };
            original += tok(&doc.content);
            reduced_files.push((file.path.clone(), super::reduce_source(&doc.content)));
        }
        let omitted_paths: Vec<String> = selection
            .files
            .iter()
            .skip(MAX_DEDUP_FILES)
            .map(|f| f.path.clone())
            .collect();
        let included_files = reduced_files.len();
        let omitted_files = omitted_paths.len();
        let unreadable_files = unreadable_paths.len();
        let truncated = omitted_files > 0 || unreadable_files > 0;
        let after_reduce: usize = reduced_files.iter().map(|(_, c)| tok(c)).sum();
        let (deduped, elided) = super::dedup_context(&reduced_files);
        let after_dedup: usize = deduped.iter().map(|(_, c)| tok(c)).sum();
        Ok(json!({
            "files": included_files,
            "selected_files": selected_files,
            "included_files": included_files,
            "omitted_files": omitted_files,
            "unreadable_files": unreadable_files,
            "omitted_paths": omitted_paths,
            "unreadable_paths": unreadable_paths,
            "truncated": truncated,
            "original_tokens": original,
            "after_reduce_tokens": after_reduce,
            "after_dedup_tokens": after_dedup,
            "reduce_saved": original.saturating_sub(after_reduce),
            "dedup_saved": after_reduce.saturating_sub(after_dedup),
            "total_saved": original.saturating_sub(after_dedup),
            "functions_deduped": elided,
            "total_saved_pct": if original > 0 {
                ((original.saturating_sub(after_dedup) as f64 / original as f64) * 1000.0).round() / 10.0
            } else { 0.0 },
        }))
    })
    .await
    .map_err(join_error)?
    .map_err(internal_error)?;
    Ok(Json(report))
}

/// Reduce a source file to its losslessly-droppable core (comments + inline test
/// blocks removed) and report the token savings. `GET /api/context/reduce?path=..`.
/// Local, no model call.
async fn context_reduce_handler(
    State(server): State<Arc<EvolveServer>>,
    Query(params): Query<HashMap<String, String>>,
) -> ApiResult<Json<Value>> {
    let path = required_path(&params)?;
    let document = server
        .ide
        .read_document(path)
        .map_err(document_read_error)?;
    let original = &document.content;
    let reduced = super::reduce_source(original);
    let original_tokens = crate::token_count::estimate_content_tokens(original);
    let reduced_tokens = crate::token_count::estimate_content_tokens(&reduced);
    let saved = original_tokens.saturating_sub(reduced_tokens);
    let pct = if original_tokens > 0 {
        (saved as f64 / original_tokens as f64) * 100.0
    } else {
        0.0
    };
    Ok(Json(json!({
        "path": path,
        "original_tokens": original_tokens,
        "reduced_tokens": reduced_tokens,
        "saved_tokens": saved,
        "saved_pct": (pct * 10.0).round() / 10.0,
        "reduced": reduced,
    })))
}

/// Assess one context source for safety: its provenance-based trust level and any
/// injection / pollution patterns (instruction-override, role-switch, hidden
/// unicode, instructions-in-data, exfiltration hints). Local, no model call.
/// `GET /api/context/trust?path=src/foo.rs[&source=workspace]`.
async fn context_trust_handler(
    State(server): State<Arc<EvolveServer>>,
    Query(params): Query<HashMap<String, String>>,
) -> ApiResult<Json<Value>> {
    let path = required_path(&params)?;
    let document = server
        .ide
        .read_document(path)
        .map_err(document_read_error)?;
    // Classification comes from the graph node when known, else inferred by ext.
    let graph = server.graph_snapshot().map_err(internal_error)?;
    let classification = graph
        .nodes
        .iter()
        .find(|n| n.path.as_deref() == Some(path))
        .map(|n| n.classification.clone())
        .unwrap_or_else(|| {
            if path.ends_with(".rs") {
                "rust_source".into()
            } else {
                "other".into()
            }
        });
    let source = match params.get("source").map(String::as_str) {
        Some("tool_output") => super::SourceKind::ToolOutput,
        Some("model_output") => super::SourceKind::ModelOutput,
        Some("external") => super::SourceKind::External,
        Some("memory") => super::SourceKind::Memory,
        Some("user") => super::SourceKind::User,
        _ => super::SourceKind::Workspace,
    };
    let report = super::analyze_source(path, source, &classification, &document.content);
    Ok(Json(serde_json::to_value(report).map_err(internal_error)?))
}

/// The component map — the smallest tier. Returns the rendered index plus the
/// compression it achieves over full source.
async fn context_map_handler(State(server): State<Arc<EvolveServer>>) -> ApiResult<Json<Value>> {
    let graph = server.graph_snapshot().map_err(internal_error)?;
    let root = server.project_root.as_ref().clone();
    let map = tokio::task::spawn_blocking(move || super::build_map(&graph, &root))
        .await
        .map_err(join_error)?;
    let ratio = if map.map_tokens > 0 {
        map.full_tokens as f64 / map.map_tokens as f64
    } else {
        0.0
    };
    Ok(Json(json!({
        "components": map.components,
        "map_tokens": map.map_tokens,
        "full_tokens": map.full_tokens,
        "compression_ratio": ratio,
        "cards": map.cards,
        "rendered": map.rendered,
        "had_unreadable_nodes": map.had_unreadable_nodes,
        "walk_errors": map.walk_errors,
        "skipped_symlinks": map.skipped_symlinks,
        "skipped_private_dirs": map.skipped_private_dirs,
        "truncated": map.truncated,
        "complete": map.complete,
        "partial": map.partial,
    })))
}

/// Expand one component from the map to real detail: interface signatures by
/// default, the full comment-stripped source with `?full=true`, or exactly one
/// symbol's numbered source span with `?symbol=<name>`.
async fn context_expand_handler(
    State(server): State<Arc<EvolveServer>>,
    Query(params): Query<HashMap<String, String>>,
) -> ApiResult<Json<Value>> {
    let component = params
        .get("component")
        .cloned()
        .filter(|c| !c.is_empty())
        .ok_or_else(|| bad_request("expand requires a `component` query parameter"))?;
    let symbol = params.get("symbol").cloned().filter(|s| !s.is_empty());
    let full = params
        .get("full")
        .map(|v| v == "true" || v == "1")
        .unwrap_or(false);
    let graph = server.graph_snapshot().map_err(internal_error)?;
    let root = server.project_root.as_ref().clone();
    let target = component.clone();
    let sym = symbol.clone();
    let content = tokio::task::spawn_blocking(move || {
        super::expand_component(&graph, &root, &target, sym.as_deref(), full)
    })
    .await
    .map_err(join_error)?
    .ok_or_else(|| match &symbol {
        Some(s) => bad_request(format!(
            "symbol `{s}` not found in component `{component}` (or the component itself is unknown)"
        )),
        None => bad_request(format!("unknown component: {component}")),
    })?;
    let mode = if symbol.is_some() {
        "symbol"
    } else if full {
        "full"
    } else {
        "signatures"
    };
    Ok(Json(json!({
        "component": component,
        "symbol": symbol,
        "mode": mode,
        "tokens": crate::token_count::estimate_content_tokens(&content),
        "content": content,
    })))
}

async fn context_mode_handler(
    State(server): State<Arc<EvolveServer>>,
    headers: HeaderMap,
    Json(body): Json<ContextModeRequest>,
) -> ApiResult<Json<Value>> {
    require_session(&headers, &server)?;
    let _assistant_guard = server.assistant_lock.try_lock().map_err(|_| {
        conflict(
            "assistant is running a review; context mode changes are unavailable until it finishes",
        )
    })?;
    let requested = match body.mode.as_str() {
        "auto" => RequestedMode::Auto,
        "map" => RequestedMode::Fixed(ContextMode::Map),
        "lite" => RequestedMode::Fixed(ContextMode::Lite),
        "compact" | "skeleton" => RequestedMode::Fixed(ContextMode::Compact),
        "full" => RequestedMode::Fixed(ContextMode::Full),
        "full_extended" => RequestedMode::Fixed(ContextMode::FullExtended),
        "preset" => RequestedMode::Fixed(ContextMode::Preset(
            body.preset
                .filter(|name| !name.trim().is_empty())
                .ok_or_else(|| bad_request("preset mode requires a preset name"))?,
        )),
        _ => return Err(bad_request("unknown context mode")),
    };
    let (mode, outcome) = match &requested {
        RequestedMode::Fixed(mode) => {
            reject_over_budget(&server, |composer| composer.set_mode(mode.clone()))?;
            (mode.clone(), None)
        }
        RequestedMode::Auto => {
            let graph = server.graph_snapshot().map_err(internal_error)?;
            fit_mode(&requested, &graph, &server.project_root, &server.fit_budget)
        }
    };
    *server
        .requested_mode
        .write()
        .map_err(|_| internal_error(anyhow::anyhow!("context lock poisoned")))? = requested.clone();
    server.record_fit(outcome).map_err(internal_error)?;
    let summary = {
        let mut composer = server
            .composer
            .write()
            .map_err(|_| internal_error(anyhow::anyhow!("context lock poisoned")))?;
        composer.set_mode(mode);
        composer.summary()
    };
    let envelope = server.rebuild_envelope().map_err(internal_error)?;
    let fit = server.last_fit().map_err(internal_error)?;
    Ok(Json(
        context_json(
            &summary,
            server.context_length,
            server.fit_budget.usable(),
            &requested,
            fit.as_ref(),
            Some(&envelope),
        )
        .map_err(internal_error)?,
    ))
}

/// Apply a hand-picked component selection as the active context (Custom mode).
/// An empty `components` list clears the custom selection and returns the
/// workspace to the auto-fitted tier.
async fn context_custom_handler(
    State(server): State<Arc<EvolveServer>>,
    headers: HeaderMap,
    Json(body): Json<ContextCustomRequest>,
) -> ApiResult<Json<Value>> {
    require_session(&headers, &server)?;
    let _assistant_guard = server.assistant_lock.try_lock().map_err(|_| {
        conflict(
            "assistant is running a review; context selection changes are unavailable until it finishes",
        )
    })?;
    let requested = if body.components.is_empty() {
        RequestedMode::Auto
    } else {
        RequestedMode::Fixed(ContextMode::Custom)
    };
    if !body.components.is_empty() {
        let components = body.components.clone();
        reject_over_budget(&server, |composer| composer.set_custom(components))?;
    }
    *server
        .requested_mode
        .write()
        .map_err(|_| internal_error(anyhow::anyhow!("context lock poisoned")))? = requested.clone();
    let summary = if body.components.is_empty() {
        // Clearing: re-fit the tier ladder like the `auto` branch of the mode handler.
        let graph = server.graph_snapshot().map_err(internal_error)?;
        let (mode, outcome) =
            fit_mode(&requested, &graph, &server.project_root, &server.fit_budget);
        server.record_fit(outcome).map_err(internal_error)?;
        let mut composer = server
            .composer
            .write()
            .map_err(|_| internal_error(anyhow::anyhow!("context lock poisoned")))?;
        composer.set_mode(mode);
        composer.summary()
    } else {
        server.record_fit(None).map_err(internal_error)?;
        let mut composer = server
            .composer
            .write()
            .map_err(|_| internal_error(anyhow::anyhow!("context lock poisoned")))?;
        composer.set_custom(body.components);
        composer.summary()
    };
    let envelope = server.rebuild_envelope().map_err(internal_error)?;
    let fit = server.last_fit().map_err(internal_error)?;
    Ok(Json(
        context_json(
            &summary,
            server.context_length,
            server.fit_budget.usable(),
            &requested,
            fit.as_ref(),
            Some(&envelope),
        )
        .map_err(internal_error)?,
    ))
}

fn context_json(
    summary: &super::ContextSummary,
    context_length: usize,
    usable_budget: usize,
    requested: &RequestedMode,
    auto_fit: Option<&FitOutcome>,
    envelope: Option<&ContextEnvelope>,
) -> Result<Value> {
    let mut value = serde_json::to_value(summary)?;
    if let Some(object) = value.as_object_mut() {
        object.insert("context_length".to_string(), json!(context_length));
        object.insert("requested_mode".to_string(), json!(requested.name()));
        let fit_value = match (requested, auto_fit) {
            (RequestedMode::Auto, Some(fit)) => json!({
                "measured_tokens": fit.measured_tokens,
                "used_fallback": fit.used_fallback,
                "budget_tokens": fit.budget_tokens,
                "fits": fit.fits,
            }),
            _ => Value::Null,
        };
        object.insert("auto_fit".to_string(), fit_value);
        let (auto_measured, auto_fallback) = match (requested, auto_fit) {
            (RequestedMode::Auto, Some(fit)) => (fit.measured_tokens, fit.used_fallback),
            _ => (0, false),
        };
        let (env_tokens, env_hash, env_complete, env_omitted, env_unreadable, base_tokens) =
            match envelope {
                Some(env) => (
                    json!(env.total_tokens),
                    json!(env.content_hash),
                    env.is_complete(),
                    json!(env.omitted_nodes),
                    json!(env.had_unreadable_nodes),
                    summary.estimated_tokens.max(env.total_tokens),
                ),
                None => (
                    Value::Null,
                    Value::Null,
                    true,
                    json!(0),
                    json!(false),
                    summary.estimated_tokens,
                ),
            };
        let effective_tokens = base_tokens.max(auto_measured);
        object.insert("envelope_tokens".to_string(), env_tokens);
        object.insert("envelope_hash".to_string(), env_hash);
        object.insert("envelope_complete".to_string(), json!(env_complete));
        object.insert("envelope_omitted_nodes".to_string(), env_omitted);
        object.insert("envelope_had_unreadable_nodes".to_string(), env_unreadable);
        let budget_ceiling = usable_budget.min(context_length);
        object.insert(
            "fits_context_window".to_string(),
            json!(
                !summary.used_fallback
                    && !auto_fallback
                    && env_complete
                    && effective_tokens <= budget_ceiling
            ),
        );
        object.insert(
            "overflow_tokens".to_string(),
            json!(effective_tokens.saturating_sub(budget_ceiling)),
        );
    }
    Ok(value)
}

async fn persona_handler(
    State(server): State<Arc<EvolveServer>>,
    Query(params): Query<HashMap<String, String>>,
) -> ApiResult<Json<Value>> {
    let graph = server.graph_snapshot().map_err(internal_error)?;
    if let Some(id) = params.get("id") {
        let node = graph
            .nodes
            .iter()
            .find(|node| &node.id == id)
            .ok_or_else(|| not_found(format!("unknown component: {id}")))?;
        let explanation = server.persona.explain(node).map_err(internal_error)?;
        return Ok(Json(json!({ "id": node.id, "explanation": explanation })));
    }
    let personas = graph
        .nodes
        .iter()
        .map(|node| {
            server
                .persona
                .explain(node)
                .map(|explanation| json!({ "id": node.id, "explanation": explanation }))
        })
        .collect::<Result<Vec<_>>>()
        .map_err(internal_error)?;
    Ok(Json(json!({ "personas": personas })))
}

/// Ontology x-ray for a selected concept: `/api/xray?concept=Tool`.
async fn xray_handler(
    State(server): State<Arc<EvolveServer>>,
    Query(params): Query<HashMap<String, String>>,
) -> ApiResult<Json<Value>> {
    let concept = params
        .get("concept")
        .ok_or_else(|| not_found("missing 'concept' query parameter"))?
        .clone();
    let idx = server.ensure_fresh_concept_index().await?;
    let xray = idx
        .xray(&concept)
        .ok_or_else(|| not_found(format!("'{concept}' is not a defined type")))?;
    Ok(Json(serde_json::to_value(xray).map_err(internal_error)?))
}

/// Ontology hubs (most-connected concepts): `/api/xray/hubs?limit=20`.
async fn xray_hubs_handler(
    State(server): State<Arc<EvolveServer>>,
    Query(params): Query<HashMap<String, String>>,
) -> ApiResult<Json<Value>> {
    let limit = params
        .get("limit")
        .and_then(|value| value.parse().ok())
        .unwrap_or(20);
    let idx = server.ensure_fresh_concept_index().await?;
    let report = idx.hubs_report(limit);
    Ok(Json(serde_json::to_value(report).map_err(internal_error)?))
}

async fn actions_handler(State(server): State<Arc<EvolveServer>>) -> ApiResult<Json<Value>> {
    let graph = server.graph_snapshot().map_err(internal_error)?;
    let edges = graph
        .edges
        .iter()
        .filter(|edge| matches!(edge.edge_type, EdgeType::DuplicateOf | EdgeType::SimilarTo))
        .collect::<Vec<_>>();
    let suggested = edges
        .iter()
        .filter_map(|edge| {
            let action = Action::Extend {
                component: edge.to.clone(),
            };
            server.actions.propose(&action).ok().map(|result| {
                json!({
                    "action": "extend",
                    "component": edge.to,
                    "branch": result.branch,
                    "message": result.message,
                    "lifecycle": "proposed"
                })
            })
        })
        .collect::<Vec<_>>();
    Ok(Json(json!({
        "edges": edges,
        "suggested": suggested,
        "available": ["inspect", "open_file", "set_context", "grounded_review", "preview_source_deletion"],
        "disabled": {
            "stage_source_deletion": "only non-mutating impact preview is implemented",
            "execute_source_deletion": "impact evidence and rollback execution are not complete",
            "automatic_merge": "user review is required"
        }
    })))
}

#[derive(Deserialize)]
struct DeletionPreviewRequest {
    node_id: String,
}

async fn deletion_preview_handler(
    State(server): State<Arc<EvolveServer>>,
    headers: HeaderMap,
    Json(body): Json<DeletionPreviewRequest>,
) -> ApiResult<Json<Value>> {
    require_session(&headers, &server)?;
    let _workspace_guard = server.write_lock.lock().await;
    let graph = server.graph_snapshot().map_err(internal_error)?;
    let preview = preview_deletion(&graph, &server.ide, &body.node_id).map_err(bad_action_error)?;
    Ok(Json(serde_json::to_value(preview).map_err(internal_error)?))
}

async fn gates_handler(State(server): State<Arc<EvolveServer>>) -> ApiResult<Json<Value>> {
    let graph = server.graph_snapshot().map_err(internal_error)?;
    let validation = validate_graph(&graph);
    Ok(Json(json!({
        "passed": validation.valid,
        "architecture": validation
    })))
}

async fn ontology_validate_handler(
    State(server): State<Arc<EvolveServer>>,
) -> ApiResult<Json<Value>> {
    let graph = server.graph_snapshot().map_err(internal_error)?;
    Ok(Json(
        serde_json::to_value(validate_graph(&graph)).map_err(internal_error)?,
    ))
}

async fn ide_files_handler(
    State(server): State<Arc<EvolveServer>>,
    Query(params): Query<HashMap<String, String>>,
) -> ApiResult<axum::response::Response> {
    use axum::http::HeaderValue;
    use axum::response::IntoResponse;

    let listing = server
        .ide
        .list_files_with_omissions()
        .map_err(internal_error)?;
    let include_omissions = params
        .get("include_omissions")
        .is_some_and(|v| v == "true" || v == "1");
    let payload = if include_omissions {
        serde_json::to_value(&listing).map_err(internal_error)?
    } else {
        serde_json::to_value(&listing.files).map_err(internal_error)?
    };
    let mut response = Json(payload).into_response();
    let headers = response.headers_mut();
    headers.insert(
        "x-selfware-truncated",
        HeaderValue::from_static(if listing.truncated { "true" } else { "false" }),
    );
    headers.insert(
        "x-selfware-gitignore-bypassed",
        HeaderValue::from_static(if listing.omissions.gitignore_bypassed_for_ignored_root {
            "true"
        } else {
            "false"
        }),
    );
    Ok(response)
}

async fn ide_read_handler(
    State(server): State<Arc<EvolveServer>>,
    Query(params): Query<HashMap<String, String>>,
) -> ApiResult<String> {
    let path = required_path(&params)?;
    server.ide.read_file(path).map_err(document_read_error)
}

async fn ide_document_handler(
    State(server): State<Arc<EvolveServer>>,
    Query(params): Query<HashMap<String, String>>,
) -> ApiResult<Json<Value>> {
    let path = required_path(&params)?;
    let document = server
        .ide
        .read_document(path)
        .map_err(document_read_error)?;
    Ok(Json(
        serde_json::to_value(document).map_err(internal_error)?,
    ))
}

async fn ide_ast_handler(
    State(server): State<Arc<EvolveServer>>,
    Query(params): Query<HashMap<String, String>>,
) -> ApiResult<Json<Value>> {
    let path = required_path(&params)?;
    let document = server
        .ide
        .read_document(path)
        .map_err(document_read_error)?;
    if document.language != "rust" {
        return Err(bad_request("AST view currently supports Rust documents"));
    }
    let ast = server
        .ast
        .parse_source(&document.content)
        .map_err(bad_action_error)?;
    Ok(Json(json!({
        "path": document.path,
        "hash": document.hash,
        "ast": ast
    })))
}

async fn ide_summary_handler(
    State(server): State<Arc<EvolveServer>>,
    Query(params): Query<HashMap<String, String>>,
) -> ApiResult<Json<Value>> {
    let path = required_path(&params)?;
    const MAX_SUMMARY_SOURCE_BYTES: usize = 2 * 1024 * 1024;
    let document = server
        .ide
        .read_document_limited(path, MAX_SUMMARY_SOURCE_BYTES)
        .map_err(document_read_error)?;
    if document.language != "rust" {
        return Err(bad_request(
            "Summary view currently supports Rust documents",
        ));
    }
    let ast = server
        .ast
        .parse_source(&document.content)
        .map_err(bad_action_error)?;

    let summary = crate::evolve::summary::compile_structural_summary(&ast, &document.content);
    Ok(Json(json!({
        "path": document.path,
        "hash": document.hash,
        "summary": summary.outline.as_str(),
        "structural": &summary,
        "grounding": {
            "parser": "tree-sitter-rust",
            "projection": "source_declarations_attributes_and_comments",
            "model_generated": false,
            "semantic_inference": false,
            "complete": summary.complete
        }
    })))
}

#[derive(Deserialize)]
struct IdeWriteRequest {
    path: String,
    content: String,
    expected_hash: String,
}

async fn ide_write_handler(
    State(server): State<Arc<EvolveServer>>,
    headers: HeaderMap,
    Json(body): Json<IdeWriteRequest>,
) -> ApiResult<Json<Value>> {
    require_session(&headers, &server)?;
    let _write_guard = server.write_lock.lock().await;
    let _assistant_guard = server.assistant_lock.lock().await;
    let result = server
        .ide
        .write_file_checked(&body.path, &body.content, &body.expected_hash)
        .map_err(document_write_error)?;
    server.invalidate_xray_cache();
    let refresh_server = server.clone();
    let refresh_result = tokio::task::spawn_blocking(move || refresh_server.refresh_graph())
        .await
        .map_err(join_error)?;
    let (graph_revision, graph_refresh) = match refresh_result {
        Ok(graph_revision) => (
            Some(graph_revision.clone()),
            json!({
                "success": true,
                "graph_revision": graph_revision
            }),
        ),
        Err(error) => (
            None,
            json!({
                "success": false,
                "error": error.to_string()
            }),
        ),
    };
    Ok(Json(json!({
        "saved": true,
        "write": result,
        "graph_revision": graph_revision,
        "graph_refresh": graph_refresh
    })))
}

#[derive(Deserialize)]
struct AnalysisRunRequest {
    kind: AnalysisKind,
}

async fn analysis_run_handler(
    State(server): State<Arc<EvolveServer>>,
    headers: HeaderMap,
    Json(body): Json<AnalysisRunRequest>,
) -> ApiResult<Json<Value>> {
    require_session(&headers, &server)?;
    let _workspace_guard = server.write_lock.lock().await;
    let _analysis_guard = server.analysis_lock.lock().await;
    let outcome = tokio::time::timeout(
        std::time::Duration::from_secs(300),
        server.diagnostics.run(body.kind),
    )
    .await;
    let report = match outcome {
        Ok(Ok(report)) => report,
        Ok(Err(error)) => {
            server.friction.diagnostics_unavailable("analysis_failed");
            return Err(internal_error(error));
        }
        Err(_) => {
            server
                .friction
                .diagnostics_unavailable("analysis_timed_out");
            return Err(internal_error(
                "analysis timed out (300s); the build may still be running",
            ));
        }
    };
    server.friction.diagnostics(&report);
    Ok(Json(serde_json::to_value(report).map_err(internal_error)?))
}

async fn readiness_handler(
    State(server): State<Arc<EvolveServer>>,
    headers: HeaderMap,
) -> ApiResult<Json<Value>> {
    require_session(&headers, &server)?;
    let _workspace_guard = server.write_lock.lock().await;
    let _analysis_guard = server.analysis_lock.lock().await;
    let graph = server.graph_snapshot().map_err(internal_error)?;
    let validation = validate_graph(&graph);
    let report = tokio::time::timeout(
        std::time::Duration::from_secs(300),
        server.readiness.evaluate(&validation),
    )
    .await
    .map_err(|_| {
        internal_error("readiness evaluation timed out (300s) — analyses may still be running")
    })?
    .map_err(internal_error)?;
    for analysis in &report.analyses {
        server.friction.diagnostics(analysis);
    }
    Ok(Json(serde_json::to_value(report).map_err(internal_error)?))
}

async fn recommendations_handler(
    State(server): State<Arc<EvolveServer>>,
    headers: HeaderMap,
) -> ApiResult<Json<Value>> {
    require_session(&headers, &server)?;
    let _workspace_guard = server.write_lock.lock().await;
    let _analysis_guard = server.analysis_lock.lock().await;
    let graph = server.graph_snapshot().map_err(internal_error)?;
    let validation = validate_graph(&graph);
    let report = tokio::time::timeout(
        std::time::Duration::from_secs(300),
        server.readiness.evaluate(&validation),
    )
    .await
    .map_err(|_| {
        internal_error("readiness evaluation timed out (300s) — analyses may still be running")
    })?
    .map_err(internal_error)?;
    for analysis in &report.analyses {
        server.friction.diagnostics(analysis);
    }
    Ok(Json(
        serde_json::to_value(report.recommendations).map_err(internal_error)?,
    ))
}

#[derive(Deserialize)]
struct AssistantReviewRequest {
    path: String,
    question: String,
    expected_hash: String,
    #[serde(default)]
    mode: Option<String>,
    #[serde(default)]
    graph_revision: Option<String>,
    #[serde(default)]
    scope: ReviewScope,
}

#[derive(Clone, Copy, Default, Deserialize)]
#[serde(rename_all = "snake_case")]
enum ReviewScope {
    #[default]
    SelectedDocument,
    ActiveContext,
}

impl ReviewScope {
    fn name(self) -> &'static str {
        match self {
            Self::SelectedDocument => "selected_document",
            Self::ActiveContext => "active_context",
        }
    }
}

struct EvidenceSelection {
    evidence: Vec<super::assistant::GroundingEvidence>,
    complete: bool,
    window_overflow: bool,
    overflow_probe: Option<super::assistant::GroundingEvidence>,
    candidate_files: usize,
    evidence_files: usize,
    omitted_files: Vec<String>,
    read_failures: Vec<String>,
    partition_failures: Vec<String>,
    excluded_test_ranges: usize,
    excluded_test_lines: usize,
    graph_revision: String,
    /// True only when the cached envelope passed the revision gate and
    /// actually backed the selected evidence; responses must report
    /// `content_hash: null` otherwise.
    envelope_authoritative: bool,
}

#[derive(Deserialize)]
struct EvidencePreviewRequest {
    path: String,
    expected_hash: String,
    #[serde(default)]
    question: String,
    #[serde(default)]
    mode: Option<String>,
    #[serde(default)]
    graph_revision: Option<String>,
    #[serde(default)]
    scope: ReviewScope,
}

async fn assistant_evidence_preview_handler(
    State(server): State<Arc<EvolveServer>>,
    headers: HeaderMap,
    Json(body): Json<EvidencePreviewRequest>,
) -> ApiResult<Json<Value>> {
    require_session(&headers, &server)?;
    let _workspace_guard = server.write_lock.lock().await;
    let _assistant_guard = server.assistant_lock.lock().await;
    let context = server.context_summary().map_err(internal_error)?;
    validate_requested_mode(body.mode.as_deref(), &context)?;
    let selected = server
        .ide
        .read_document(&body.path)
        .map_err(document_read_error)?;
    validate_expected_document_hash(&body.expected_hash, &selected.hash)?;
    let evidence_server = server.clone();
    let evidence_context = context.clone();
    let scope = body.scope;
    let preview_question = body.question.clone();
    let selection = tokio::task::spawn_blocking(move || {
        select_review_evidence_with_question(
            &evidence_server,
            &evidence_context,
            selected,
            scope,
            &preview_question,
        )
    })
    .await
    .map_err(internal_error)?
    .map_err(document_read_error)?;
    validate_requested_revision(body.graph_revision.as_deref(), &selection.graph_revision)?;
    revalidate_document_hash(&server, &body.path, &body.expected_hash)?;
    let evidence_chars = selection
        .evidence
        .iter()
        .map(|item| item.excerpt.len())
        .sum::<usize>();
    let evidence_tokens = serialized_evidence_tokens(&selection.evidence);
    let manifest = selection
        .evidence
        .iter()
        .map(|item| {
            json!({
                "id": item.id,
                "path": item.path,
                "start_line": item.start_line,
                "end_line": item.end_line,
                "content_hash": item.content_hash,
                "excerpt_chars": item.excerpt.len(),
                "excerpt_tokens": crate::token_count::estimate_content_tokens(&item.excerpt),
            })
        })
        .collect::<Vec<_>>();
    // Only claim the envelope hash when the envelope actually backed the
    // evidence (revision gate passed); otherwise report null.
    let content_hash = if selection.envelope_authoritative {
        envelope_content_hash(&server)?
    } else {
        Value::Null
    };
    Ok(Json(json!({
        "scope": body.scope.name(),
        "selected_document_hash": body.expected_hash,
        "graph_revision": selection.graph_revision,
        "content_hash": content_hash,
        "indexed_mode": context.mode,
        "indexed_tokens": context.estimated_tokens,
        "context_length": server.context_length,
        "candidate_files": selection.candidate_files,
        "evidence_files": selection.evidence_files,
        "evidence_chunks": selection.evidence.len(),
        "evidence_chars": evidence_chars,
        "evidence_tokens": evidence_tokens,
        "evidence_token_budget": server.evidence_token_budget,
        "truncated": !selection.complete,
        "evidence_complete": selection.complete,
        "omitted_files": selection.omitted_files,
        "read_failures": selection.read_failures,
        "partition_failures": selection.partition_failures,
        "excluded_test_ranges": selection.excluded_test_ranges,
        "excluded_test_lines": selection.excluded_test_lines,
        "manifest": manifest
    })))
}

/// A grounded review runs for minutes on local models — far longer than a
/// browser fetch survives — so POST /api/assistant/review validates
/// synchronously, spawns the model call as a background job, and returns 202
/// immediately; the client polls GET /api/assistant/review/status?id=… for
/// the terminal state.
#[derive(Clone, serde::Serialize)]
#[serde(tag = "status", rename_all = "lowercase")]
enum ReviewJobStatus {
    Queued,
    Running,
    Done { result: Value },
    Failed { error: String, error_detail: Value },
}

impl ReviewJobStatus {
    fn is_terminal(&self) -> bool {
        matches!(self, Self::Done { .. } | Self::Failed { .. })
    }

    fn failed(error: anyhow::Error) -> Self {
        match error
            .chain()
            .find_map(|c| c.downcast_ref::<ReviewProtocolError>())
        {
            Some(protocol) => Self::Failed {
                error: protocol.to_string(),
                error_detail: protocol.body(),
            },
            None => Self::Failed {
                error: format!("{error:#}"),
                error_detail: json!({"error": "review_failed", "detail": format!("{error:#}")}),
            },
        }
    }
}

struct ReviewJob {
    status: ReviewJobStatus,
    started: std::time::Instant,
    seq: u64,
}

/// Finished jobs are pruned on the next insert once they pass this age, and
/// bounded deterministically by [`MAX_RETAINED_REVIEW_RUNS`].
const REVIEW_JOB_TTL: std::time::Duration = std::time::Duration::from_secs(3600);

fn review_queue_busy_error(active: usize) -> ApiError {
    (
        StatusCode::TOO_MANY_REQUESTS,
        Json(json!({
            "error": "review_queue_busy",
            "detail": format!(
                "review run queue busy ({active}/{MAX_ACTIVE_REVIEW_RUNS} active)"
            ),
            "active_runs": active,
            "max_active_runs": MAX_ACTIVE_REVIEW_RUNS,
        })),
    )
}

fn prune_and_count_active_review_jobs(jobs: &mut HashMap<String, ReviewJob>) -> usize {
    jobs.retain(|_, job| !job.status.is_terminal() || job.started.elapsed() < REVIEW_JOB_TTL);
    jobs.values().filter(|j| !j.status.is_terminal()).count()
}

fn enqueue_review_job_into(
    jobs: &mut HashMap<String, ReviewJob>,
    job_id: String,
    started: std::time::Instant,
    seq: u64,
) -> ApiResult<()> {
    let active = prune_and_count_active_review_jobs(jobs);
    if active >= MAX_ACTIVE_REVIEW_RUNS {
        return Err(review_queue_busy_error(active));
    }
    if jobs.len() >= MAX_RETAINED_REVIEW_RUNS {
        let mut terminal_ids: Vec<(u64, String)> = jobs
            .iter()
            .filter(|(_, job)| job.status.is_terminal())
            .map(|(id, job)| (job.seq, id.clone()))
            .collect();
        terminal_ids.sort();
        for (_, tid) in terminal_ids {
            if jobs.len() < MAX_RETAINED_REVIEW_RUNS {
                break;
            }
            jobs.remove(&tid);
        }
    }
    jobs.insert(
        job_id,
        ReviewJob {
            status: ReviewJobStatus::Queued,
            started,
            seq,
        },
    );
    Ok(())
}

async fn assistant_review_handler(
    State(server): State<Arc<EvolveServer>>,
    headers: HeaderMap,
    Json(body): Json<AssistantReviewRequest>,
) -> ApiResult<(StatusCode, Json<Value>)> {
    require_session(&headers, &server)?;
    // Admit against review queue capacity BEFORE acquiring `write_lock`, reading
    // workspace documents from disk, or assembling review evidence.
    let review_permit = server.admit_review_job().await?;
    let _workspace_guard = server.write_lock.lock().await;
    let context = server.context_summary().map_err(internal_error)?;
    validate_requested_mode(body.mode.as_deref(), &context)?;
    let selected = server
        .ide
        .read_document(&body.path)
        .map_err(document_read_error)?;
    validate_expected_document_hash(&body.expected_hash, &selected.hash)?;
    let selected_empty = selected.content.lines().next().is_none();
    let evidence_server = server.clone();
    let evidence_context = context.clone();
    let scope = body.scope;
    let review_question = body.question.clone();
    let selection = tokio::task::spawn_blocking(move || {
        select_review_evidence_with_question(
            &evidence_server,
            &evidence_context,
            selected,
            scope,
            &review_question,
        )
    })
    .await
    .map_err(internal_error)?
    .map_err(document_read_error)?;
    validate_requested_revision(body.graph_revision.as_deref(), &selection.graph_revision)?;
    if selection.evidence.is_empty() {
        if selection.window_overflow {
            return Err(context_overflow_error(
                &server.assistant,
                &body.question,
                None,
                selection.overflow_probe,
            ));
        }
        let message = match body.scope {
            ReviewScope::SelectedDocument => {
                if selected_empty {
                    format!(
                        "selected document `{}` is empty (0 lines) and produced no review evidence",
                        body.path
                    )
                } else if selection.excluded_test_lines > 0 {
                    format!(
                        "selected document `{}` contains only #[cfg(test)] lines ({} line(s) excluded in Full mode); select Full Extended to include inline tests",
                        body.path, selection.excluded_test_lines
                    )
                } else {
                    format!(
                        "selected document `{}` produced no review evidence",
                        body.path
                    )
                }
            }
            ReviewScope::ActiveContext => {
                if selection.excluded_test_lines > 0 && selection.read_failures.is_empty() {
                    format!(
                        "active context produced no review evidence because all {} line(s) were excluded as #[cfg(test)] in Full mode; select Full Extended to include inline tests",
                        selection.excluded_test_lines
                    )
                } else if !selection.read_failures.is_empty() {
                    format!(
                        "active context produced no review evidence ({} document read failure(s))",
                        selection.read_failures.len()
                    )
                } else if selected_empty {
                    format!(
                        "selected document `{}` and active context are empty (0 lines) and produced no review evidence",
                        body.path
                    )
                } else {
                    "active context produced no review evidence; select Full or Full Extended"
                        .to_string()
                }
            }
        };
        return Err(bad_request(message));
    }
    revalidate_document_hash(&server, &body.path, &body.expected_hash)?;

    // The honesty gate above stays synchronous (unchanged 4xx behavior). The
    // model call itself outlives any single HTTP fetch, so it continues as a
    // background job and the client polls the status route for the outcome.
    let job_id = uuid::Uuid::new_v4().to_string();
    let started = std::time::Instant::now();
    let seq = server
        .review_job_seq
        .fetch_add(1, std::sync::atomic::Ordering::Relaxed);
    {
        let mut jobs = server.review_jobs.lock().await;
        enqueue_review_job_into(&mut jobs, job_id.clone(), started, seq)?;
    }
    let worker = server.as_ref().clone();
    let worker_job = job_id.clone();
    tokio::spawn(async move {
        let _review_permit = review_permit;
        // A job waiting behind another local-model request is queued, not
        // running. Hold this permit through completion and publish the actual
        // transition before sending the request.
        let _assistant_guard = worker.assistant_lock.lock().await;
        if let Some(job) = worker.review_jobs.lock().await.get_mut(&worker_job) {
            job.status = ReviewJobStatus::Running;
        }
        let status = run_review_job(&worker, body, context, selection).await;
        if let Some(job) = worker.review_jobs.lock().await.get_mut(&worker_job) {
            job.status = status;
        }
    });
    Ok((
        StatusCode::ACCEPTED,
        Json(json!({ "job_id": job_id, "status": "queued" })),
    ))
}

/// The background half of `assistant_review_handler`: serializes on the
/// assistant lock held by the spawned worker, runs the review, and resolves
/// to the job's terminal status. Failures retain the readable legacy message
/// plus the complete structured protocol outcome, including model telemetry.
async fn run_review_job(
    server: &EvolveServer,
    body: AssistantReviewRequest,
    context: super::ContextSummary,
    selection: EvidenceSelection,
) -> ReviewJobStatus {
    let review = match server
        .assistant
        .review(&body.question, selection.evidence, selection.complete)
        .await
    {
        Ok(review) => review,
        Err(error) => return ReviewJobStatus::failed(error),
    };
    // Only claim the envelope hash when the envelope actually backed the
    // evidence (revision gate passed); otherwise report null.
    let content_hash = if selection.envelope_authoritative {
        match server.cached_envelope() {
            Ok(Some(envelope)) => json!(envelope.content_hash),
            Ok(None) => Value::Null,
            Err(error) => return ReviewJobStatus::failed(error),
        }
    } else {
        Value::Null
    };
    ReviewJobStatus::Done {
        result: json!({
            "review": review,
            "context": {
                "requested_mode": body.mode,
                "selected_document_hash": body.expected_hash,
                "graph_revision": selection.graph_revision,
                "content_hash": content_hash,
                "indexed_mode": context.mode,
                "indexed_tokens": context.estimated_tokens,
                "included_nodes": context.included.len(),
                "prompt_scope": body.scope.name(),
                "candidate_files": selection.candidate_files,
                "evidence_files": selection.evidence_files,
                "omitted_files": selection.omitted_files,
                "read_failures": selection.read_failures,
                "partition_failures": selection.partition_failures,
                "excluded_test_ranges": selection.excluded_test_ranges,
                "excluded_test_lines": selection.excluded_test_lines,
                "evidence_token_budget": server.evidence_token_budget,
                "truncated": !selection.complete,
                "evidence_complete": selection.complete
            }
        }),
    }
}

#[derive(Deserialize)]
struct ReviewStatusQuery {
    id: String,
}

async fn assistant_review_status_handler(
    State(server): State<Arc<EvolveServer>>,
    headers: HeaderMap,
    Query(query): Query<ReviewStatusQuery>,
) -> ApiResult<Json<ReviewJobStatus>> {
    require_session(&headers, &server)?;
    let status = server
        .review_jobs
        .lock()
        .await
        .get(&query.id)
        .map(|job| job.status.clone())
        .ok_or_else(|| not_found("unknown job id"))?;
    Ok(Json(status))
}

#[derive(serde::Deserialize)]
struct AssistantTaskRequest {
    kind: String,
    #[serde(default)]
    target: String,
    question: String,
    #[serde(default = "default_task_max_files")]
    max_files: usize,
    /// Strip comments from the selected source before building evidence — a
    /// ~18% token cut for smaller models. Line numbers are relative to the
    /// stripped code (self-consistent within the evidence).
    #[serde(default)]
    compact: bool,
    /// Prepend a non-citeable workspace orientation (architectural taxonomy +
    /// component map) so the model can place the cited evidence in the wider
    /// tree without loading every file. Defaults on.
    #[serde(default = "default_true")]
    orient: bool,
    /// When orienting, include the full component map (~28K tokens) alongside the
    /// always-present taxonomy. Turn off for the smallest windows. Defaults on.
    #[serde(default = "default_true")]
    include_map: bool,
}

fn default_true() -> bool {
    true
}

fn default_task_max_files() -> usize {
    8
}

/// Task-scoped grounded review: instead of the caller hand-picking one document,
/// the context_selector auto-selects the source a task kind needs (seed +
/// dependents / findings), evidence is built from those files, and the assistant
/// reviews against that. POST /api/assistant/task {kind, target, question}.
async fn assistant_task_handler(
    State(server): State<Arc<EvolveServer>>,
    headers: HeaderMap,
    Json(body): Json<AssistantTaskRequest>,
) -> ApiResult<Json<Value>> {
    require_session(&headers, &server)?;
    let _task_permit = server.try_acquire_assistant_task_permit()?;
    let _assistant_guard = server.assistant_lock.lock().await;
    if body.question.trim().is_empty() {
        return Err(bad_request("task question cannot be empty"));
    }
    let kind = super::TaskKind::parse(&body.kind).map_err(|e| bad_request(e.to_string()))?;
    let graph = server.graph_snapshot().map_err(internal_error)?;
    let root = server.project_root.as_ref().clone();
    let ide = server.ide.clone();
    let target = body.target.clone();
    let max_files = body.max_files.clamp(1, 20);
    let compact = body.compact;
    let orient = body.orient;
    let include_map = body.include_map;
    let assistant = server.assistant.clone();
    let task_question = body.question.clone();
    let evidence_token_budget = server.evidence_token_budget;

    let (
        selected,
        mut evidence,
        complete,
        orientation,
        effective_include_map,
        window_overflow,
        overflow_probe,
        total_candidates,
        read_ok_count,
        read_err_count,
        stripped_all_lines_count,
    ) = tokio::task::spawn_blocking(move || -> anyhow::Result<_> {
        let prompt_window = assistant
            .context_length()
            .saturating_sub(assistant.effective_max_tokens());
        let base_without_orient =
            super::assistant::build_review_messages(&task_question, &[], None)?;
        let base_without_orient_tokens = crate::api::estimate_request_message_tokens(
            &base_without_orient,
            crate::api::ThinkingMode::Disabled,
        );
        let question_adjusted_budget = prompt_window
            .saturating_sub(base_without_orient_tokens)
            .min(evidence_token_budget);

        // Whole-tree navigation context (taxonomy + optional component map),
        // bounded against the measured window so a ~28K map never starves
        // or overflows a smaller model context window.
        let mut used_include_map = include_map;
        let mut orientation =
            orient.then(|| super::workspace_orientation(&graph, &root, include_map));
        if let Some(ref text) = orientation {
            if crate::token_count::estimate_content_tokens(text) > question_adjusted_budget / 2
                && include_map
            {
                used_include_map = false;
                orientation = Some(super::workspace_orientation(&graph, &root, false));
            }
        }
        if let Some(ref text) = orientation {
            if crate::token_count::estimate_content_tokens(text) > question_adjusted_budget / 2 {
                orientation = None;
            }
        }
        let base_with_orient =
            super::assistant::build_review_messages(&task_question, &[], orientation.as_deref())?;
        let base_with_orient_tokens = crate::api::estimate_request_message_tokens(
            &base_with_orient,
            crate::api::ThinkingMode::Disabled,
        );
        let remaining_budget = prompt_window.saturating_sub(base_with_orient_tokens);

        let selection = super::select_context(kind, &target, &graph, &root)?;
        let mut files = selection.files;
        // Seeds first, then findings, then dependents/dependencies.
        files.sort_by_key(|file| match file.role.as_str() {
            "seed" => 0,
            "finding" => 1,
            "dependent" => 2,
            _ => 3,
        });
        let total_candidates = files.len();
        let mut evidence = Vec::new();
        let mut complete = files.len() <= max_files;
        let mut candidate_used = Vec::new();
        let mut used_tokens = 0usize;
        let mut overflow_probe = None;
        let mut read_ok_count = 0usize;
        let mut read_err_count = 0usize;
        let mut stripped_all_lines_count = 0usize;
        for file in files.into_iter().take(max_files) {
            let Ok(doc) = ide.read_document(&file.path) else {
                // A selected file that can't be read means the evidence is
                // partial — never report complete coverage (AGENTS.md §3).
                complete = false;
                read_err_count += 1;
                tracing::warn!(
                    path = %file.path,
                    "task evidence file unreadable; marking evidence incomplete"
                );
                continue;
            };
            read_ok_count += 1;
            let had_lines_before_compact = doc.content.lines().next().is_some();
            // For smaller models, strip comments to cut the prompt (~18%).
            let content = if compact {
                super::strip_comments(&doc.content)
            } else {
                doc.content.clone()
            };
            if had_lines_before_compact && content.lines().next().is_none() {
                stripped_all_lines_count += 1;
            }
            let (ev, is_complete) =
                evidence_from_document(&doc.path, &content, &doc.hash, usize::MAX);
            complete &= is_complete;
            let pack = pack_document_chunks_into_review_window(
                &assistant,
                &task_question,
                orientation.as_deref(),
                prompt_window,
                base_with_orient_tokens,
                remaining_budget,
                &mut evidence,
                &mut used_tokens,
                ev,
            );
            if overflow_probe.is_none() {
                overflow_probe = pack.first_eligible_line;
            }
            if pack.included_any {
                candidate_used.push(file);
            } else {
                complete = false;
            }
            if !pack.budget_complete {
                complete = false;
                break;
            }
        }
        let mut omitted_paths = Vec::new();
        trim_evidence_to_review_window(
            &assistant,
            &task_question,
            orientation.as_deref(),
            &mut evidence,
            &mut complete,
            &mut omitted_paths,
        );
        let retained_paths: HashSet<&str> =
            evidence.iter().map(|item| item.path.as_str()).collect();
        let prev_used_len = candidate_used.len();
        candidate_used.retain(|file| retained_paths.contains(file.path.as_str()));
        if candidate_used.len() < prev_used_len {
            complete = false;
        }
        let window_overflow = overflow_probe.is_some() && evidence.is_empty();
        Ok((
            candidate_used,
            evidence,
            complete,
            orientation,
            used_include_map,
            window_overflow,
            overflow_probe,
            total_candidates,
            read_ok_count,
            read_err_count,
            stripped_all_lines_count,
        ))
    })
    .await
    .map_err(internal_error)?
    .map_err(internal_error)?;

    if evidence.is_empty() {
        if window_overflow {
            return Err(context_overflow_error(
                &server.assistant,
                &body.question,
                orientation.as_deref(),
                overflow_probe,
            ));
        }
        let message = if total_candidates == 0 {
            format!(
                "task selection matched 0 files for kind `{}` and target `{}`",
                body.kind, body.target
            )
        } else if read_ok_count == 0 {
            "task selection produced no readable source evidence".to_string()
        } else if stripped_all_lines_count > 0 {
            "task selection documents contained only comments (0 lines remaining after compact stripping)"
                .to_string()
        } else if read_err_count > 0 {
            format!(
                "readable task document(s) are empty (0 lines) and {read_err_count} selected file(s) could not be read"
            )
        } else {
            "selected task document(s) are empty (0 lines) and produced no review evidence"
                .to_string()
        };
        return Err(bad_request(message));
    }
    renumber_evidence(&mut evidence);
    let evidence_tokens = serialized_evidence_tokens(&evidence);
    let orientation_tokens = orientation
        .as_deref()
        .map(crate::token_count::estimate_content_tokens)
        .unwrap_or(0);
    let review = server
        .assistant
        .review_with_orientation(&body.question, evidence, complete, orientation.as_deref())
        .await
        .map_err(review_error)?;
    // Task evidence ships fresh reads only; the cached envelope never backs
    // it, so the response must not claim the envelope's content hash.
    Ok(Json(json!({
        "task_kind": body.kind,
        "target": body.target,
        "content_hash": Value::Null,
        "selected_files": selected,
        "evidence_tokens": evidence_tokens,
        "evidence_token_budget": server.evidence_token_budget,
        "truncated": !complete,
        "orientation": {
            "enabled": orientation.is_some(),
            "included_map": orientation.is_some() && effective_include_map,
            "tokens": orientation_tokens,
        },
        "review": review,
    })))
}

/// Preview the exact non-citeable orientation (taxonomy + optional component map)
/// the assistant task flow injects — a local render, no model call. Use it to
/// audit what background the model sees. `?include_map=false` for taxonomy only.
async fn assistant_orientation_handler(
    State(server): State<Arc<EvolveServer>>,
    Query(params): Query<HashMap<String, String>>,
) -> ApiResult<Json<Value>> {
    let include_map = params
        .get("include_map")
        .map(|v| v != "false" && v != "0")
        .unwrap_or(true);
    let graph = server.graph_snapshot().map_err(internal_error)?;
    let root = server.project_root.as_ref().clone();
    let text = tokio::task::spawn_blocking(move || {
        super::workspace_orientation(&graph, &root, include_map)
    })
    .await
    .map_err(join_error)?;
    Ok(Json(json!({
        "included_map": include_map,
        "tokens": crate::token_count::estimate_content_tokens(&text),
        "text": text,
    })))
}

/// The self-improvement preset library — the directions selfware can expand in,
/// each with its task, invariants, context recipe, verification, and a ready
/// run-prompt with the guardrails baked in. Local, no model call.
async fn evolve_presets_handler(
    State(_server): State<Arc<EvolveServer>>,
) -> ApiResult<Json<Value>> {
    let presets = super::presets();
    let items: Vec<Value> = presets
        .iter()
        .map(|p| {
            let mut v = serde_json::to_value(p).unwrap_or(Value::Null);
            if let Some(obj) = v.as_object_mut() {
                obj.insert("prompt".into(), json!(super::render_preset_prompt(p)));
            }
            v
        })
        .collect();
    Ok(Json(json!({
        "preset_count": items.len(),
        "presets": items,
    })))
}

/// The logical layer — ~9 capabilities (what the system does) with their
/// invariants, derived modules, and dependency edges. The top of the
/// comprehension ladder, rendered in the D3 {nodes, edges} shape.
async fn graph_logical_handler(State(server): State<Arc<EvolveServer>>) -> ApiResult<Json<Value>> {
    let graph = server.graph_snapshot().map_err(internal_error)?;
    let root = server.project_root.as_ref().clone();
    let model = tokio::task::spawn_blocking(move || super::build_logical_model(&graph, &root))
        .await
        .map_err(join_error)?;
    let nodes: Vec<Value> = model
        .capabilities
        .iter()
        .map(|c| {
            json!({
                "id": c.id,
                "label": c.name,
                "layer": "Code",
                "purpose": c.purpose,
                "invariants": c.invariants,
                "clusters": c.clusters,
                "modules": c.modules,
                "depends_on": c.depends_on,
                "tokens": c.tokens,
                "module_count": c.modules.len(),
            })
        })
        .collect();
    let edges: Vec<Value> = model
        .edges
        .iter()
        .map(
            |e| json!({ "from": e.from, "to": e.to, "edge_type": "DependsOn", "weight": e.weight }),
        )
        .collect();
    Ok(Json(json!({
        "nodes": nodes,
        "edges": edges,
        "capability_count": model.capabilities.len(),
    })))
}

/// The crate's module graph, seeded from `src/lib.rs`: one node per declared
/// top-level module (with visibility, section, and cfg gate), metrics aggregated
/// from the file graph, and module-level DependsOn edges. The clean entry graph.
async fn graph_modules_handler(State(server): State<Arc<EvolveServer>>) -> ApiResult<Json<Value>> {
    let root = server.project_root.as_ref().clone();
    let manifest = super::parse_module_manifest(&root).map_err(internal_error)?;
    let graph = server.graph_snapshot().map_err(internal_error)?;

    // Aggregate file-graph metrics per top-level module.
    use std::collections::BTreeMap;
    let mut metrics: BTreeMap<String, (usize, usize, usize)> = BTreeMap::new();
    for node in graph
        .nodes
        .iter()
        .filter(|n| n.layer == super::NodeLayer::Code)
    {
        let comp = super::clusters::component_of(&node.id);
        let e = metrics.entry(comp).or_default();
        e.0 += node.tokens;
        e.1 += node.lines;
        e.2 += node.files.max(1);
    }

    let declared: std::collections::BTreeSet<&str> =
        manifest.modules.iter().map(|m| m.name.as_str()).collect();
    let reexport_count = |name: &str| {
        manifest
            .reexports
            .iter()
            .filter(|r| r.module == name)
            .count()
    };

    let nodes: Vec<Value> = manifest
        .modules
        .iter()
        .map(|m| {
            let (tokens, lines, files) = metrics.get(&m.name).copied().unwrap_or((0, 0, 0));
            json!({
                "id": m.name,
                "label": m.name,
                "layer": "Code",
                "path": super::module_path(&root, &m.name),
                "tokens": tokens,
                "lines": lines,
                "files": files,
                "visibility": m.visibility,
                "category": m.category,
                "cfg_feature": m.cfg_feature,
                "test_only": m.test_only,
                "classification": if m.test_only { "test" } else { "rust_source" },
                "cluster": super::clusters::cluster_of(&m.name),
                "reexports": reexport_count(&m.name),
            })
        })
        .collect();

    // Collapse file-graph DependsOn edges to module level, keeping only edges
    // between two declared modules.
    let mut weights: BTreeMap<(String, String), usize> = BTreeMap::new();
    for edge in &graph.edges {
        if !matches!(edge.edge_type, super::EdgeType::DependsOn) {
            continue;
        }
        let from = super::clusters::component_of(&edge.from);
        let to = super::clusters::component_of(&edge.to);
        if from == to || !declared.contains(from.as_str()) || !declared.contains(to.as_str()) {
            continue;
        }
        *weights.entry((from, to)).or_default() += 1;
    }
    let edges: Vec<Value> = weights
        .into_iter()
        .map(|((from, to), weight)| {
            json!({
                "from": from, "to": to, "edge_type": "DependsOn", "weight": weight,
            })
        })
        .collect();

    Ok(Json(json!({
        "nodes": nodes,
        "edges": edges,
        "module_count": manifest.modules.len(),
        "reexport_count": manifest.reexports.len(),
    })))
}

/// List every level-1 connected component pair in the production graph — the
/// candidates for combined-evolution suggestions. Local, no model call.
async fn evolve_pairs_handler(State(server): State<Arc<EvolveServer>>) -> ApiResult<Json<Value>> {
    let graph = server.graph_snapshot().map_err(internal_error)?;
    let pairs = super::connected_pairs(&graph);
    Ok(Json(json!({
        "pair_count": pairs.len(),
        "cross_cluster": pairs.iter().filter(|p| p.cross_cluster).count(),
        "pairs": pairs,
    })))
}

#[derive(serde::Deserialize)]
struct PairSuggestRequest {
    a: String,
    b: String,
    /// Return the assembled pair context without calling the model — lets a
    /// caller inspect exactly what would be sent (and its token cost) first.
    #[serde(default)]
    dry_run: bool,
}

/// Suggest how a connected component pair should evolve together. Builds the
/// combined context (both components' public surface + relationship) and asks
/// the configured model. `dry_run` returns just the context for inspection.
async fn evolve_pair_suggest_handler(
    State(server): State<Arc<EvolveServer>>,
    headers: HeaderMap,
    Json(body): Json<PairSuggestRequest>,
) -> ApiResult<Json<Value>> {
    let _task_permit = if !body.dry_run {
        require_session(&headers, &server)?;
        Some(server.try_acquire_assistant_task_permit()?)
    } else {
        None
    };
    if body.a.trim().is_empty() || body.b.trim().is_empty() {
        return Err(bad_request("suggest requires components `a` and `b`"));
    }
    if body.a == body.b {
        return Err(bad_request("a and b must be different components"));
    }
    let graph = server.graph_snapshot().map_err(internal_error)?;
    let root = server.project_root.as_ref().clone();
    // Resolve the pair (order-independent) so its relationship/cluster metadata
    // comes from the real graph edges; require it to be actually connected.
    let (a, b) = (body.a.clone(), body.b.clone());
    let pair = super::connected_pairs(&graph)
        .into_iter()
        .find(|p| (p.a == a && p.b == b) || (p.a == b && p.b == a));
    let Some(pair) = pair else {
        return Err(bad_request(format!(
            "{a} and {b} are not level-1 connected in the production graph"
        )));
    };

    let raw_context = {
        let graph = graph.clone();
        let root = root.clone();
        let pair = pair.clone();
        tokio::task::spawn_blocking(move || super::pair_context(&graph, &root, &pair))
            .await
            .map_err(join_error)?
    };
    let full_context = super::assistant::redact_secrets(&raw_context);
    let (context, truncated, pair_token_budget) =
        fit_pair_suggest_context(&server.assistant, &full_context);
    let context_tokens = crate::token_count::estimate_content_tokens(&context);

    if body.dry_run {
        return Ok(Json(json!({
            "pair": pair,
            "context_tokens": context_tokens,
            "context_token_budget": pair_token_budget,
            "truncated": truncated,
            "context": context,
            "dry_run": true,
        })));
    }

    require_session(&headers, &server)?;
    let _assistant_guard = server.assistant_lock.lock().await;
    let prompt = super::suggest_prompt(&context);
    let (text, model, usage) = server
        .assistant
        .freeform(super::SUGGEST_SYSTEM, &prompt)
        .await
        .map_err(review_error)?;
    // Best-effort structured extraction — surface the parsed suggestions when the
    // model returned valid JSON, always keep the raw text.
    let suggestions = extract_json_object(&text);
    Ok(Json(json!({
        "pair": pair,
        "model": model,
        "usage": usage,
        "context_tokens": context_tokens,
        "context_token_budget": pair_token_budget,
        "truncated": truncated,
        "suggestions": suggestions,
        "raw": text,
    })))
}

/// Pull the first balanced `{...}` JSON object out of model text and parse it,
/// tolerating prose or code fences around it. Returns null on failure.
fn extract_json_object(text: &str) -> Value {
    let bytes = text.as_bytes();
    let Some(start) = text.find('{') else {
        return Value::Null;
    };
    let mut depth = 0usize;
    let mut in_str = false;
    let mut escaped = false;
    for i in start..bytes.len() {
        match bytes[i] {
            b'"' if !escaped => in_str = !in_str,
            b'\\' if in_str => {
                escaped = !escaped;
                continue;
            }
            b'{' if !in_str => depth += 1,
            b'}' if !in_str => {
                depth -= 1;
                if depth == 0 {
                    return serde_json::from_str(&text[start..=i]).unwrap_or(Value::Null);
                }
            }
            _ => {}
        }
        escaped = false;
    }
    Value::Null
}

fn validate_requested_mode(
    requested: Option<&str>,
    context: &super::ContextSummary,
) -> ApiResult<()> {
    if let Some(requested) = requested {
        if requested != context.mode.name() {
            return Err(conflict(format!(
                "context changed: requested {requested}, current {}",
                context.mode.name()
            )));
        }
    }
    Ok(())
}

fn validate_requested_revision(requested: Option<&str>, current: &str) -> ApiResult<()> {
    if let Some(requested) = requested {
        if requested != current {
            return Err(conflict(format!(
                "graph changed: requested {requested}, current {current}"
            )));
        }
    }
    Ok(())
}

fn validate_expected_document_hash(expected: &str, current: &str) -> ApiResult<()> {
    if expected != current {
        return Err(conflict(format!(
            "document changed: requested hash {expected}, current {current}"
        )));
    }
    Ok(())
}

fn revalidate_document_hash(server: &EvolveServer, path: &str, expected: &str) -> ApiResult<()> {
    let current = server.ide.read_document(path).map_err(|error| {
        conflict(format!(
            "document changed after evidence selection: expected hash {expected}, re-read failed: {error}"
        ))
    })?;
    validate_expected_document_hash(expected, &current.hash)
}

fn compute_review_framing_overhead_tokens() -> usize {
    let messages = super::assistant::build_review_messages("", &[], None)
        .expect("empty review framing messages must serialize");
    crate::api::estimate_request_message_tokens(&messages, crate::api::ThinkingMode::Disabled)
}

fn compute_pair_framing_overhead_tokens() -> usize {
    GroundedAssistant::estimate_freeform_prompt_tokens(
        super::SUGGEST_SYSTEM,
        &super::suggest_prompt(""),
    )
}

fn fit_pair_suggest_context(
    assistant: &GroundedAssistant,
    full_context: &str,
) -> (String, bool, usize) {
    let prompt_window = assistant
        .context_length()
        .saturating_sub(assistant.effective_max_tokens());
    let pair_framing = compute_pair_framing_overhead_tokens();
    let pair_token_budget = prompt_window.saturating_sub(pair_framing);
    if full_context.is_empty() {
        return (String::new(), false, pair_token_budget);
    }
    if assistant.freeform_fits_window(super::SUGGEST_SYSTEM, &super::suggest_prompt(full_context)) {
        return (full_context.to_string(), false, pair_token_budget);
    }
    let lines: Vec<&str> = full_context.lines().collect();
    if lines.is_empty() || prompt_window <= pair_framing {
        return (String::new(), true, pair_token_budget);
    }
    let mut lo = 0usize;
    let mut hi = lines.len();
    while lo < hi {
        let mid = lo + (hi - lo).div_ceil(2);
        let candidate = lines[..mid].join("\n");
        let prompt = super::suggest_prompt(&candidate);
        if assistant.freeform_fits_window(super::SUGGEST_SYSTEM, &prompt) {
            lo = mid;
        } else {
            hi = mid - 1;
        }
    }
    while lo > 0 {
        let candidate = lines[..lo].join("\n");
        let prompt = super::suggest_prompt(&candidate);
        if assistant.freeform_fits_window(super::SUGGEST_SYSTEM, &prompt) {
            return (candidate, true, pair_token_budget);
        }
        lo -= 1;
    }
    (String::new(), true, pair_token_budget)
}

fn chunk_token_cost(chunk: &super::assistant::GroundingEvidence) -> usize {
    let redacted = super::assistant::redact_chunk_for_model(chunk);
    match serde_json::to_string_pretty(&redacted) {
        Ok(json) => crate::token_count::estimate_content_tokens(&json),
        Err(_) => crate::token_count::estimate_content_tokens(&redacted.excerpt)
            .saturating_add(crate::token_count::estimate_content_tokens(&redacted.path)),
    }
}

fn serialized_evidence_tokens(evidence: &[super::assistant::GroundingEvidence]) -> usize {
    if evidence.is_empty() {
        return 0;
    }
    match serde_json::to_string_pretty(&super::assistant::redacted_for_model(evidence)) {
        Ok(json) => crate::token_count::estimate_content_tokens(&json),
        Err(_) => evidence.iter().map(chunk_token_cost).sum(),
    }
}

#[cfg(test)]
fn slice_chunk_to_token_budget(
    chunk: super::assistant::GroundingEvidence,
    token_budget: usize,
) -> Option<super::assistant::GroundingEvidence> {
    let lines: Vec<&str> = chunk.excerpt.lines().collect();
    if lines.is_empty() || token_budget == 0 {
        return None;
    }
    if chunk_token_cost(&chunk) <= token_budget {
        return Some(chunk);
    }
    let mut empty_probe = chunk.clone();
    empty_probe.end_line = chunk.start_line;
    empty_probe.excerpt = String::new();
    if chunk_token_cost(&empty_probe) >= token_budget {
        return None;
    }
    let mut lo = 0usize;
    let mut hi = lines.len();
    while lo < hi {
        let mid = lo + (hi - lo).div_ceil(2);
        let mut candidate = chunk.clone();
        candidate.end_line = chunk.start_line + mid - 1;
        candidate.excerpt = lines[..mid].join("\n");
        if chunk_token_cost(&candidate) <= token_budget {
            lo = mid;
        } else {
            hi = mid - 1;
        }
    }
    while lo > 0 {
        let mut candidate = chunk.clone();
        candidate.end_line = chunk.start_line + lo - 1;
        candidate.excerpt = lines[..lo].join("\n");
        if chunk_token_cost(&candidate) <= token_budget {
            return Some(candidate);
        }
        lo -= 1;
    }
    None
}

fn review_messages_fit_window(
    assistant: &GroundedAssistant,
    question: &str,
    evidence: &[super::assistant::GroundingEvidence],
    orientation: Option<&str>,
) -> bool {
    super::assistant::build_review_messages(question, evidence, orientation)
        .ok()
        .is_some_and(|messages| assistant.verify_prompt_fits_window(&messages).is_ok())
}

fn slice_chunk_lines(
    chunk: &super::assistant::GroundingEvidence,
    keep_lines: usize,
) -> Option<super::assistant::GroundingEvidence> {
    if keep_lines == 0 {
        return None;
    }
    let lines: Vec<&str> = chunk.excerpt.lines().collect();
    if lines.is_empty() {
        return None;
    }
    let take = keep_lines.min(lines.len());
    let parsed_end = lines[take - 1]
        .split_once('|')
        .and_then(|(prefix, _)| prefix.trim().parse::<usize>().ok())
        .unwrap_or_else(|| chunk.start_line + take - 1);
    let mut sliced = chunk.clone();
    sliced.end_line = parsed_end;
    sliced.excerpt = lines[..take].join("\n");
    Some(sliced)
}

fn slice_boundary_chunk_to_review_window(
    assistant: &GroundedAssistant,
    question: &str,
    orientation: Option<&str>,
    existing: &[super::assistant::GroundingEvidence],
    mut chunk: super::assistant::GroundingEvidence,
) -> Option<super::assistant::GroundingEvidence> {
    chunk.id = format!("E{}", existing.len() + 1);
    let total_lines = chunk.excerpt.lines().count();
    if total_lines == 0 {
        return None;
    }
    let mut trial = Vec::with_capacity(existing.len() + 1);
    trial.extend_from_slice(existing);
    trial.push(chunk.clone());
    if review_messages_fit_window(assistant, question, &trial, orientation) {
        return trial.pop();
    }
    let first_line_probe = slice_chunk_lines(&chunk, 1)?;
    *trial.last_mut().expect("pushed chunk") = first_line_probe;
    if !review_messages_fit_window(assistant, question, &trial, orientation) {
        return None;
    }
    let mut lo = 1usize;
    let mut hi = total_lines.saturating_sub(1);
    while lo < hi {
        let mid = lo + (hi - lo).div_ceil(2);
        let candidate = slice_chunk_lines(&chunk, mid)?;
        *trial.last_mut().expect("pushed chunk") = candidate;
        if review_messages_fit_window(assistant, question, &trial, orientation) {
            lo = mid;
        } else {
            hi = mid - 1;
        }
    }
    while lo > 0 {
        let candidate = slice_chunk_lines(&chunk, lo)?;
        *trial.last_mut().expect("pushed chunk") = candidate;
        if review_messages_fit_window(assistant, question, &trial, orientation) {
            return trial.pop();
        }
        lo -= 1;
    }
    None
}

fn slice_single_chunk_to_review_window(
    assistant: &GroundedAssistant,
    question: &str,
    orientation: Option<&str>,
    chunk: super::assistant::GroundingEvidence,
) -> Option<super::assistant::GroundingEvidence> {
    slice_boundary_chunk_to_review_window(assistant, question, orientation, &[], chunk)
}

pub(crate) struct DocumentPackOutcome {
    pub(crate) budget_complete: bool,
    pub(crate) included_any: bool,
    pub(crate) first_eligible_line: Option<super::assistant::GroundingEvidence>,
}

fn can_fit_empty_chunk_shell(
    assistant: &GroundedAssistant,
    question: &str,
    orientation: Option<&str>,
    existing: &[super::assistant::GroundingEvidence],
    template: &super::assistant::GroundingEvidence,
) -> bool {
    let mut shell = template.clone();
    shell.id = format!("E{}", existing.len() + 1);
    shell.end_line = shell.start_line;
    shell.excerpt = String::new();
    let mut trial = Vec::with_capacity(existing.len() + 1);
    trial.extend_from_slice(existing);
    trial.push(shell);
    review_messages_fit_window(assistant, question, &trial, orientation)
}

#[allow(clippy::too_many_arguments)]
pub(crate) fn pack_document_chunks_into_review_window(
    assistant: &GroundedAssistant,
    question: &str,
    orientation: Option<&str>,
    prompt_window: usize,
    base_prompt_tokens: usize,
    available_evidence_budget: usize,
    evidence: &mut Vec<super::assistant::GroundingEvidence>,
    used_tokens: &mut usize,
    chunks: Vec<super::assistant::GroundingEvidence>,
) -> DocumentPackOutcome {
    let first_eligible_line = chunks.iter().find_map(|chunk| slice_chunk_lines(chunk, 1));
    if chunks.is_empty() || first_eligible_line.is_none() {
        return DocumentPackOutcome {
            budget_complete: true,
            included_any: false,
            first_eligible_line: None,
        };
    }
    if prompt_window <= base_prompt_tokens {
        return DocumentPackOutcome {
            budget_complete: false,
            included_any: false,
            first_eligible_line,
        };
    }
    let mut budget_complete = true;
    let mut included_any = false;
    let mut chunks_iter = chunks.into_iter().peekable();
    while let Some(chunk) = chunks_iter.next() {
        let cost = chunk_token_cost(&chunk);
        if budget_complete && used_tokens.saturating_add(cost) <= available_evidence_budget {
            *used_tokens += cost;
            evidence.push(chunk);
            included_any = true;
            continue;
        }
        let orig_end_line = chunk.end_line;
        if let Some(sliced) =
            slice_boundary_chunk_to_review_window(assistant, question, orientation, evidence, chunk)
        {
            let fitted_full = sliced.end_line == orig_end_line;
            evidence.push(sliced);
            included_any = true;
            *used_tokens = serialized_evidence_tokens(evidence);
            if fitted_full && budget_complete {
                continue;
            }
        }
        budget_complete = false;
        if let Some(next_chunk) = chunks_iter.peek() {
            if !can_fit_empty_chunk_shell(assistant, question, orientation, evidence, next_chunk) {
                break;
            }
        }
    }
    DocumentPackOutcome {
        budget_complete,
        included_any,
        first_eligible_line,
    }
}

fn trim_evidence_to_review_window(
    assistant: &GroundedAssistant,
    question: &str,
    orientation: Option<&str>,
    evidence: &mut Vec<super::assistant::GroundingEvidence>,
    complete: &mut bool,
    omitted_files: &mut Vec<String>,
) {
    renumber_evidence(evidence);
    if review_messages_fit_window(assistant, question, evidence, orientation) {
        return;
    }
    *complete = false;
    let mut boundary_chunk = None;
    while let Some(dropped) = evidence.pop() {
        omitted_files.push(dropped.path.clone());
        boundary_chunk = Some(dropped);
        if evidence.is_empty()
            || review_messages_fit_window(assistant, question, evidence, orientation)
        {
            break;
        }
    }
    if let Some(chunk) = boundary_chunk {
        if let Some(sliced) =
            slice_boundary_chunk_to_review_window(assistant, question, orientation, evidence, chunk)
        {
            evidence.push(sliced);
        }
    }
    renumber_evidence(evidence);
}

#[cfg(test)]
fn select_review_evidence(
    server: &EvolveServer,
    context: &super::ContextSummary,
    selected: DocumentSnapshot,
    scope: ReviewScope,
) -> Result<EvidenceSelection> {
    select_review_evidence_with_question(server, context, selected, scope, "")
}

fn select_review_evidence_with_question(
    server: &EvolveServer,
    context: &super::ContextSummary,
    selected: DocumentSnapshot,
    scope: ReviewScope,
    question: &str,
) -> Result<EvidenceSelection> {
    let graph = server.graph_snapshot()?;
    let selection_revision = graph_revision(&graph)?;
    let prompt_window = server
        .context_length
        .saturating_sub(server.assistant.effective_max_tokens());
    let base_messages = super::assistant::build_review_messages(question, &[], None)?;
    let base_prompt_tokens = crate::api::estimate_request_message_tokens(
        &base_messages,
        crate::api::ThinkingMode::Disabled,
    );
    let available_evidence_budget = prompt_window.saturating_sub(base_prompt_tokens);

    if matches!(scope, ReviewScope::SelectedDocument) {
        // Full mode excludes inline cfg(test) blocks from the selected
        // document, exactly as the active-context path excludes them from
        // every shipped document; FullExtended (and the reduced tiers) keep
        // them. Without this the selected doc shipped its tests while the
        // neighborhood dropped them, and the review claimed complete evidence
        // for content the tier contract says is out of scope.
        let mut complete = true;
        let mut partition_failures = Vec::new();
        let excluded_ranges =
            if matches!(context.mode, ContextMode::Full) && selected.language == "rust" {
                match server.ast.cfg_test_ranges(&selected.content) {
                    Ok(ranges) => ranges,
                    Err(error) => {
                        // Ship the document anyway — it is the only evidence
                        // this scope has — but report the partition failure
                        // instead of claiming clean, excluded evidence.
                        complete = false;
                        partition_failures.push(format!("{}: {error}", selected.path));
                        Vec::new()
                    }
                }
            } else {
                Vec::new()
            };
        let excluded_test_ranges = excluded_ranges.len();
        let (raw_chunks, chunk_complete, excluded_test_lines) =
            evidence_from_document_excluding_ranges(
                &selected.path,
                &selected.content,
                &selected.hash,
                usize::MAX,
                &excluded_ranges,
            );
        let mut evidence = Vec::new();
        let mut used_tokens = 0usize;
        let pack = pack_document_chunks_into_review_window(
            &server.assistant,
            question,
            None,
            prompt_window,
            base_prompt_tokens,
            available_evidence_budget,
            &mut evidence,
            &mut used_tokens,
            raw_chunks,
        );
        let overflow_probe = pack.first_eligible_line;
        let mut selection_complete = complete && chunk_complete && pack.budget_complete;
        let mut omitted_files = if !pack.budget_complete {
            vec![selected.path.clone()]
        } else {
            Vec::new()
        };
        trim_evidence_to_review_window(
            &server.assistant,
            question,
            None,
            &mut evidence,
            &mut selection_complete,
            &mut omitted_files,
        );
        omitted_files.sort();
        omitted_files.dedup();
        let window_overflow = overflow_probe.is_some() && evidence.is_empty();
        let evidence_files = usize::from(!evidence.is_empty());
        return Ok(EvidenceSelection {
            evidence,
            complete: selection_complete,
            window_overflow,
            overflow_probe,
            candidate_files: 1,
            evidence_files,
            omitted_files,
            read_failures: Vec::new(),
            partition_failures,
            excluded_test_ranges,
            excluded_test_lines,
            graph_revision: selection_revision,
            // Selected-document scope ships only the fresh read; the envelope
            // backs nothing here.
            envelope_authoritative: false,
        });
    }

    let included: HashSet<&str> = context.included.iter().map(String::as_str).collect();
    let selected_node = graph.nodes.iter().find(|node| {
        node.path
            .as_deref()
            .and_then(|path| server.ide.graph_logical_path(path).ok())
            .is_some_and(|path| path == selected.path)
    });
    let selected_node = selected_node.ok_or_else(|| {
        anyhow::anyhow!(
            "active-context review rejected: selected document {} is not indexed in the graph",
            selected.path
        )
    })?;
    if !included.contains(selected_node.id.as_str()) {
        anyhow::bail!(
            "active-context review rejected: selected document {} is excluded by {} mode",
            selected.path,
            context.mode.name()
        );
    }

    let mut priority_ids = Vec::new();
    priority_ids.push(selected_node.id.clone());
    let mut neighbors = graph
        .edges
        .iter()
        .filter_map(|edge| {
            if edge.from == selected_node.id {
                Some(edge.to.clone())
            } else if edge.to == selected_node.id {
                Some(edge.from.clone())
            } else {
                None
            }
        })
        .filter(|id| included.contains(id.as_str()))
        .collect::<Vec<_>>();
    neighbors.sort();
    neighbors.dedup();
    priority_ids.extend(neighbors);
    let mut remaining = context.included.clone();
    remaining.sort();
    priority_ids.extend(remaining);
    priority_ids.dedup();

    let mut documents = vec![selected];
    let mut logical_paths: HashSet<String> = documents
        .iter()
        .map(|document| document.path.clone())
        .collect();
    let mut read_failures = Vec::new();
    // Tier-projected context: neighborhood documents ship the cached
    // envelope's projected content instead of a fresh full read, but only
    // when the envelope was built from this exact graph revision. The
    // reviewed document already leads `documents` (fresh full read, hash
    // validated by the caller); the `logical_paths` dedup drops its envelope
    // twin below.
    let envelope = server.cached_envelope()?;
    let envelope_authoritative = envelope
        .as_ref()
        .is_some_and(|envelope| envelope.graph_revision == selection_revision);
    let envelope_docs: HashMap<&str, &ProjectedDocument> = match envelope.as_ref() {
        Some(envelope) if envelope.graph_revision == selection_revision => envelope
            .documents
            .iter()
            .map(|doc| (doc.id.as_str(), doc))
            .collect(),
        Some(envelope) => {
            tracing::debug!(
                "evidence: cached envelope revision {} != current {}; using fresh reads",
                envelope.graph_revision,
                selection_revision
            );
            HashMap::new()
        }
        None => {
            tracing::debug!("evidence: no cached envelope; using fresh reads");
            HashMap::new()
        }
    };
    for id in priority_ids {
        let Some(path) = graph
            .nodes
            .iter()
            .find(|node| node.id == id)
            .and_then(|node| node.path.as_deref())
        else {
            continue;
        };
        if let Some(projected) = envelope_docs.get(id.as_str()) {
            // Normalize through the same logical-path mapping the fresh-read
            // branch gets from `read_graph_document`, so the selected
            // document's envelope twin dedups against it. If the envelope path
            // cannot be normalized, fall back to a fresh full read (same as a
            // per-doc envelope miss).
            match server.ide.graph_logical_path(&projected.path) {
                Ok(path) => {
                    let document = DocumentSnapshot {
                        language: language_for_projected(&path),
                        lines: projected.content.lines().count(),
                        hash: format!("{:x}", Sha256::digest(projected.content.as_bytes())),
                        content: projected.content.clone(),
                        path,
                    };
                    if logical_paths.insert(document.path.clone()) {
                        documents.push(document);
                    }
                    continue;
                }
                Err(error) => {
                    tracing::debug!(
                        "evidence: node {id} envelope path failed to normalize ({error}); using fresh read"
                    );
                }
            }
        } else if !envelope_docs.is_empty() {
            tracing::debug!("evidence: node {id} missing from cached envelope; using fresh read");
        }
        match server.ide.read_graph_document(path) {
            Ok(document) if logical_paths.insert(document.path.clone()) => documents.push(document),
            Ok(_) => {}
            Err(error) => read_failures.push(format!("{id}: {error}")),
        }
    }

    let candidate_files = documents.len() + read_failures.len();
    let mut evidence = Vec::new();
    let mut used_tokens = 0usize;
    let mut omitted_files = Vec::new();
    let mut complete = read_failures.is_empty();
    let mut partition_failures = Vec::new();
    let mut excluded_test_ranges = 0usize;
    let mut excluded_test_lines = 0usize;
    let mut overflow_probe = None;

    let mut doc_iter = documents.into_iter();
    while let Some(document) = doc_iter.next() {
        let excluded_ranges =
            if matches!(context.mode, ContextMode::Full) && document.language == "rust" {
                match server.ast.cfg_test_ranges(&document.content) {
                    Ok(ranges) => ranges,
                    Err(error) => {
                        complete = false;
                        omitted_files.push(document.path.clone());
                        partition_failures.push(format!("{}: {error}", document.path));
                        continue;
                    }
                }
            } else {
                Vec::new()
            };
        excluded_test_ranges += excluded_ranges.len();
        let (chunks, document_complete, document_excluded_lines) =
            evidence_from_document_excluding_ranges(
                &document.path,
                &document.content,
                &document.hash,
                usize::MAX,
                &excluded_ranges,
            );
        excluded_test_lines += document_excluded_lines;
        let pack = pack_document_chunks_into_review_window(
            &server.assistant,
            question,
            None,
            prompt_window,
            base_prompt_tokens,
            available_evidence_budget,
            &mut evidence,
            &mut used_tokens,
            chunks,
        );
        if overflow_probe.is_none() {
            overflow_probe = pack.first_eligible_line;
        }
        if !document_complete || !pack.budget_complete {
            complete = false;
            omitted_files.push(document.path);
        }
        if !pack.budget_complete {
            for rest in doc_iter {
                complete = false;
                omitted_files.push(rest.path);
            }
            break;
        }
    }
    trim_evidence_to_review_window(
        &server.assistant,
        question,
        None,
        &mut evidence,
        &mut complete,
        &mut omitted_files,
    );
    let window_overflow = overflow_probe.is_some() && evidence.is_empty();
    let evidence_files = evidence
        .iter()
        .map(|item| item.path.as_str())
        .collect::<HashSet<_>>()
        .len();
    omitted_files.sort();
    omitted_files.dedup();

    Ok(EvidenceSelection {
        evidence,
        complete,
        window_overflow,
        overflow_probe,
        candidate_files,
        evidence_files,
        omitted_files,
        read_failures,
        partition_failures,
        excluded_test_ranges,
        excluded_test_lines,
        graph_revision: selection_revision,
        envelope_authoritative,
    })
}

fn renumber_evidence(evidence: &mut [super::assistant::GroundingEvidence]) {
    for (index, item) in evidence.iter_mut().enumerate() {
        item.id = format!("E{}", index + 1);
    }
}

/// Language tag for an envelope-projected document. Only `rust` is load
/// bearing downstream (Full-mode cfg(test) exclusion); everything else is
/// chunked without exclusions either way.
fn language_for_projected(path: &str) -> String {
    if path.ends_with(".rs") {
        "rust".to_string()
    } else {
        "plaintext".to_string()
    }
}

/// The cached envelope's content hash for response payloads (`null` when no
/// envelope has been built yet).
fn envelope_content_hash(server: &EvolveServer) -> ApiResult<Value> {
    Ok(match server.cached_envelope().map_err(internal_error)? {
        Some(envelope) => json!(envelope.content_hash),
        None => Value::Null,
    })
}

async fn git_status_handler(State(server): State<Arc<EvolveServer>>) -> ApiResult<Json<Value>> {
    Ok(Json(
        serde_json::to_value(server.git.status().map_err(internal_error)?)
            .map_err(internal_error)?,
    ))
}

#[derive(Deserialize)]
struct GitBranchRequest {
    name: String,
    expected_head: String,
    #[serde(default)]
    confirm: bool,
}

async fn git_branch_handler(
    State(server): State<Arc<EvolveServer>>,
    headers: HeaderMap,
    Json(body): Json<GitBranchRequest>,
) -> ApiResult<Json<Value>> {
    require_session(&headers, &server)?;
    let _workspace_guard = server.write_lock.lock().await;
    let _git_guard = server.git_lock.lock().await;
    let result = server
        .git
        .create_branch(&body.name, &body.expected_head, body.confirm)
        .map_err(bad_action_error)?;
    server.invalidate_xray_cache();
    Ok(Json(serde_json::to_value(result).map_err(internal_error)?))
}

/// The expansion catalog is a read-only public document tree (like the other
/// GETs), read through from disk per request so catalog edits are live; see
/// `evolve::expansion` for the degradation contract (empty index + typed
/// 404s, never a 500 for a missing optional directory).
async fn expansion_index_handler(
    State(server): State<Arc<EvolveServer>>,
) -> ApiResult<Json<Value>> {
    let root = server.project_root.as_ref().clone();
    let index = tokio::task::spawn_blocking(move || super::expansion::index(&root))
        .await
        .map_err(join_error)?;
    Ok(Json(index))
}

async fn expansion_component_handler(
    State(server): State<Arc<EvolveServer>>,
    AxumPath(component): AxumPath<String>,
) -> ApiResult<Json<Value>> {
    let root = server.project_root.as_ref().clone();
    let document =
        tokio::task::spawn_blocking(move || super::expansion::component(&root, &component))
            .await
            .map_err(join_error)?;
    document
        .map(Json)
        .ok_or_else(|| not_found("unknown_component"))
}

async fn expansion_example_handler(
    State(server): State<Arc<EvolveServer>>,
    AxumPath((component, example_id)): AxumPath<(String, String)>,
) -> ApiResult<Json<Value>> {
    let root = server.project_root.as_ref().clone();
    let example = tokio::task::spawn_blocking(move || {
        // Distinguish the two typed 404s: a missing catalog/component is
        // unknown_component; a known component without the id is
        // unknown_example.
        if super::expansion::component(&root, &component).is_none() {
            return Err(not_found("unknown_component"));
        }
        super::expansion::example(&root, &component, &example_id)
            .ok_or_else(|| not_found("unknown_example"))
    })
    .await
    .map_err(join_error)?;
    example.map(Json)
}

/// DNS-rebinding guard: this server hands out a session token on
/// /api/workspace. It binds 127.0.0.1, but a rebound attacker page would
/// arrive same-origin — reject any request whose Host header is not a
/// loopback name.
fn is_loopback_host(host: Option<&str>) -> bool {
    let Some(host) = host else {
        return true; // HTTP/1.0 clients may omit Host
    };
    let name = host.trim_matches(|c| c == '[' || c == ']');
    let name = name.split(':').next().unwrap_or("");
    matches!(name, "127.0.0.1" | "localhost" | "::1" | "")
}

/// Host header check for `/api/mesh/*` routes, which authenticate via RFC 8032
/// Ed25519 / HMAC-SHA256 + TOTP rather than browser cookies or session tokens.
/// Allows loopback, sovereign private LAN/Tailscale/ULA literal IPs, and
/// `.ts.net` / `.local` / `.lan` mesh hostnames while still blocking public
/// domains and IMDS addresses.
fn is_allowed_mesh_host(host: Option<&str>) -> bool {
    if is_loopback_host(host) {
        return true;
    }
    let Some(raw) = host.map(str::trim) else {
        return true;
    };
    let host_only = if let Some(rest) = raw.strip_prefix('[') {
        let Some((v6, after)) = rest.split_once(']') else {
            return false;
        };
        if !after.is_empty() && !after.starts_with(':') {
            return false;
        }
        v6
    } else {
        raw.split(':').next().unwrap_or("")
    };
    if let Ok(ip) = host_only.parse::<std::net::IpAddr>() {
        return device_mesh::is_allowed_mesh_peer_ip(ip);
    }
    let lower = host_only.trim_end_matches('.').to_ascii_lowercase();
    lower.ends_with(".ts.net") || lower.ends_with(".local") || lower.ends_with(".lan")
}

const SESSION_BOOTSTRAP_COOKIE: &str = "selfware_evolve_session";

fn ct_session_token_eq(supplied: &str, expected: &str) -> bool {
    if expected.is_empty() {
        return false;
    }
    let supplied_digest = Sha256::digest(supplied.as_bytes());
    let expected_digest = Sha256::digest(expected.as_bytes());
    let mut diff = u8::from(supplied.len() != expected.len());
    for (a, b) in supplied_digest.iter().zip(expected_digest.iter()) {
        diff |= a ^ b;
    }
    std::hint::black_box(diff) == 0
}

fn is_html_bootstrap_path(path: &str) -> bool {
    matches!(
        path,
        "/" | "/index.html"
            | "/panel"
            | "/panel/"
            | "/panel.html"
            | "/phi"
            | "/phi/"
            | "/phi/index.html"
            | "/phi/scenarios.html"
            | "/phi/gallery.html"
            | "/editor.html"
    )
}

fn is_same_origin_cookie_request(headers: &HeaderMap, server: &EvolveServer) -> bool {
    if let Some(sec_site) = headers
        .get("sec-fetch-site")
        .and_then(|v| v.to_str().ok())
        .map(str::trim)
    {
        if !matches!(sec_site, "same-origin" | "none") {
            return false;
        }
    }
    if require_loopback_origin(headers, server).is_err() {
        return false;
    }
    if let Some(origin) = headers
        .get(axum::http::header::ORIGIN)
        .and_then(|v| v.to_str().ok())
        .map(str::trim)
    {
        let Some((o_host, o_port)) = parse_loopback_origin_url(origin) else {
            return false;
        };
        if !is_loopback_host(Some(&o_host)) {
            return false;
        }
        if let Some(host_hdr) = headers
            .get(axum::http::header::HOST)
            .and_then(|v| v.to_str().ok())
            .map(str::trim)
        {
            if let Some((h_host, h_port)) = parse_loopback_authority(host_hdr) {
                if !o_host.eq_ignore_ascii_case(&h_host)
                    || o_port.unwrap_or(80) != h_port.unwrap_or(80)
                {
                    return false;
                }
            } else {
                return false;
            }
        }
    }
    true
}

fn extract_bootstrap_cookie(headers: &HeaderMap) -> Option<&str> {
    for val in headers.get_all(axum::http::header::COOKIE) {
        let Ok(raw) = val.to_str() else { continue };
        for part in raw.split(';') {
            let trimmed = part.trim();
            if let Some(rest) = trimmed.strip_prefix(SESSION_BOOTSTRAP_COOKIE) {
                if let Some(tok) = rest.strip_prefix('=') {
                    let tok = tok.trim();
                    if !tok.is_empty() {
                        return Some(tok);
                    }
                }
            }
        }
    }
    None
}

fn extract_bearer_token(headers: &HeaderMap) -> Option<&str> {
    headers
        .get(axum::http::header::AUTHORIZATION)
        .and_then(|v| v.to_str().ok())
        .and_then(|auth| {
            let trimmed = auth.trim();
            trimmed
                .strip_prefix("Bearer ")
                .or_else(|| trimmed.strip_prefix("bearer "))
        })
        .map(str::trim)
        .filter(|s| !s.is_empty())
}

fn extract_bootstrap_query_token(uri: &axum::http::Uri) -> Option<(String, String)> {
    let query = uri.query()?;
    let mut found_token: Option<String> = None;
    let mut kept_pairs: Vec<&str> = Vec::new();
    for pair in query.split('&') {
        if pair.is_empty() {
            continue;
        }
        let (raw_key, raw_val) = match pair.split_once('=') {
            Some((k, v)) => (k, v),
            None => (pair, ""),
        };
        if raw_key == "token" {
            let plus_normalized = raw_val.replace('+', " ");
            let decoded = percent_decode_uri_path(&plus_normalized).unwrap_or_default();
            found_token = Some(decoded.trim().to_string());
        } else {
            kept_pairs.push(pair);
        }
    }
    let token = found_token?;
    let base_path = if uri.path() == "/phi" {
        "/phi/"
    } else {
        uri.path()
    };
    let redirect_location = if kept_pairs.is_empty() {
        base_path.to_string()
    } else {
        format!("{base_path}?{}", kept_pairs.join("&"))
    };
    Some((token, redirect_location))
}

fn is_workspace_session_authenticated(headers: &HeaderMap, server: &EvolveServer) -> bool {
    let expected = server.session_token();
    if headers
        .get(SESSION_HEADER)
        .and_then(|v| v.to_str().ok())
        .map(str::trim)
        .is_some_and(|tok| ct_session_token_eq(tok, expected))
    {
        return true;
    }
    if extract_bearer_token(headers).is_some_and(|tok| ct_session_token_eq(tok, expected)) {
        return true;
    }
    if is_same_origin_cookie_request(headers, server)
        && extract_bootstrap_cookie(headers).is_some_and(|tok| ct_session_token_eq(tok, expected))
    {
        return true;
    }
    false
}

fn apply_standard_security_headers(headers: &mut HeaderMap) {
    headers.insert(
        "content-security-policy",
        HeaderValue::from_static(CONTENT_SECURITY_POLICY),
    );
    headers.insert(
        "x-content-type-options",
        HeaderValue::from_static("nosniff"),
    );
    headers.insert("x-frame-options", HeaderValue::from_static("DENY"));
    headers.insert("referrer-policy", HeaderValue::from_static("no-referrer"));
    headers.insert(
        "permissions-policy",
        HeaderValue::from_static("camera=(), microphone=(), geolocation=()"),
    );
    headers.insert("cache-control", HeaderValue::from_static("no-store"));
}

fn append_bootstrap_session_cookie(headers: &mut HeaderMap, session_token: &str) {
    let cookie_str = format!(
        "{}={}; HttpOnly; SameSite=Strict; Path=/",
        SESSION_BOOTSTRAP_COOKIE, session_token
    );
    if let Ok(cookie_val) = HeaderValue::from_str(&cookie_str) {
        headers.append(axum::http::header::SET_COOKIE, cookie_val);
    }
}

async fn security_headers(
    State(server): State<Arc<EvolveServer>>,
    request: Request,
    next: Next,
) -> Response {
    let host = request
        .headers()
        .get("host")
        .and_then(|value| value.to_str().ok());
    let host_ok = if device_mesh::is_mesh_api_path(request.uri().path()) {
        is_allowed_mesh_host(host)
    } else {
        is_loopback_host(host)
    };
    if !host_ok {
        let mut resp = (
            StatusCode::FORBIDDEN,
            Json(json!({"error": "loopback host required (DNS-rebinding protection)"})),
        )
            .into_response();
        apply_standard_security_headers(resp.headers_mut());
        return resp;
    }

    let is_bootstrap_get =
        request.method() == axum::http::Method::GET && is_html_bootstrap_path(request.uri().path());

    // `OR-4` / `P1-5`: Never emit `Set-Cookie: selfware_evolve_session=...` on an unauthenticated
    // `GET /`, `GET /panel`, or `GET /phi`. Issue the HttpOnly bootstrap cookie ONLY when the
    // operator presents a valid `?token=<session_token>` (stripped via `303 See Other` redirect)
    // or is already authenticated via `Authorization: Bearer`, `X-Selfware-Session`, or a valid
    // same-origin `selfware_evolve_session` cookie.
    if is_bootstrap_get {
        if let Some((supplied_tok, clean_location)) = extract_bootstrap_query_token(request.uri()) {
            if !is_same_origin_cookie_request(request.headers(), &server)
                || !ct_session_token_eq(&supplied_tok, server.session_token())
            {
                let mut denied = (
                    StatusCode::UNAUTHORIZED,
                    Json(json!({"error": "invalid evolve session bootstrap token"})),
                )
                    .into_response();
                apply_standard_security_headers(denied.headers_mut());
                return denied;
            }
            let mut redirect_resp = StatusCode::SEE_OTHER.into_response();
            let hdrs = redirect_resp.headers_mut();
            if let Ok(loc_val) = HeaderValue::from_str(&clean_location) {
                hdrs.insert(axum::http::header::LOCATION, loc_val);
            }
            append_bootstrap_session_cookie(hdrs, server.session_token());
            apply_standard_security_headers(hdrs);
            return redirect_resp;
        }
    }

    let already_authenticated_bootstrap =
        is_bootstrap_get && is_workspace_session_authenticated(request.headers(), &server);
    let mut response = next.run(request).await;
    let status_allows_cookie =
        response.status() == StatusCode::OK || response.status().is_redirection();
    let headers = response.headers_mut();
    if already_authenticated_bootstrap && status_allows_cookie {
        append_bootstrap_session_cookie(headers, server.session_token());
    }
    apply_standard_security_headers(headers);
    response
}

fn required_path(params: &HashMap<String, String>) -> ApiResult<&str> {
    params
        .get("path")
        .map(String::as_str)
        .ok_or_else(|| bad_request("missing path query parameter"))
}

pub(super) fn require_session(headers: &HeaderMap, server: &EvolveServer) -> ApiResult<()> {
    let expected = server.session_token();

    if headers
        .get(SESSION_HEADER)
        .and_then(|value| value.to_str().ok())
        .map(str::trim)
        .is_some_and(|tok| ct_session_token_eq(tok, expected))
    {
        require_loopback_origin(headers, server)?;
        return Ok(());
    }

    if extract_bearer_token(headers).is_some_and(|tok| ct_session_token_eq(tok, expected)) {
        require_loopback_origin(headers, server)?;
        return Ok(());
    }

    if let Some(cookie_tok) = extract_bootstrap_cookie(headers) {
        if ct_session_token_eq(cookie_tok, expected) {
            if let Some(sec_site) = headers
                .get("sec-fetch-site")
                .and_then(|v| v.to_str().ok())
                .map(str::trim)
            {
                if !matches!(sec_site, "same-origin" | "none") {
                    return Err((
                        StatusCode::FORBIDDEN,
                        Json(
                            json!({ "error": "cross-origin cookie-authenticated request rejected" }),
                        ),
                    ));
                }
            }
            require_loopback_origin(headers, server)?;
            if !is_same_origin_cookie_request(headers, server) {
                return Err((
                    StatusCode::FORBIDDEN,
                    Json(json!({ "error": "cross-origin cookie-authenticated request rejected" })),
                ));
            }
            return Ok(());
        }
    }

    Err((
        StatusCode::UNAUTHORIZED,
        Json(json!({ "error": "missing or invalid evolve session token" })),
    ))
}

fn parse_loopback_authority(authority: &str) -> Option<(String, Option<u16>)> {
    if authority.is_empty() || authority.contains('@') {
        return None;
    }
    let (host, port_part) = if let Some(rest) = authority.strip_prefix('[') {
        let (v6, after) = rest.split_once(']')?;
        if !after.is_empty() && !after.starts_with(':') {
            return None;
        }
        (v6, after.strip_prefix(':'))
    } else if let Some((h, p)) = authority.split_once(':') {
        (h, Some(p))
    } else {
        (authority, None)
    };
    let port = match port_part {
        Some(p) => {
            if p.is_empty() || !p.chars().all(|c| c.is_ascii_digit()) {
                return None;
            }
            Some(p.parse::<u16>().ok()?)
        }
        None => None,
    };
    let host_lower = host.to_ascii_lowercase();
    if matches!(host_lower.as_str(), "127.0.0.1" | "localhost" | "::1") {
        Some((host_lower, port))
    } else {
        None
    }
}

fn parse_loopback_origin_url(raw: &str) -> Option<(String, Option<u16>)> {
    let trimmed = raw.trim();
    if trimmed.is_empty() || trimmed.eq_ignore_ascii_case("null") {
        return None;
    }
    let after_scheme = trimmed
        .strip_prefix("http://")
        .or_else(|| trimmed.strip_prefix("HTTP://"))?;
    let authority = after_scheme.split(['/', '?', '#']).next().unwrap_or("");
    parse_loopback_authority(authority)
}

pub(super) fn require_loopback_origin(headers: &HeaderMap, server: &EvolveServer) -> ApiResult<()> {
    let bound_port = server.bound_port.load(std::sync::atomic::Ordering::Acquire);
    let host_port: Option<Option<u16>> = match headers.get("host") {
        Some(val) => {
            let Ok(raw_host) = val.to_str() else {
                return Err((
                    StatusCode::FORBIDDEN,
                    Json(json!({ "error": "invalid non-ASCII `host` header" })),
                ));
            };
            let Some((_, port_opt)) = parse_loopback_authority(raw_host.trim()) else {
                return Err((
                    StatusCode::FORBIDDEN,
                    Json(json!({ "error": "loopback `host` header required" })),
                ));
            };
            Some(port_opt)
        }
        None => None,
    };

    for header_name in ["origin", "referer"] {
        if let Some(value) = headers.get(header_name) {
            let Ok(raw) = value.to_str() else {
                return Err((
                    StatusCode::FORBIDDEN,
                    Json(json!({ "error": format!("invalid non-ASCII `{header_name}` header") })),
                ));
            };
            let Some((_, origin_port)) = parse_loopback_origin_url(raw) else {
                return Err((
                    StatusCode::FORBIDDEN,
                    Json(json!({
                        "error": format!("cross-origin `{header_name}` rejected (loopback required)")
                    })),
                ));
            };
            let effective_origin_port = origin_port.unwrap_or(80);
            if let Some(req_port_opt) = host_port {
                let effective_req_port = req_port_opt.unwrap_or(80);
                if effective_origin_port != effective_req_port {
                    return Err((
                        StatusCode::FORBIDDEN,
                        Json(json!({
                            "error": format!(
                                "cross-port `{header_name}` rejected (port {effective_origin_port} != Host port {effective_req_port})"
                            )
                        })),
                    ));
                }
            } else if bound_port != 0 && effective_origin_port != bound_port {
                return Err((
                    StatusCode::FORBIDDEN,
                    Json(json!({
                        "error": format!(
                            "cross-port `{header_name}` rejected (port {effective_origin_port} != server port {bound_port})"
                        )
                    })),
                ));
            }
        }
    }
    Ok(())
}

fn graph_revision(graph: &Graph) -> Result<String> {
    Ok(format!("{:x}", Sha256::digest(serde_json::to_vec(graph)?)))
}

fn merge_derived_with_ontology(mut derived: Graph, persisted: Graph) -> Graph {
    let mut ids: HashSet<String> = derived.nodes.iter().map(|node| node.id.clone()).collect();
    let persisted_node_ids: HashSet<String> = persisted
        .nodes
        .iter()
        .filter(|node| matches!(node.layer, NodeLayer::Concept | NodeLayer::Preset))
        .map(|node| node.id.clone())
        .collect();
    for mut node in persisted
        .nodes
        .into_iter()
        .filter(|node| matches!(node.layer, NodeLayer::Concept | NodeLayer::Preset))
    {
        // Concept and Preset nodes are abstract ontology entries, never backed
        // by files on disk. Clearing `path` prevents persisted ontology files
        // from smuggling arbitrary host paths into file-reading graph walks.
        node.path = None;
        if ids.insert(node.id.clone()) {
            derived.nodes.push(node);
        }
    }
    derived.nodes.sort_by(|left, right| left.id.cmp(&right.id));

    let valid_ids: HashSet<&str> = derived.nodes.iter().map(|node| node.id.as_str()).collect();
    for edge in persisted.edges.into_iter().filter(|edge| {
        valid_ids.contains(edge.from.as_str())
            && valid_ids.contains(edge.to.as_str())
            && (persisted_node_ids.contains(&edge.from) || persisted_node_ids.contains(&edge.to))
    }) {
        let duplicate = derived.edges.iter().any(|current| {
            current.from == edge.from
                && current.to == edge.to
                && current.edge_type == edge.edge_type
        });
        if !duplicate {
            derived.edges.push(edge);
        }
    }
    derived
}

fn bad_request(message: impl Into<String>) -> ApiError {
    (
        StatusCode::BAD_REQUEST,
        Json(json!({ "error": message.into() })),
    )
}

fn unprocessable(value: Value) -> ApiError {
    (StatusCode::UNPROCESSABLE_ENTITY, Json(value))
}

/// Map a grounded-review failure: typed protocol failures (spec §2.1) become
/// 422 with the spec body verbatim; anything else stays an untyped 500.
fn review_error(error: anyhow::Error) -> ApiError {
    match error
        .chain()
        .find_map(|c| c.downcast_ref::<ReviewProtocolError>())
    {
        Some(protocol) => unprocessable(protocol.body()),
        None => internal_error(error),
    }
}

fn context_overflow_error(
    assistant: &GroundedAssistant,
    question: &str,
    orientation: Option<&str>,
    probe_line: Option<super::assistant::GroundingEvidence>,
) -> ApiError {
    let probe: Vec<super::assistant::GroundingEvidence> = probe_line.into_iter().collect();
    if let Ok(messages) = super::assistant::build_review_messages(question, &probe, orientation) {
        if let Err(err) = assistant.verify_prompt_fits_window(&messages) {
            return review_error(anyhow::Error::new(err));
        }
    }
    let min_overflow = assistant
        .context_length()
        .saturating_sub(assistant.effective_max_tokens())
        .saturating_add(1);
    let prompt_tokens = super::assistant::build_review_messages(question, &probe, orientation)
        .ok()
        .map(|messages| {
            crate::api::estimate_request_message_tokens(
                &messages,
                crate::api::ThinkingMode::Disabled,
            )
        })
        .unwrap_or(min_overflow)
        .max(min_overflow);
    review_error(anyhow::Error::new(ReviewProtocolError::ContextOverflow {
        prompt_tokens,
        max_tokens: assistant.effective_max_tokens(),
        context_length: assistant.context_length(),
    }))
}

fn conflict(message: impl Into<String>) -> ApiError {
    (
        StatusCode::CONFLICT,
        Json(json!({ "error": message.into() })),
    )
}

fn not_found(message: impl Into<String>) -> ApiError {
    (
        StatusCode::NOT_FOUND,
        Json(json!({ "error": message.into() })),
    )
}

fn internal_error(error: impl std::fmt::Display) -> ApiError {
    (
        StatusCode::INTERNAL_SERVER_ERROR,
        Json(json!({ "error": error.to_string() })),
    )
}

/// Map a spawn_blocking JoinError without leaking the panic payload — tokio's
/// Display includes the panic message, which is unreviewed internals and must
/// not reach API clients (AGENTS.md §3). The full error stays in the log.
fn join_error(error: tokio::task::JoinError) -> ApiError {
    tracing::error!("background task failed: {error}");
    internal_error("background task failed")
}

fn bad_action_error(error: impl std::fmt::Display) -> ApiError {
    bad_request(error.to_string())
}

fn document_read_error(error: impl std::fmt::Display) -> ApiError {
    let message = error.to_string();
    if message.contains("does not exist") {
        not_found(message)
    } else if message.contains("rejected")
        || message.contains("allowed root")
        || message.contains("regular file")
        || message.contains("read limit")
        || message.contains("supported repository source set")
    {
        bad_request(message)
    } else {
        internal_error(message)
    }
}

fn document_write_error(error: impl std::fmt::Display) -> ApiError {
    let message = error.to_string();
    if message.contains("stale write") {
        (StatusCode::CONFLICT, Json(json!({ "error": message })))
    } else if message.contains("rejected")
        || message.contains("allowed root")
        || message.contains("regular file")
        || message.contains("supported repository source set")
    {
        bad_request(message)
    } else {
        internal_error(message)
    }
}

/// UI fallback for the evolve workspace. DEV OVERRIDE: when the operator
/// names a source checkout's web dir (`SELFWARE_EVOLVE_WEB_DIR`) and it exists
/// on disk, serve from it directly so UI iteration doesn't need rebuilds.
/// Otherwise serve the assets embedded in the binary — release artifacts ship
/// only binary + docs, so `src/evolve/web` doesn't exist at runtime there and
/// a disk-only fallback 404s / and /app.js.
fn with_web_fallback<S>(router: Router<S>, web_dir: &Path) -> Router<S>
where
    S: Clone + Send + Sync + 'static,
{
    if web_dir.is_dir() {
        let base = web_dir.to_path_buf();
        router.fallback(move |uri: axum::http::Uri| {
            let base = base.clone();
            async move { serve_disk_web_asset(&base, uri.path()).await }
        })
    } else {
        router.fallback(embedded_web)
    }
}

fn percent_decode_uri_path(path: &str) -> Option<String> {
    let bytes = path.as_bytes();
    let mut out = Vec::with_capacity(bytes.len());
    let mut i = 0;
    while i < bytes.len() {
        if bytes[i] == b'%' {
            if i + 2 >= bytes.len() {
                return None;
            }
            let hi = (bytes[i + 1] as char).to_digit(16)?;
            let lo = (bytes[i + 2] as char).to_digit(16)?;
            out.push(((hi << 4) | lo) as u8);
            i += 3;
        } else {
            out.push(bytes[i]);
            i += 1;
        }
    }
    String::from_utf8(out).ok()
}

fn disk_web_mime_type(path: &Path) -> &'static str {
    match path
        .extension()
        .and_then(|ext| ext.to_str())
        .map(|ext| ext.to_ascii_lowercase())
        .as_deref()
    {
        Some("html" | "htm") => "text/html; charset=utf-8",
        Some("js" | "mjs") => "text/javascript; charset=utf-8",
        Some("css") => "text/css; charset=utf-8",
        Some("json" | "map") => "application/json",
        Some("svg") => "image/svg+xml",
        Some("png") => "image/png",
        Some("jpg" | "jpeg") => "image/jpeg",
        Some("gif") => "image/gif",
        Some("webp") => "image/webp",
        Some("ico") => "image/x-icon",
        Some("woff2") => "font/woff2",
        Some("woff") => "font/woff",
        Some("ttf") => "font/ttf",
        Some("wasm") => "application/wasm",
        Some("txt" | "md" | "dict") => "text/plain; charset=utf-8",
        None if path
            .file_name()
            .and_then(|n| n.to_str())
            .is_some_and(|n| n.to_ascii_uppercase().contains("LICENSE")) =>
        {
            "text/plain; charset=utf-8"
        }
        _ => "application/octet-stream",
    }
}

async fn serve_disk_web_asset(base: &Path, raw_path: &str) -> Response {
    if raw_path.contains('\0')
        || raw_path.contains('\\')
        || raw_path.split('/').any(|seg| seg == "..")
    {
        return (StatusCode::FORBIDDEN, "forbidden").into_response();
    }
    let Some(decoded) = percent_decode_uri_path(raw_path) else {
        return (StatusCode::BAD_REQUEST, "malformed URI path").into_response();
    };
    if decoded.contains('\0') || decoded.contains('\\') || decoded.split('/').any(|seg| seg == "..")
    {
        return (StatusCode::FORBIDDEN, "forbidden").into_response();
    }

    let normalized = match decoded.as_str() {
        "/panel" | "/panel/" => "/panel.html".to_string(),
        _ => decoded,
    };

    let Ok(canon_base) = tokio::fs::canonicalize(base).await else {
        return (StatusCode::NOT_FOUND, "not found").into_response();
    };

    let mut candidate = canon_base.clone();
    for seg in normalized.split('/') {
        if seg.is_empty() || seg == "." {
            continue;
        }
        if seg == ".." || seg.contains('\0') || seg.contains('\\') {
            return (StatusCode::FORBIDDEN, "forbidden").into_response();
        }
        let mut comps = Path::new(seg).components();
        if !matches!(comps.next(), Some(std::path::Component::Normal(_))) || comps.next().is_some()
        {
            return (StatusCode::FORBIDDEN, "forbidden").into_response();
        }
        candidate.push(seg);
        let Ok(sym_meta) = tokio::fs::symlink_metadata(&candidate).await else {
            return (StatusCode::NOT_FOUND, "not found").into_response();
        };
        if sym_meta.file_type().is_symlink() {
            let Ok(canon_step) = tokio::fs::canonicalize(&candidate).await else {
                return (StatusCode::NOT_FOUND, "not found").into_response();
            };
            if !canon_step.starts_with(&canon_base) {
                return (StatusCode::FORBIDDEN, "forbidden").into_response();
            }
            candidate = canon_step;
        }
    }

    let Ok(meta) = tokio::fs::metadata(&candidate).await else {
        return (StatusCode::NOT_FOUND, "not found").into_response();
    };
    if meta.is_dir() {
        candidate.push("index.html");
    }

    if tokio::fs::symlink_metadata(&candidate).await.is_err() {
        return (StatusCode::NOT_FOUND, "not found").into_response();
    }
    let Ok(canon_target) = tokio::fs::canonicalize(&candidate).await else {
        return (StatusCode::NOT_FOUND, "not found").into_response();
    };
    if !canon_target.starts_with(&canon_base) {
        return (StatusCode::FORBIDDEN, "forbidden").into_response();
    }
    let Ok(target_meta) = tokio::fs::metadata(&canon_target).await else {
        return (StatusCode::NOT_FOUND, "not found").into_response();
    };
    if !target_meta.is_file() {
        return (StatusCode::NOT_FOUND, "not found").into_response();
    }

    let Ok(bytes) = tokio::fs::read(&canon_target).await else {
        return (StatusCode::NOT_FOUND, "not found").into_response();
    };
    let mime = disk_web_mime_type(&candidate);
    ([(axum::http::header::CONTENT_TYPE, mime)], bytes).into_response()
}

/// The embedded asset map: path → (bytes, mime), compiled into the binary via
/// `include_str!`/`include_bytes!`. d3 and lucide are REQUIRED by index.html
/// for the core UI (graph + icons), so they're embedded; vendor/monaco (12 MB,
/// 114 files, editor-only) is NOT — editor mode requires a source checkout
/// named by `SELFWARE_EVOLVE_WEB_DIR` (the dev override then serves it from
/// disk); embedded-mode requests for other vendor paths get a 404 with an
/// honest note.
fn embedded_asset(path: &str) -> Option<(&'static [u8], &'static str)> {
    Some(match path {
        "/" | "/index.html" => (
            include_str!("web/index.html").as_bytes(),
            "text/html; charset=utf-8",
        ),
        "/app.js" => (
            include_str!("web/app.js").as_bytes(),
            "text/javascript; charset=utf-8",
        ),
        "/phi_friction_client.js" => (
            include_str!("web/phi_friction_client.js").as_bytes(),
            "text/javascript; charset=utf-8",
        ),
        "/style.css" => (
            include_str!("web/style.css").as_bytes(),
            "text/css; charset=utf-8",
        ),
        "/editor.html" => (
            include_str!("web/editor.html").as_bytes(),
            "text/html; charset=utf-8",
        ),
        "/panel" | "/panel/" | "/panel.html" => (
            include_str!("web/panel.html").as_bytes(),
            "text/html; charset=utf-8",
        ),
        "/panel.js" => (
            include_str!("web/panel.js").as_bytes(),
            "text/javascript; charset=utf-8",
        ),
        "/panel.css" => (
            include_str!("web/panel.css").as_bytes(),
            "text/css; charset=utf-8",
        ),
        "/phi/" | "/phi/index.html" => (
            include_str!("web/phi/index.html").as_bytes(),
            "text/html; charset=utf-8",
        ),
        "/phi/app.js" => (
            include_str!("web/phi/app.js").as_bytes(),
            "text/javascript; charset=utf-8",
        ),
        "/phi/phi_activity.js" => (
            include_str!("web/phi/phi_activity.js").as_bytes(),
            "text/javascript; charset=utf-8",
        ),
        "/phi/phi_rig.js" => (
            include_str!("web/phi/phi_rig.js").as_bytes(),
            "text/javascript; charset=utf-8",
        ),
        "/phi/phi_agent.js" => (
            include_str!("web/phi/phi_agent.js").as_bytes(),
            "text/javascript; charset=utf-8",
        ),
        "/phi/phi_viseme.js" => (
            include_str!("web/phi/phi_viseme.js").as_bytes(),
            "text/javascript; charset=utf-8",
        ),
        "/phi/scenarios.html" => (
            include_str!("web/phi/scenarios.html").as_bytes(),
            "text/html; charset=utf-8",
        ),
        "/phi/gallery.html" => (
            include_str!("web/phi/gallery.html").as_bytes(),
            "text/html; charset=utf-8",
        ),
        "/phi/phi_presence.js" => (
            include_str!("web/phi/phi_presence.js").as_bytes(),
            "text/javascript; charset=utf-8",
        ),
        "/phi/phi_mediator.js" => (
            include_str!("web/phi/phi_mediator.js").as_bytes(),
            "text/javascript; charset=utf-8",
        ),
        "/phi/phi_steward.js" => (
            include_str!("web/phi/phi_steward.js").as_bytes(),
            "text/javascript; charset=utf-8",
        ),
        "/phi/phi_sound.js" => (
            include_str!("web/phi/phi_sound.js").as_bytes(),
            "text/javascript; charset=utf-8",
        ),
        "/phi/phi_fox.js" => (
            include_str!("web/phi/phi_fox.js").as_bytes(),
            "text/javascript; charset=utf-8",
        ),
        "/phi/phi_expression.js" => (
            include_str!("web/phi/phi_expression.js").as_bytes(),
            "text/javascript; charset=utf-8",
        ),
        "/phi/phi_state.js" => (
            include_str!("web/phi/phi_state.js").as_bytes(),
            "text/javascript; charset=utf-8",
        ),
        "/phi/phi_formant.js" => (
            include_str!("web/phi/phi_formant.js").as_bytes(),
            "text/javascript; charset=utf-8",
        ),
        "/phi/phi_speech_client.js" => (
            include_str!("web/phi/phi_speech_client.js").as_bytes(),
            "text/javascript; charset=utf-8",
        ),
        "/phi/phi_focus.js" => (
            include_str!("web/phi/phi_focus.js").as_bytes(),
            "text/javascript; charset=utf-8",
        ),
        "/phi/phi_workspace.js" => (
            include_str!("web/phi/phi_workspace.js").as_bytes(),
            "text/javascript; charset=utf-8",
        ),
        "/phi/phi_examples.js" => (
            include_str!("web/phi/phi_examples.js").as_bytes(),
            "text/javascript; charset=utf-8",
        ),
        "/phi/phi_friction.js" => (
            include_str!("web/phi/phi_friction.js").as_bytes(),
            "text/javascript; charset=utf-8",
        ),
        "/phi/phi_friction_monitor.js" => (
            include_str!("web/phi/phi_friction_monitor.js").as_bytes(),
            "text/javascript; charset=utf-8",
        ),
        "/phi/phi_friction_ui.js" => (
            include_str!("web/phi/phi_friction_ui.js").as_bytes(),
            "text/javascript; charset=utf-8",
        ),
        "/phi/phi_bot.js" => (
            include_str!("web/phi/phi_bot.js").as_bytes(),
            "text/javascript; charset=utf-8",
        ),
        "/phi/style.css" => (
            include_str!("web/phi/style.css").as_bytes(),
            "text/css; charset=utf-8",
        ),
        "/phi/assets/fox_phi_portrait.jpg" => (
            include_bytes!("web/phi/assets/fox_phi_portrait.jpg").as_slice(),
            "image/jpeg",
        ),
        "/phi/assets/fox_phi_banner.jpg" => (
            include_bytes!("web/phi/assets/fox_phi_banner.jpg").as_slice(),
            "image/jpeg",
        ),
        "/phi/assets/selfware-seal.png" => (
            include_bytes!("web/phi/assets/selfware-seal.png").as_slice(),
            "image/png",
        ),
        "/favicon.ico" | "/favicon.png" | "/phi/assets/favicon-64.png" => (
            include_bytes!("web/phi/assets/favicon-64.png").as_slice(),
            "image/png",
        ),
        "/phi/assets/cmudict.dict" => (
            include_bytes!("web/phi/assets/cmudict.dict").as_slice(),
            "text/plain; charset=utf-8",
        ),
        "/phi/assets/CMUDICT-LICENSE" => (
            include_bytes!("web/phi/assets/CMUDICT-LICENSE").as_slice(),
            "text/plain; charset=utf-8",
        ),
        "/phi/assets/cmudict-provenance.json" => (
            include_str!("web/phi/assets/cmudict-provenance.json").as_bytes(),
            "application/json",
        ),
        "/vendor/d3/d3.min.js" => (
            include_bytes!("web/vendor/d3/d3.min.js").as_slice(),
            "text/javascript; charset=utf-8",
        ),
        "/vendor/lucide/lucide.min.js" => (
            include_bytes!("web/vendor/lucide/lucide.min.js").as_slice(),
            "text/javascript; charset=utf-8",
        ),
        _ => return None,
    })
}

/// Fallback handler serving the embedded UI assets (release-binary mode).
async fn embedded_web(uri: axum::http::Uri) -> Response {
    if uri.path() == "/phi" {
        return axum::response::Redirect::permanent("/phi/").into_response();
    }
    match embedded_asset(uri.path()) {
        Some((body, mime)) => ([(axum::http::header::CONTENT_TYPE, mime)], body).into_response(),
        None => (
            StatusCode::NOT_FOUND,
            "not found (monaco editor assets are served only from a source checkout via SELFWARE_EVOLVE_WEB_DIR)",
        )
            .into_response(),
    }
}

#[cfg(test)]
#[path = "../../tests/unit/evolve/server_web_test.rs"]
mod server_web_test;

#[cfg(test)]
mod window_overflow_and_packing_tests {
    use super::*;
    use axum::body::Body;
    use axum::http::Request;
    use tower::ServiceExt;

    async fn post_authed(server: &EvolveServer, uri: &str, payload: Value) -> (StatusCode, Value) {
        let req = Request::builder()
            .method("POST")
            .uri(uri)
            .header("content-type", "application/json")
            .header(SESSION_HEADER, server.session_token())
            .body(Body::from(serde_json::to_vec(&payload).unwrap()))
            .unwrap();
        let resp = server.router().oneshot(req).await.unwrap();
        let status = resp.status();
        let bytes = axum::body::to_bytes(resp.into_body(), usize::MAX)
            .await
            .unwrap();
        let body: Value = serde_json::from_slice(&bytes).unwrap();
        (status, body)
    }

    #[tokio::test]
    async fn review_and_task_return_422_on_one_line_window_overflow_and_400_on_empty_eligible_file()
    {
        let dir = tempfile::tempdir().unwrap();
        std::fs::create_dir_all(dir.path().join("src")).unwrap();
        let huge_one_liner = format!(
            "pub fn huge_one_line() {{ let s = \"{}\"; }}\n",
            "window_overflow_token_block ".repeat(1_100)
        );
        std::fs::write(dir.path().join("src/overflow.rs"), &huge_one_liner).unwrap();
        std::fs::write(dir.path().join("src/empty.rs"), "").unwrap();

        let graph = Graph {
            nodes: vec![
                super::super::Node::code("crate::overflow", "src/overflow.rs"),
                super::super::Node::code("crate::empty", "src/empty.rs"),
            ],
            edges: vec![],
        };
        let tight_cfg = Config {
            context_length: 2_048,
            max_tokens: 512,
            ..Default::default()
        };
        let server = EvolveServer::with_config(graph, dir.path(), &tight_cfg).unwrap();
        let overflow_doc = server.ide.read_document("src/overflow.rs").unwrap();
        let empty_doc = server.ide.read_document("src/empty.rs").unwrap();

        // 1. assistant_review_handler: 1-line overflow returns 422 review_context_overflow.
        let (rev_status, rev_body) = post_authed(
            &server,
            "/api/assistant/review",
            json!({
                "path": "src/overflow.rs",
                "expected_hash": overflow_doc.hash,
                "question": "Review this one-line file",
                "scope": "selected_document"
            }),
        )
        .await;
        assert_eq!(rev_status, StatusCode::UNPROCESSABLE_ENTITY, "{rev_body}");
        assert_eq!(rev_body["error"], "review_context_overflow");
        assert!(
            rev_body["prompt_tokens"].as_u64().unwrap() + rev_body["max_tokens"].as_u64().unwrap()
                > rev_body["context_length"].as_u64().unwrap(),
            "422 payload must report overflowing token sum: {rev_body}"
        );

        // Truly empty document still returns 400.
        let (empty_rev_status, empty_rev_body) = post_authed(
            &server,
            "/api/assistant/review",
            json!({
                "path": "src/empty.rs",
                "expected_hash": empty_doc.hash,
                "question": "Review empty file",
                "scope": "selected_document"
            }),
        )
        .await;
        assert_eq!(
            empty_rev_status,
            StatusCode::BAD_REQUEST,
            "{empty_rev_body}"
        );

        // 2. assistant_task_handler: 1-line overflow returns 422 review_context_overflow.
        let (task_status, task_body) = post_authed(
            &server,
            "/api/assistant/task",
            json!({
                "kind": "understand",
                "target": "src/overflow.rs",
                "question": "Review this one-line file",
                "orient": false
            }),
        )
        .await;
        assert_eq!(task_status, StatusCode::UNPROCESSABLE_ENTITY, "{task_body}");
        assert_eq!(task_body["error"], "review_context_overflow");

        // Truly empty task target still returns 400.
        let (empty_task_status, empty_task_body) = post_authed(
            &server,
            "/api/assistant/task",
            json!({
                "kind": "understand",
                "target": "src/empty.rs",
                "question": "Review empty file",
                "orient": false
            }),
        )
        .await;
        assert_eq!(
            empty_task_status,
            StatusCode::BAD_REQUEST,
            "{empty_task_body}"
        );
    }

    #[test]
    fn active_context_packs_later_chunk_of_same_doc_and_blocks_later_file_after_overflow() {
        let dir = tempfile::tempdir().unwrap();
        std::fs::create_dir_all(dir.path().join("src")).unwrap();

        let mut primary_lines = Vec::with_capacity(55);
        for i in 1..=8 {
            primary_lines.push(format!("pub fn primary_head_{i}() {{}}"));
        }
        primary_lines.push(format!(
            "pub const MONSTER: &str = \"{}\";",
            "oversized_inline_literal ".repeat(1_200)
        ));
        for i in 10..=40 {
            primary_lines.push(format!("pub fn primary_mid_{i}() {{}}"));
        }
        for i in 41..=52 {
            primary_lines.push(format!("pub fn primary_tail_{i}() {{}}"));
        }
        let primary_src = format!("{}\n", primary_lines.join("\n"));
        let neighbor_src = "pub fn neighbor_should_not_steal_slack() {}\n";
        std::fs::write(dir.path().join("src/primary.rs"), &primary_src).unwrap();
        std::fs::write(dir.path().join("src/neighbor.rs"), neighbor_src).unwrap();

        let graph = Graph {
            nodes: vec![
                super::super::Node::code("crate::primary", "src/primary.rs"),
                super::super::Node::code("crate::neighbor", "src/neighbor.rs"),
            ],
            edges: vec![super::super::Edge {
                from: "crate::primary".to_string(),
                to: "crate::neighbor".to_string(),
                edge_type: super::super::EdgeType::DependsOn,
            }],
        };
        let cfg = Config {
            context_length: 3_072,
            max_tokens: 512,
            ..Default::default()
        };
        let server = EvolveServer::with_config(graph, dir.path(), &cfg).unwrap();
        let selected = server.ide.read_document("src/primary.rs").unwrap();
        let context = server.context_summary().unwrap();

        let sel = select_review_evidence_with_question(
            &server,
            &context,
            selected,
            ReviewScope::ActiveContext,
            "Review primary invariants.",
        )
        .unwrap();

        assert!(!sel.complete, "omitted lines must keep complete=false");
        assert!(!sel.window_overflow);
        assert!(
            sel.evidence.len() >= 2,
            "chunk 2 of primary.rs must be packed after chunk 1's oversized line: {:?}",
            sel.evidence
        );
        assert_eq!(sel.evidence[0].path, "src/primary.rs");
        assert_eq!(sel.evidence[0].end_line, 8);
        assert_eq!(sel.evidence[1].path, "src/primary.rs");
        assert_eq!(sel.evidence[1].start_line, 41);
        assert!(
            sel.evidence.iter().all(|c| c.path == "src/primary.rs"),
            "later neighbor.rs must not consume slack after primary.rs overflowed: {:?}",
            sel.evidence
        );
        assert!(sel.omitted_files.contains(&"src/primary.rs".to_string()));
        assert!(sel.omitted_files.contains(&"src/neighbor.rs".to_string()));
    }

    #[tokio::test]
    async fn evolve_router_mounts_device_mesh_with_lan_surface_isolation_and_oneshot_compat() {
        use axum::extract::ConnectInfo;
        use std::net::SocketAddr;

        let dir = tempfile::tempdir().unwrap();
        std::fs::create_dir_all(dir.path().join("src")).unwrap();
        let server = EvolveServer::for_project(Graph::default(), dir.path()).unwrap();

        // 1. In-process oneshot without ConnectInfo still serves workspace routes as loopback.
        let ws_req = Request::builder()
            .method("GET")
            .uri("/api/graph")
            .body(Body::empty())
            .unwrap();
        let ws_resp = server.router().oneshot(ws_req).await.unwrap();
        assert_eq!(ws_resp.status(), StatusCode::OK);

        // 2. Non-loopback LAN peer is isolated from non-/api/mesh/* routes (403 lan_surface_isolated).
        let lan_peer: SocketAddr = "192.168.1.42:55100".parse().unwrap();
        let mut lan_ws_req = Request::builder()
            .method("GET")
            .uri("/api/workspace")
            .header("host", "192.168.1.5:7777")
            .body(Body::empty())
            .unwrap();
        lan_ws_req.extensions_mut().insert(ConnectInfo(lan_peer));
        let lan_ws_resp = server.router().oneshot(lan_ws_req).await.unwrap();
        assert_eq!(lan_ws_resp.status(), StatusCode::FORBIDDEN);
        let lan_ws_bytes = axum::body::to_bytes(lan_ws_resp.into_body(), usize::MAX)
            .await
            .unwrap();
        let lan_ws_json: Value = serde_json::from_slice(&lan_ws_bytes).unwrap();
        assert_eq!(lan_ws_json["error"], "lan_surface_isolated");

        // 3. Public DNS-rebound Host header is rejected 403 even on /api/mesh/*.
        let rebound_req = Request::builder()
            .method("POST")
            .uri("/api/mesh/pair")
            .header("host", "evil.example:7777")
            .header("content-type", "application/json")
            .body(Body::from("{}"))
            .unwrap();
        let rebound_resp = server.router().oneshot(rebound_req).await.unwrap();
        assert_eq!(rebound_resp.status(), StatusCode::FORBIDDEN);

        // 4. Valid LAN peer can pair against /api/mesh/pair with LAN Host header.
        let bootstrap = server
            .mesh_hub()
            .try_bootstrap_for_endpoint("https://192.168.1.5:7777")
            .expect("LAN https bootstrap");
        let ts_ms = std::time::SystemTime::now()
            .duration_since(std::time::UNIX_EPOCH)
            .unwrap()
            .as_millis() as u64;
        let dev_seed = [0x61u8; 32];
        let dev_pk = device_mesh::ed25519_public_key(&dev_seed);
        let dev_pk_hex = hex::encode(dev_pk);
        let totp = bootstrap.totp_code_at(ts_ms);
        let transcript =
            device_mesh::build_pair_transcript("seeker-lan-1", &dev_pk_hex, &totp, ts_ms);
        let mac = device_mesh::hmac_sha256(bootstrap.shared_secret(), transcript.as_bytes());
        let sig = device_mesh::ed25519_sign(&dev_seed, transcript.as_bytes());
        let pair_payload = json!({
            "device_id": "seeker-lan-1",
            "device_name": "Solana Seeker",
            "platform": "seeker",
            "device_public_key_hex": dev_pk_hex,
            "totp_code": totp,
            "timestamp_ms": ts_ms,
            "hmac_hex": hex::encode(mac),
            "device_signature_hex": hex::encode(sig),
        });
        let mut pair_req = Request::builder()
            .method("POST")
            .uri("/api/mesh/pair")
            .header("host", "192.168.1.5:7777")
            .header("content-type", "application/json")
            .body(Body::from(serde_json::to_vec(&pair_payload).unwrap()))
            .unwrap();
        pair_req.extensions_mut().insert(ConnectInfo(lan_peer));
        let pair_resp = server.router().oneshot(pair_req).await.unwrap();
        assert_eq!(pair_resp.status(), StatusCode::OK);
        assert_eq!(server.mesh_hub().list_paired_devices().len(), 1);
    }

    #[tokio::test]
    async fn review_and_assistant_queues_enforce_429_active_caps_and_fifo_terminal_eviction() {
        let mut jobs: HashMap<String, ReviewJob> = HashMap::new();
        let now = std::time::Instant::now();

        // 1. Active non-terminal cap (`MAX_ACTIVE_REVIEW_RUNS = 16`) rejects excess jobs with 429.
        for idx in 0..MAX_ACTIVE_REVIEW_RUNS {
            enqueue_review_job_into(&mut jobs, format!("active-{idx}"), now, idx as u64 + 1)
                .expect("active job within cap must succeed");
        }
        let (busy_status, Json(busy_body)) =
            enqueue_review_job_into(&mut jobs, "active-overflow".to_string(), now, 999)
                .expect_err("17th active review job must return 429");
        assert_eq!(busy_status, StatusCode::TOO_MANY_REQUESTS);
        assert_eq!(busy_body["error"], "review_queue_busy");

        // 2. Mark all but one job terminal and insert past `MAX_RETAINED_REVIEW_RUNS = 256`:
        //    oldest terminal jobs are evicted FIFO while the active job stays retained.
        for idx in 1..MAX_ACTIVE_REVIEW_RUNS {
            jobs.get_mut(&format!("active-{idx}")).unwrap().status = ReviewJobStatus::Done {
                result: json!({"ok": true}),
            };
        }
        for idx in MAX_ACTIVE_REVIEW_RUNS..(MAX_RETAINED_REVIEW_RUNS + 20) {
            let jid = format!("term-{idx:04}");
            enqueue_review_job_into(&mut jobs, jid.clone(), now, idx as u64 + 1).unwrap();
            jobs.get_mut(&jid).unwrap().status = ReviewJobStatus::Failed {
                error: "err".to_string(),
                error_detail: json!({"error": "err"}),
            };
        }
        assert_eq!(jobs.len(), MAX_RETAINED_REVIEW_RUNS);
        assert!(
            jobs.contains_key("active-0"),
            "active Queued job must never be evicted by terminal insertions"
        );
        assert!(
            !jobs.contains_key("active-1"),
            "oldest terminal job (seq=2) must be evicted FIFO"
        );
        assert!(
            jobs.contains_key(&format!("term-{:04}", MAX_RETAINED_REVIEW_RUNS + 19)),
            "newest terminal job must be retained"
        );

        // 3. `assistant_task_permits` rejects concurrent requests above `MAX_ACTIVE_ASSISTANT_TASKS`
        //    with HTTP 429 (`assistant_queue_busy`).
        let dir = tempfile::tempdir().unwrap();
        std::fs::create_dir_all(dir.path().join("src")).unwrap();
        let server = EvolveServer::for_project(Graph::default(), dir.path()).unwrap();
        let mut permits = Vec::new();
        for _ in 0..MAX_ACTIVE_ASSISTANT_TASKS {
            permits.push(server.try_acquire_assistant_task_permit().unwrap());
        }
        let (task_status, Json(task_body)) = server
            .try_acquire_assistant_task_permit()
            .expect_err("17th concurrent assistant task must return 429");
        assert_eq!(task_status, StatusCode::TOO_MANY_REQUESTS);
        assert_eq!(task_body["error"], "assistant_queue_busy");
        drop(permits);

        #[cfg(feature = "self-improvement")]
        {
            let busy_apply = anyhow::Error::new(super::super::apply::ApplyError::Busy {
                active_runs: 1,
                max_active_runs: 1,
                reason: "an apply run is already executing".to_string(),
            });
            let (apply_status, Json(apply_body)) = apply_spawn_error(busy_apply);
            assert_eq!(apply_status, StatusCode::TOO_MANY_REQUESTS);
            assert_eq!(apply_body["error"], "apply_queue_busy");
        }
    }

    #[tokio::test]
    async fn over_capacity_grounded_review_and_grounded_model_chat_return_429_before_reading_files()
    {
        let dir = tempfile::tempdir().unwrap();
        std::fs::create_dir_all(dir.path().join("src")).unwrap();
        let server = EvolveServer::for_project(Graph::default(), dir.path()).unwrap();

        // 1. Saturate `review_jobs` with `MAX_ACTIVE_REVIEW_RUNS` active jobs, then send
        //    `POST /api/assistant/review` targeting `"src/never_created_or_read.rs"`.
        //    If `read_document` ran before queue admission, this would fail with 404 Not Found
        //    instead of 429 Too Many Requests!
        {
            let mut jobs = server.review_jobs.lock().await;
            let now = std::time::Instant::now();
            for idx in 0..MAX_ACTIVE_REVIEW_RUNS {
                enqueue_review_job_into(&mut jobs, format!("busy-rev-{idx}"), now, idx as u64 + 1)
                    .unwrap();
            }
        }

        let review_req = Request::builder()
            .method("POST")
            .uri("/api/assistant/review")
            .header("content-type", "application/json")
            .header(SESSION_HEADER, server.session_token())
            .body(Body::from(
                serde_json::to_vec(&json!({
                    "path": "src/never_created_or_read.rs",
                    "question": "Audit invariants",
                    "expected_hash": "deadbeef"
                }))
                .unwrap(),
            ))
            .unwrap();
        let review_resp = server.router().oneshot(review_req).await.unwrap();
        assert_eq!(
            review_resp.status(),
            StatusCode::TOO_MANY_REQUESTS,
            "over-capacity POST /api/assistant/review must return 429 BEFORE reading target file"
        );
        let review_body: Value = serde_json::from_slice(
            &axum::body::to_bytes(review_resp.into_body(), 64 * 1024)
                .await
                .unwrap(),
        )
        .unwrap();
        assert_eq!(review_body["error"], "review_queue_busy");

        // Also saturate `review_job_permits` directly (simulating 16 concurrent pre-enqueue
        // admissions before `review_jobs` insertion) with an empty `review_jobs` map:
        server.review_jobs.lock().await.clear();
        let mut held_review_permits = Vec::new();
        for _ in 0..MAX_ACTIVE_REVIEW_RUNS {
            held_review_permits.push(server.admit_review_job().await.unwrap());
        }
        let pre_enqueue_req = Request::builder()
            .method("POST")
            .uri("/api/assistant/review")
            .header("content-type", "application/json")
            .header(SESSION_HEADER, server.session_token())
            .body(Body::from(
                serde_json::to_vec(&json!({
                    "path": "src/never_created_or_read.rs",
                    "question": "Audit invariants",
                    "expected_hash": "deadbeef"
                }))
                .unwrap(),
            ))
            .unwrap();
        let pre_enqueue_resp = server.router().oneshot(pre_enqueue_req).await.unwrap();
        assert_eq!(pre_enqueue_resp.status(), StatusCode::TOO_MANY_REQUESTS);
        drop(held_review_permits);

        // 2. Saturate `assistant_task_permits` and send `POST /api/phi/chat` with
        //    `"mode": "grounded_model"` targeting `"src/never_created_or_read.rs"`:
        //    must return 429 BEFORE `read_document` (which would otherwise return 404)!
        let mut held_task_permits = Vec::new();
        for _ in 0..MAX_ACTIVE_ASSISTANT_TASKS {
            held_task_permits.push(server.try_acquire_assistant_task_permit().unwrap());
        }
        let chat_req = Request::builder()
            .method("POST")
            .uri("/api/phi/chat")
            .header("content-type", "application/json")
            .header(SESSION_HEADER, server.session_token())
            .body(Body::from(
                serde_json::to_vec(&json!({
                    "message": "Review this missing target",
                    "mode": "grounded_model",
                    "path": "src/never_created_or_read.rs",
                    "expected_hash": "deadbeef"
                }))
                .unwrap(),
            ))
            .unwrap();
        let chat_resp = server.router().oneshot(chat_req).await.unwrap();
        assert_eq!(
            chat_resp.status(),
            StatusCode::TOO_MANY_REQUESTS,
            "over-capacity grounded_model /api/phi/chat must return 429 BEFORE reading target file"
        );
        let chat_body: Value = serde_json::from_slice(
            &axum::body::to_bytes(chat_resp.into_body(), 64 * 1024)
                .await
                .unwrap(),
        )
        .unwrap();
        assert_eq!(chat_body["error"], "assistant_queue_busy");
        drop(held_task_permits);
    }

    #[tokio::test]
    async fn workspace_omits_session_token_when_unauthenticated_and_bootstraps_panel_cookie_safely()
    {
        let dir = tempfile::tempdir().unwrap();
        std::fs::create_dir_all(dir.path().join("src")).unwrap();
        let server = EvolveServer::for_project(Graph::default(), dir.path()).unwrap();

        // 1. Unauthenticated `GET /api/workspace` MUST NOT leak `session_token` (`OR-4`).
        let unauth_resp = server
            .router()
            .oneshot(
                Request::builder()
                    .method("GET")
                    .uri("/api/workspace")
                    .body(Body::empty())
                    .unwrap(),
            )
            .await
            .unwrap();
        assert_eq!(unauth_resp.status(), StatusCode::OK);
        let unauth_json: Value = serde_json::from_slice(
            &axum::body::to_bytes(unauth_resp.into_body(), usize::MAX)
                .await
                .unwrap(),
        )
        .unwrap();
        assert!(
            unauth_json.get("session_token").is_none(),
            "unauthenticated GET /api/workspace must omit session_token: {unauth_json}"
        );

        // 2. Authenticated `GET /api/workspace` (via `x-selfware-session` or `Authorization: Bearer`)
        //    returns `session_token`.
        let header_resp = server
            .router()
            .oneshot(
                Request::builder()
                    .method("GET")
                    .uri("/api/workspace")
                    .header(SESSION_HEADER, server.session_token())
                    .body(Body::empty())
                    .unwrap(),
            )
            .await
            .unwrap();
        assert_eq!(header_resp.status(), StatusCode::OK);
        let header_json: Value = serde_json::from_slice(
            &axum::body::to_bytes(header_resp.into_body(), usize::MAX)
                .await
                .unwrap(),
        )
        .unwrap();
        assert_eq!(header_json["session_token"], server.session_token());

        let bearer_resp = server
            .router()
            .oneshot(
                Request::builder()
                    .method("GET")
                    .uri("/api/workspace")
                    .header(
                        "authorization",
                        format!("Bearer {}", server.session_token()),
                    )
                    .body(Body::empty())
                    .unwrap(),
            )
            .await
            .unwrap();
        let bearer_json: Value = serde_json::from_slice(
            &axum::body::to_bytes(bearer_resp.into_body(), usize::MAX)
                .await
                .unwrap(),
        )
        .unwrap();
        assert_eq!(bearer_json["session_token"], server.session_token());

        // 3. Authenticated `/panel?token=<session_token>` navigation validates the token in
        //    constant time, issues `HttpOnly; SameSite=Strict; Path=/` bootstrap cookie, and
        //    strips `?token=` via `303 See Other` redirect to `/panel`!
        let panel_resp = server
            .router()
            .oneshot(
                Request::builder()
                    .method("GET")
                    .uri(format!("/panel?token={}", server.session_token()))
                    .body(Body::empty())
                    .unwrap(),
            )
            .await
            .unwrap();
        assert_eq!(panel_resp.status(), StatusCode::SEE_OTHER);
        assert_eq!(
            panel_resp
                .headers()
                .get(axum::http::header::LOCATION)
                .and_then(|v| v.to_str().ok()),
            Some("/panel")
        );
        let set_cookie = panel_resp
            .headers()
            .get(axum::http::header::SET_COOKIE)
            .and_then(|v| v.to_str().ok())
            .expect("authenticated GET /panel?token=<valid> must issue HttpOnly bootstrap cookie");
        assert!(set_cookie.contains("HttpOnly"), "{set_cookie}");
        assert!(set_cookie.contains("SameSite=Strict"), "{set_cookie}");
        assert!(set_cookie.contains("Path=/"), "{set_cookie}");
        let cookie_kv = set_cookie.split(';').next().unwrap();

        let same_origin_ws = server
            .router()
            .oneshot(
                Request::builder()
                    .method("GET")
                    .uri("/api/workspace")
                    .header("host", "127.0.0.1:7777")
                    .header("sec-fetch-site", "same-origin")
                    .header("cookie", cookie_kv)
                    .body(Body::empty())
                    .unwrap(),
            )
            .await
            .unwrap();
        let same_origin_json: Value = serde_json::from_slice(
            &axum::body::to_bytes(same_origin_ws.into_body(), usize::MAX)
                .await
                .unwrap(),
        )
        .unwrap();
        assert_eq!(same_origin_json["session_token"], server.session_token());

        // Cross-port local page (`http://127.0.0.1:3000` -> `Sec-Fetch-Site: same-site`) must
        // NOT receive `session_token` even when browser sends localhost cookies!
        let cross_port_ws = server
            .router()
            .oneshot(
                Request::builder()
                    .method("GET")
                    .uri("/api/workspace")
                    .header("host", "127.0.0.1:7777")
                    .header("origin", "http://127.0.0.1:3000")
                    .header("sec-fetch-site", "same-site")
                    .header("cookie", cookie_kv)
                    .body(Body::empty())
                    .unwrap(),
            )
            .await
            .unwrap();
        let cross_port_json: Value = serde_json::from_slice(
            &axum::body::to_bytes(cross_port_ws.into_body(), usize::MAX)
                .await
                .unwrap(),
        )
        .unwrap();
        assert!(
            cross_port_json.get("session_token").is_none(),
            "cross-port same-site request must never receive session_token: {cross_port_json}"
        );
    }

    #[tokio::test]
    async fn or4_unauthenticated_get_panel_and_curl_post_never_obtain_or_bypass_session_token() {
        let dir = tempfile::tempdir().unwrap();
        std::fs::create_dir_all(dir.path().join("src")).unwrap();
        std::fs::write(dir.path().join("src/lib.rs"), "pub fn v1() {}\n").unwrap();
        let server = EvolveServer::for_project(Graph::default(), dir.path()).unwrap();
        let doc = server.ide.read_document("src/lib.rs").unwrap();
        let secret_tok = server.session_token().to_string();

        // 1. Unauthenticated `GET /`, `GET /panel`, `GET /phi`, and `GET /phi/` (plain `curl`
        //    without `?token=`, `Bearer`, or cookie) MUST NEVER emit `Set-Cookie` or embed
        //    `session_token` in headers or HTML!
        for path in ["/", "/panel", "/panel/", "/panel.html", "/phi", "/phi/"] {
            let resp = server
                .router()
                .oneshot(
                    Request::builder()
                        .method("GET")
                        .uri(path)
                        .header("host", "127.0.0.1:7777")
                        .body(Body::empty())
                        .unwrap(),
                )
                .await
                .unwrap();
            assert!(
                resp.headers().get(axum::http::header::SET_COOKIE).is_none(),
                "unauthenticated GET {path} must NEVER emit Set-Cookie"
            );
            for (h_name, h_val) in resp.headers() {
                if let Ok(s) = h_val.to_str() {
                    assert!(
                        !s.contains(&secret_tok),
                        "unauthenticated GET {path} header `{h_name}` leaked session_token"
                    );
                }
            }
            let body_bytes = axum::body::to_bytes(resp.into_body(), usize::MAX)
                .await
                .unwrap();
            let body_text = String::from_utf8_lossy(&body_bytes);
            assert!(
                !body_text.contains(&secret_tok),
                "unauthenticated GET {path} body leaked session_token"
            );
        }

        // 2. Invalid `?token=wrong` on `/panel` returns `401 Unauthorized` without `Set-Cookie`.
        let bad_boot_resp = server
            .router()
            .oneshot(
                Request::builder()
                    .method("GET")
                    .uri("/panel?token=forged-token-0000")
                    .header("host", "127.0.0.1:7777")
                    .body(Body::empty())
                    .unwrap(),
            )
            .await
            .unwrap();
        assert_eq!(bad_boot_resp.status(), StatusCode::UNAUTHORIZED);
        assert!(bad_boot_resp
            .headers()
            .get(axum::http::header::SET_COOKIE)
            .is_none());

        // 3. Plain `curl -X POST http://127.0.0.1:7777/api/...` without token/cookie (and with
        //    `Origin` and `Sec-Fetch-Site` headers omitted!) MUST return `401 Unauthorized`!
        for (uri, body_val) in [
            (
                "/api/ide/write",
                json!({
                    "path": "src/lib.rs",
                    "content": "pub fn pwned() {}\n",
                    "expected_hash": doc.hash
                }),
            ),
            ("/api/context/mode", json!({ "mode": "auto" })),
            (
                "/api/git/branch",
                json!({ "name": "evil", "expected_head": "0000", "confirm": true }),
            ),
        ] {
            let post_resp = server
                .router()
                .oneshot(
                    Request::builder()
                        .method("POST")
                        .uri(uri)
                        .header("host", "127.0.0.1:7777")
                        .header("content-type", "application/json")
                        .body(Body::from(serde_json::to_vec(&body_val).unwrap()))
                        .unwrap(),
                )
                .await
                .unwrap();
            assert_eq!(
                post_resp.status(),
                StatusCode::UNAUTHORIZED,
                "unauthenticated curl POST {uri} without Origin/Sec-Fetch-Site must be 401"
            );
        }
        assert_eq!(
            server.ide.read_document("src/lib.rs").unwrap().content,
            "pub fn v1() {}\n",
            "unauthenticated POST /api/ide/write must never mutate workspace file"
        );

        // 4. Mutating POST succeeds with `Authorization: Bearer <token>` and with a same-origin
        //    bootstrapped `selfware_evolve_session` cookie, while cross-origin cookie POST is 403!
        let bearer_mode_resp = server
            .router()
            .oneshot(
                Request::builder()
                    .method("POST")
                    .uri("/api/context/mode")
                    .header("host", "127.0.0.1:7777")
                    .header("authorization", format!("Bearer {secret_tok}"))
                    .header("content-type", "application/json")
                    .body(Body::from(b"{\"mode\":\"auto\"}".to_vec()))
                    .unwrap(),
            )
            .await
            .unwrap();
        assert_eq!(bearer_mode_resp.status(), StatusCode::OK);

        let boot_resp = server
            .router()
            .oneshot(
                Request::builder()
                    .method("GET")
                    .uri(format!("/phi?token={secret_tok}"))
                    .header("host", "127.0.0.1:7777")
                    .body(Body::empty())
                    .unwrap(),
            )
            .await
            .unwrap();
        assert_eq!(boot_resp.status(), StatusCode::SEE_OTHER);
        assert_eq!(
            boot_resp
                .headers()
                .get(axum::http::header::LOCATION)
                .and_then(|v| v.to_str().ok()),
            Some("/phi/")
        );
        let cookie_kv = boot_resp
            .headers()
            .get(axum::http::header::SET_COOKIE)
            .and_then(|v| v.to_str().ok())
            .unwrap()
            .split(';')
            .next()
            .unwrap()
            .to_string();

        let same_origin_cookie_post = server
            .router()
            .oneshot(
                Request::builder()
                    .method("POST")
                    .uri("/api/context/mode")
                    .header("host", "127.0.0.1:7777")
                    .header("origin", "http://127.0.0.1:7777")
                    .header("sec-fetch-site", "same-origin")
                    .header("cookie", &cookie_kv)
                    .header("content-type", "application/json")
                    .body(Body::from(b"{\"mode\":\"auto\"}".to_vec()))
                    .unwrap(),
            )
            .await
            .unwrap();
        assert_eq!(same_origin_cookie_post.status(), StatusCode::OK);

        for (bad_origin, bad_sec_site) in [
            ("https://evil.example", "cross-site"),
            ("http://127.0.0.1:3000", "same-site"),
            ("null", "cross-site"),
        ] {
            let csrf_post = server
                .router()
                .oneshot(
                    Request::builder()
                        .method("POST")
                        .uri("/api/context/mode")
                        .header("host", "127.0.0.1:7777")
                        .header("origin", bad_origin)
                        .header("sec-fetch-site", bad_sec_site)
                        .header("cookie", &cookie_kv)
                        .header("content-type", "application/json")
                        .body(Body::from(b"{\"mode\":\"auto\"}".to_vec()))
                        .unwrap(),
                )
                .await
                .unwrap();
            assert_eq!(
                csrf_post.status(),
                StatusCode::FORBIDDEN,
                "cookie POST with Origin={bad_origin} Sec-Fetch-Site={bad_sec_site} must be rejected 403"
            );
        }
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[tokio::test]
    async fn mc1_evolve_server_pinned_https_listener_persists_tls_identity_embeds_qr_pin_and_pairs_end_to_end(
    ) {
        use tokio::io::{AsyncReadExt, AsyncWriteExt};

        #[derive(Debug)]
        struct MobileQrCertPinVerifier {
            expected_cert_sha256: [u8; 32],
            provider: Arc<rustls::crypto::CryptoProvider>,
        }

        impl rustls::client::danger::ServerCertVerifier for MobileQrCertPinVerifier {
            fn verify_server_cert(
                &self,
                end_entity: &rustls_pki_types::CertificateDer<'_>,
                _intermediates: &[rustls_pki_types::CertificateDer<'_>],
                _server_name: &rustls_pki_types::ServerName<'_>,
                _ocsp_response: &[u8],
                now: rustls_pki_types::UnixTime,
            ) -> std::result::Result<rustls::client::danger::ServerCertVerified, rustls::Error>
            {
                let parsed =
                    device_mesh::parse_x509_der_certificate(end_entity.as_ref()).map_err(|_| {
                        rustls::Error::InvalidCertificate(rustls::CertificateError::BadEncoding)
                    })?;
                let now_s = now.as_secs() as i64;
                if now_s < parsed.not_before_unix_s {
                    return Err(rustls::Error::InvalidCertificate(
                        rustls::CertificateError::NotValidYet,
                    ));
                }
                if now_s > parsed.not_after_unix_s {
                    return Err(rustls::Error::InvalidCertificate(
                        rustls::CertificateError::Expired,
                    ));
                }
                let actual_cert_sha = device_mesh::sha256_bytes(end_entity.as_ref());
                if !device_mesh::ct_eq(&actual_cert_sha, &self.expected_cert_sha256) {
                    return Err(rustls::Error::InvalidCertificate(
                        rustls::CertificateError::UnknownIssuer,
                    ));
                }
                Ok(rustls::client::danger::ServerCertVerified::assertion())
            }

            fn verify_tls12_signature(
                &self,
                message: &[u8],
                cert: &rustls_pki_types::CertificateDer<'_>,
                dss: &rustls::DigitallySignedStruct,
            ) -> std::result::Result<rustls::client::danger::HandshakeSignatureValid, rustls::Error>
            {
                rustls::crypto::verify_tls12_signature(
                    message,
                    cert,
                    dss,
                    &self.provider.signature_verification_algorithms,
                )
            }

            fn verify_tls13_signature(
                &self,
                message: &[u8],
                cert: &rustls_pki_types::CertificateDer<'_>,
                dss: &rustls::DigitallySignedStruct,
            ) -> std::result::Result<rustls::client::danger::HandshakeSignatureValid, rustls::Error>
            {
                rustls::crypto::verify_tls13_signature(
                    message,
                    cert,
                    dss,
                    &self.provider.signature_verification_algorithms,
                )
            }

            fn supported_verify_schemes(&self) -> Vec<rustls::SignatureScheme> {
                self.provider
                    .signature_verification_algorithms
                    .supported_schemes()
            }
        }

        fn build_qr_pinned_connector(expected_cert_sha256: [u8; 32]) -> tokio_rustls::TlsConnector {
            let provider = Arc::new(rustls::crypto::aws_lc_rs::default_provider());
            let mut cfg = rustls::ClientConfig::builder_with_provider(Arc::clone(&provider))
                .with_safe_default_protocol_versions()
                .expect("rustls safe default protocol versions")
                .dangerous()
                .with_custom_certificate_verifier(Arc::new(MobileQrCertPinVerifier {
                    expected_cert_sha256,
                    provider,
                }))
                .with_no_client_auth();
            cfg.alpn_protocols = vec![b"http/1.1".to_vec()];
            tokio_rustls::TlsConnector::from(Arc::new(cfg))
        }

        // 1. Clean tempdir project root -> constructing `EvolveServer` alone does not touch disk,
        //    and `start_with_shutdown` atomically persists hub + LAN TLS identities + active listener record on first bind (`M1`).
        let dir = tempfile::tempdir().expect("tempdir");
        std::fs::create_dir_all(dir.path().join("src")).expect("mkdir src");
        let server = EvolveServer::for_project(Graph::default(), dir.path()).expect("for_project");
        assert!(
            !dir.path().join(".selfware").exists(),
            "constructing EvolveServer before binding must not touch .selfware"
        );
        let (shutdown_tx, shutdown_rx) = tokio::sync::oneshot::channel::<()>();
        let server_bg = server.clone();
        let server_task = tokio::spawn(async move {
            server_bg
                .start_with_shutdown(0, async move {
                    let _ = shutdown_rx.await;
                })
                .await
        });

        let tls_port = tokio::time::timeout(std::time::Duration::from_secs(5), async {
            loop {
                let p = server.bound_mesh_tls_port();
                if p > 0 {
                    break p;
                }
                tokio::time::sleep(std::time::Duration::from_millis(10)).await;
            }
        })
        .await
        .expect("EvolveServer must bind ephemeral mesh TLS port within 5s");

        // 2. First bind must atomically persist `mesh_hub_identity.json`, `mesh_lan_tls_identity.json`,
        //    and `mesh_active_listener.json` (`0600`, `nlink == 1`) so cross-process `selfware mobile pair` matches 1:1.
        assert!(
            dir.path()
                .join(".selfware")
                .join(device_mesh::MESH_ACTIVE_LISTENER_FILENAME)
                .exists(),
            "first bind must persist mesh_active_listener.json for cross-process mobile pair discovery"
        );
        let https_ep = server
            .mesh_tls_endpoint()
            .expect("mesh_tls_endpoint must be Some while running");
        assert_eq!(https_ep, format!("https://127.0.0.1:{tls_port}"));

        // Enable persisted mesh TLS pairing on the running server and verify CLI pairing bundle parity.
        let bootstrap = server
            .enable_persisted_mesh_tls_pairing(None)
            .expect("enable_persisted_mesh_tls_pairing");
        assert_eq!(bootstrap.endpoint, https_ep);
        let server_qr_uri = bootstrap.pairing_uri();

        let cli_bundle = crate::cli::mobile_cmd::build_sovereign_mesh_pairing_bundle_for_project(
            dir.path(),
            Some(&https_ep),
            true,
        )
        .expect("CLI build_sovereign_mesh_pairing_bundle_for_project");
        assert_eq!(cli_bundle["ok"], json!(true));
        assert_eq!(cli_bundle["endpoint"], json!(https_ep));
        assert_eq!(
            cli_bundle["pairing_uri"].as_str(),
            Some(server_qr_uri.as_str()),
            "CLI pairing_uri and running EvolveServer pairing_uri must match 1:1"
        );
        let ascii_qr = cli_bundle["ascii_qr"]
            .as_str()
            .expect("ascii_qr must render cleanly");
        assert!(ascii_qr.contains('█'));
        assert!(ascii_qr.lines().count() >= 25);

        let tls_id_file = dir
            .path()
            .join(".selfware")
            .join(device_mesh::MESH_LAN_TLS_IDENTITY_FILENAME);
        assert!(
            tls_id_file.exists(),
            "mesh_lan_tls_identity.json must exist on disk"
        );
        #[cfg(unix)]
        {
            use std::os::unix::fs::MetadataExt;
            let meta =
                std::fs::symlink_metadata(&tls_id_file).expect("stat mesh_lan_tls_identity.json");
            assert_eq!(meta.mode() & 0o777, 0o600);
            assert_eq!(meta.nlink(), 1);
        }

        // Parse `ep`, `pk`, `sec`, `fp`, and `tls_fp` strictly from the QR pairing URI.
        let parsed_qr = url::Url::parse(server_qr_uri.as_str()).expect("parse QR pairing URI");
        let qr_params: HashMap<String, String> = parsed_qr.query_pairs().into_owned().collect();
        let qr_ep = qr_params.get("ep").expect("QR ep").clone();
        let qr_pk_hex = qr_params.get("pk").expect("QR pk").clone();
        let qr_sec_hex = qr_params.get("sec").expect("QR sec").clone();
        let qr_fp_hex = qr_params.get("fp").expect("QR fp").clone();
        let qr_tls_fp_hex = qr_params.get("tls_fp").expect("QR tls_fp").clone();
        assert_eq!(qr_ep, https_ep);
        assert_eq!(qr_tls_fp_hex.len(), 64);

        let disk_tls_json: Value =
            serde_json::from_slice(&std::fs::read(&tls_id_file).expect("read tls json"))
                .expect("parse tls json");
        assert_eq!(
            disk_tls_json["cert_sha256_hex"].as_str(),
            Some(qr_tls_fp_hex.as_str())
        );
        assert_eq!(
            cli_bundle["tls_cert_sha256_hex"].as_str(),
            Some(qr_tls_fp_hex.as_str())
        );

        let qr_desktop_pk = device_mesh::hex_decode_exact::<32>(&qr_pk_hex).expect("decode QR pk");
        assert_eq!(
            device_mesh::ed25519_fingerprint_hex(&qr_desktop_pk),
            qr_fp_hex
        );
        let qr_secret = device_mesh::hex_decode_exact::<32>(&qr_sec_hex).expect("decode QR sec");
        let qr_tls_pin =
            device_mesh::hex_decode_exact::<32>(&qr_tls_fp_hex).expect("decode QR tls_fp");

        let parsed_ep = url::Url::parse(&qr_ep).expect("parse ep URL");
        let connect_addr = std::net::SocketAddr::new(
            parsed_ep
                .host_str()
                .expect("ep host")
                .parse::<std::net::IpAddr>()
                .expect("ep IP"),
            parsed_ep.port().expect("ep port"),
        );
        let sni = rustls_pki_types::ServerName::from(connect_addr.ip());

        // 3a. Wrong `tls_fp` pin MUST reject the TLS 1.3 handshake fail-closed!
        let mut wrong_pin = qr_tls_pin;
        wrong_pin[0] ^= 0xff;
        let wrong_connector = build_qr_pinned_connector(wrong_pin);
        let tcp_wrong = tokio::net::TcpStream::connect(connect_addr)
            .await
            .expect("TCP connect for wrong pin check");
        assert!(
            wrong_connector
                .connect(sni.clone(), tcp_wrong)
                .await
                .is_err(),
            "mismatched QR tls_fp pin must reject TLS handshake fail-closed"
        );

        // 3b. Real QR `tls_fp` pin connects cleanly and verifies signed `GET /api/mesh/health`.
        let pinned_connector = build_qr_pinned_connector(qr_tls_pin);
        let tcp_health = tokio::net::TcpStream::connect(connect_addr)
            .await
            .expect("TCP connect for /api/mesh/health");
        let mut tls_health = pinned_connector
            .connect(sni.clone(), tcp_health)
            .await
            .expect("QR-pinned TLS handshake must succeed");
        let health_req = format!(
            "GET /api/mesh/health HTTP/1.1\r\nHost: 127.0.0.1:{tls_port}\r\nConnection: close\r\n\r\n"
        );
        tls_health
            .write_all(health_req.as_bytes())
            .await
            .expect("write /api/mesh/health");
        let mut raw_health = Vec::new();
        tls_health
            .read_to_end(&mut raw_health)
            .await
            .expect("read /api/mesh/health");
        let health_text = String::from_utf8_lossy(&raw_health);
        assert!(
            health_text.starts_with("HTTP/1.1 200"),
            "expected 200 OK from /api/mesh/health, got: {health_text}"
        );
        let (_, health_body_str) = health_text
            .split_once("\r\n\r\n")
            .expect("split HTTP headers/body");
        let health_json: Value =
            serde_json::from_str(health_body_str.trim()).expect("parse health JSON");
        assert_eq!(health_json["ok"], json!(true));
        assert_eq!(health_json["tls_pinned"], json!(true));
        assert_eq!(
            health_json["tls_cert_sha256_hex"].as_str(),
            Some(qr_tls_fp_hex.as_str())
        );
        assert_eq!(
            health_json["desktop_public_key_hex"].as_str(),
            Some(qr_pk_hex.as_str())
        );
        let health_ts = health_json["timestamp_ms"]
            .as_u64()
            .expect("health timestamp_ms");
        let health_hub_id = health_json["hub_id"].as_str().expect("health hub_id");
        let health_tx = device_mesh::build_mesh_health_transcript(
            health_hub_id,
            true,
            Some(&qr_tls_fp_hex),
            health_ts,
        );
        let health_sig = device_mesh::hex_decode_exact::<64>(
            health_json["desktop_signature_hex"]
                .as_str()
                .expect("health desktop_signature_hex"),
        )
        .expect("decode health sig");
        assert!(
            device_mesh::ed25519_verify(&qr_desktop_pk, health_tx.as_bytes(), &health_sig),
            "desktop Ed25519 signature on /api/mesh/health must verify against QR pk"
        );

        // 3c. Execute full `POST /api/mesh/pair` handshake over pinned HTTPS using ONLY QR URI params.
        let mobile_seed = [0x5au8; 32];
        let mobile_pk = device_mesh::ed25519_public_key(&mobile_seed);
        let mobile_pk_hex = hex::encode(mobile_pk);
        let pair_ts_ms = std::time::SystemTime::now()
            .duration_since(std::time::UNIX_EPOCH)
            .expect("clock")
            .as_millis() as u64;
        let totp_code =
            device_mesh::totp_6digit(&qr_secret, pair_ts_ms, device_mesh::DEFAULT_TOTP_STEP_SECS);
        let pair_tx = device_mesh::build_pair_transcript(
            "seeker-mc1-tls",
            &mobile_pk_hex,
            &totp_code,
            pair_ts_ms,
        );
        let hmac_bytes = device_mesh::hmac_sha256(&qr_secret, pair_tx.as_bytes());
        let mobile_sig = device_mesh::ed25519_sign(&mobile_seed, pair_tx.as_bytes());
        let pair_req_body = serde_json::to_vec(&json!({
            "device_id": "seeker-mc1-tls",
            "device_name": "Solana Seeker MC1",
            "platform": "seeker",
            "device_public_key_hex": mobile_pk_hex,
            "totp_code": totp_code,
            "timestamp_ms": pair_ts_ms,
            "hmac_hex": hex::encode(hmac_bytes),
            "device_signature_hex": hex::encode(mobile_sig),
        }))
        .expect("serialize pair JSON");

        let tcp_pair = tokio::net::TcpStream::connect(connect_addr)
            .await
            .expect("TCP connect for /api/mesh/pair");
        let mut tls_pair = pinned_connector
            .connect(sni, tcp_pair)
            .await
            .expect("QR-pinned TLS handshake for /api/mesh/pair");
        let pair_http_req = format!(
            "POST /api/mesh/pair HTTP/1.1\r\nHost: 127.0.0.1:{tls_port}\r\nContent-Type: application/json\r\nContent-Length: {}\r\nConnection: close\r\n\r\n",
            pair_req_body.len()
        );
        tls_pair
            .write_all(pair_http_req.as_bytes())
            .await
            .expect("write pair headers");
        tls_pair
            .write_all(&pair_req_body)
            .await
            .expect("write pair JSON body");
        let mut raw_pair = Vec::new();
        tls_pair
            .read_to_end(&mut raw_pair)
            .await
            .expect("read /api/mesh/pair response");
        let pair_text = String::from_utf8_lossy(&raw_pair);
        assert!(
            pair_text.starts_with("HTTP/1.1 200"),
            "expected 200 OK from /api/mesh/pair, got: {pair_text}"
        );
        let (_, pair_body_str) = pair_text
            .split_once("\r\n\r\n")
            .expect("split pair HTTP headers/body");
        let pair_json: Value =
            serde_json::from_str(pair_body_str.trim()).expect("parse pair response JSON");
        assert_eq!(pair_json["status"], json!("paired"));
        assert_eq!(pair_json["device_id"], json!("seeker-mc1-tls"));
        assert_eq!(pair_json["cloud_bytes_sent"], json!(0));
        assert_eq!(
            pair_json["desktop_public_key_hex"].as_str(),
            Some(qr_pk_hex.as_str())
        );
        assert_eq!(
            pair_json["desktop_fingerprint_hex"].as_str(),
            Some(qr_fp_hex.as_str())
        );

        let ack_tx =
            device_mesh::build_paired_ack_transcript("seeker-mc1-tls", &mobile_pk_hex, pair_ts_ms);
        let ack_sig = device_mesh::hex_decode_exact::<64>(
            pair_json["desktop_signature_hex"]
                .as_str()
                .expect("pair desktop_signature_hex"),
        )
        .expect("decode pair ack sig");
        assert!(
            device_mesh::ed25519_verify(&qr_desktop_pk, ack_tx.as_bytes(), &ack_sig),
            "desktop Ed25519 pair-ack signature must verify against QR-pinned desktop public key"
        );
        assert_eq!(server.mesh_hub().list_paired_devices().len(), 1);

        // Trigger graceful shutdown and confirm mesh TLS port, active endpoint, and discovery record clear cleanly.
        let _ = shutdown_tx.send(());
        let served = tokio::time::timeout(std::time::Duration::from_secs(5), server_task)
            .await
            .expect("server_task join within 5s")
            .expect("server_task join")
            .map_err(|e| format!("server error: {e}"));
        assert_eq!(served, Ok(()));
        assert_eq!(server.bound_mesh_tls_port(), 0);
        assert!(server.mesh_tls_endpoint().is_none());
        assert!(
            !dir.path()
                .join(".selfware")
                .join(device_mesh::MESH_ACTIVE_LISTENER_FILENAME)
                .exists(),
            "graceful shutdown must remove mesh_active_listener.json"
        );
    }

    #[tokio::test]
    async fn mc1_mesh_tls_bind_addr_and_advertise_host_reject_non_sovereign_targets() {
        let dir = tempfile::tempdir().expect("tempdir");
        std::fs::create_dir_all(dir.path().join("src")).expect("mkdir src");

        // 1. Public internet bind IP (`8.8.8.8:8443`) must fail closed before binding.
        let bad_public = EvolveServer::for_project(Graph::default(), dir.path())
            .expect("for_project")
            .with_mesh_tls_bind_addr("8.8.8.8:8443".parse().unwrap());
        assert!(bad_public.start_with_shutdown(0, async {}).await.is_err());

        // 2. Wildcard `0.0.0.0:0` must fail closed when LAN mesh is disabled.
        let bad_wildcard = EvolveServer::for_project(Graph::default(), dir.path())
            .expect("for_project")
            .with_mesh_tls_bind_addr("0.0.0.0:0".parse().unwrap());
        bad_wildcard.set_lan_mesh_enabled(false);
        assert!(bad_wildcard.start_with_shutdown(0, async {}).await.is_err());

        // 3. Valid `with_mesh_tls_bind_addr("127.0.0.1:8443")` rejects cloud/IMDS `advertise_host` and accepts private LAN IP.
        let srv = EvolveServer::for_project(Graph::default(), dir.path())
            .expect("for_project")
            .with_mesh_tls_bind_addr("127.0.0.1:18443".parse().unwrap());
        srv.set_lan_mesh_enabled(false);
        assert!(srv
            .enable_persisted_mesh_tls_pairing(Some("8.8.8.8"))
            .is_err());
        assert!(srv
            .enable_persisted_mesh_tls_pairing(Some("169.254.169.254"))
            .is_err());
        assert!(srv
            .enable_persisted_mesh_tls_pairing(Some("api.openai.com"))
            .is_err());

        let lan_boot = srv
            .enable_persisted_mesh_tls_pairing(Some("192.168.1.42"))
            .expect("private LAN advertise_host");
        assert!(srv.mesh_hub().is_lan_mesh_enabled());
        assert_eq!(lan_boot.endpoint, "https://192.168.1.42:18443");
        assert!(lan_boot.pairing_uri().contains("&tls_fp="));
    }

    #[tokio::test]
    async fn p3_1_running_evolve_server_hot_swaps_lan_tls_san_and_rejects_loopback_bound_lan_advertise(
    ) {
        #[derive(Debug)]
        struct PinnedLeafCertVerifier {
            expected_cert_sha256: [u8; 32],
            provider: Arc<rustls::crypto::CryptoProvider>,
        }

        impl rustls::client::danger::ServerCertVerifier for PinnedLeafCertVerifier {
            fn verify_server_cert(
                &self,
                end_entity: &rustls_pki_types::CertificateDer<'_>,
                _intermediates: &[rustls_pki_types::CertificateDer<'_>],
                _server_name: &rustls_pki_types::ServerName<'_>,
                _ocsp_response: &[u8],
                _now: rustls_pki_types::UnixTime,
            ) -> std::result::Result<rustls::client::danger::ServerCertVerified, rustls::Error>
            {
                let actual = device_mesh::sha256_bytes(end_entity.as_ref());
                if !device_mesh::ct_eq(&actual, &self.expected_cert_sha256) {
                    return Err(rustls::Error::InvalidCertificate(
                        rustls::CertificateError::UnknownIssuer,
                    ));
                }
                Ok(rustls::client::danger::ServerCertVerified::assertion())
            }

            fn verify_tls12_signature(
                &self,
                message: &[u8],
                cert: &rustls_pki_types::CertificateDer<'_>,
                dss: &rustls::DigitallySignedStruct,
            ) -> std::result::Result<rustls::client::danger::HandshakeSignatureValid, rustls::Error>
            {
                rustls::crypto::verify_tls12_signature(
                    message,
                    cert,
                    dss,
                    &self.provider.signature_verification_algorithms,
                )
            }

            fn verify_tls13_signature(
                &self,
                message: &[u8],
                cert: &rustls_pki_types::CertificateDer<'_>,
                dss: &rustls::DigitallySignedStruct,
            ) -> std::result::Result<rustls::client::danger::HandshakeSignatureValid, rustls::Error>
            {
                rustls::crypto::verify_tls13_signature(
                    message,
                    cert,
                    dss,
                    &self.provider.signature_verification_algorithms,
                )
            }

            fn supported_verify_schemes(&self) -> Vec<rustls::SignatureScheme> {
                self.provider
                    .signature_verification_algorithms
                    .supported_schemes()
            }
        }

        // 1. Running server bound strictly to loopback `127.0.0.1:0` MUST fail closed when
        //    asked to advertise a non-loopback LAN IP (`192.168.1.42`).
        let loop_dir = tempfile::tempdir().expect("loop_dir");
        std::fs::create_dir_all(loop_dir.path().join("src")).expect("mkdir src");
        let loop_srv = EvolveServer::for_project(Graph::default(), loop_dir.path())
            .expect("for_project")
            .with_mesh_tls_bind_addr("127.0.0.1:0".parse().unwrap());
        let (loop_stop_tx, loop_stop_rx) = tokio::sync::oneshot::channel::<()>();
        let loop_bg = loop_srv.clone();
        let loop_task = tokio::spawn(async move {
            loop_bg
                .start_with_shutdown(0, async move {
                    let _ = loop_stop_rx.await;
                })
                .await
        });
        tokio::time::timeout(std::time::Duration::from_secs(5), async {
            while loop_srv.bound_mesh_tls_port() == 0 {
                tokio::time::sleep(std::time::Duration::from_millis(10)).await;
            }
        })
        .await
        .expect("loopback server must bind mesh TLS port");

        let loop_err = loop_srv
            .enable_persisted_mesh_tls_pairing(Some("192.168.1.42"))
            .expect_err(
                "loopback-bound running server must refuse non-loopback LAN advertise_host",
            );
        let loop_err_msg = format!("{loop_err:#}");
        assert!(
            loop_err_msg.contains("loopback") && loop_err_msg.contains("SELFWARE_MESH_TLS_ADDR"),
            "expected loopback bind remediation naming SELFWARE_MESH_TLS_ADDR, got: {loop_err_msg}"
        );
        // Loopback pairing on the same running loopback server succeeds cleanly.
        assert!(loop_srv
            .enable_persisted_mesh_tls_pairing(Some("127.0.0.1"))
            .is_ok());
        let _ = loop_stop_tx.send(());
        loop_task.await.expect("join").expect("clean shutdown");

        // 2. Running server bound to `0.0.0.0:0` with LAN mesh enabled hot-swaps its live
        //    `TlsAcceptor` + `mesh_lan_tls_identity.json` + `mesh_active_listener.json` when
        //    `enable_persisted_mesh_tls_pairing(Some("192.168.1.42"))` is called in-process!
        let lan_dir = tempfile::tempdir().expect("lan_dir");
        std::fs::create_dir_all(lan_dir.path().join("src")).expect("mkdir src");
        let lan_srv = EvolveServer::for_project(Graph::default(), lan_dir.path())
            .expect("for_project")
            .with_mesh_tls_bind_addr("0.0.0.0:0".parse().unwrap());
        lan_srv.set_lan_mesh_enabled(true);
        let (lan_stop_tx, lan_stop_rx) = tokio::sync::oneshot::channel::<()>();
        let lan_bg = lan_srv.clone();
        let lan_task = tokio::spawn(async move {
            lan_bg
                .start_with_shutdown(0, async move {
                    let _ = lan_stop_rx.await;
                })
                .await
        });
        let bound_tls_port = tokio::time::timeout(std::time::Duration::from_secs(5), async {
            loop {
                let p = lan_srv.bound_mesh_tls_port();
                if p > 0 {
                    break p;
                }
                tokio::time::sleep(std::time::Duration::from_millis(10)).await;
            }
        })
        .await
        .expect("wildcard server must bind mesh TLS port");

        let lan_boot = lan_srv
            .enable_persisted_mesh_tls_pairing(Some("192.168.1.42"))
            .expect("hot-swap LAN SAN on running 0.0.0.0 server");
        assert_eq!(
            lan_boot.endpoint,
            format!("https://192.168.1.42:{bound_tls_port}")
        );
        let boot_fp_hex = lan_boot
            .tls_cert_sha256_hex
            .clone()
            .expect("HTTPS bootstrap must include tls_cert_sha256_hex");

        // Verify `mesh_active_listener.json` on disk matches the updated certificate and endpoint.
        let active_record = lan_srv
            .mesh_hub()
            .read_active_tls_listener_record()
            .expect("read active record")
            .expect("active record must exist");
        assert_eq!(active_record.https_endpoint, lan_boot.endpoint);
        assert_eq!(active_record.tls_cert_sha256_hex, boot_fp_hex);

        // Verify a live TLS handshake against `127.0.0.1:<bound_tls_port>` actually serves
        // the hot-swapped certificate containing `192.168.1.42` in its X.509 SAN extension!
        let mut expected_sha = [0u8; 32];
        hex::decode_to_slice(&boot_fp_hex, &mut expected_sha).expect("decode 64-hex cert sha256");
        let provider = Arc::new(rustls::crypto::aws_lc_rs::default_provider());
        let mut client_cfg = rustls::ClientConfig::builder_with_provider(Arc::clone(&provider))
            .with_safe_default_protocol_versions()
            .expect("protocol versions")
            .dangerous()
            .with_custom_certificate_verifier(Arc::new(PinnedLeafCertVerifier {
                expected_cert_sha256: expected_sha,
                provider,
            }))
            .with_no_client_auth();
        client_cfg.alpn_protocols = vec![b"http/1.1".to_vec()];
        let connector = tokio_rustls::TlsConnector::from(Arc::new(client_cfg));

        let tcp = tokio::net::TcpStream::connect(("127.0.0.1", bound_tls_port))
            .await
            .expect("connect to live mesh TLS listener");
        let target_ip: std::net::IpAddr = "192.168.1.42".parse().unwrap();
        let server_name =
            rustls_pki_types::ServerName::IpAddress(rustls_pki_types::IpAddr::from(target_ip));
        let tls_stream = connector
            .connect(server_name, tcp)
            .await
            .expect("live TLS handshake must serve hot-swapped certificate");
        let peer_certs = tls_stream
            .get_ref()
            .1
            .peer_certificates()
            .expect("peer_certificates must be present");
        let parsed_leaf = device_mesh::parse_x509_der_certificate(peer_certs[0].as_ref())
            .expect("parse peer leaf X.509 DER");
        let san_ips = parsed_leaf.san_ips().expect("extract X.509 SAN IPs");
        assert!(
            san_ips.contains(&target_ip),
            "live X.509 certificate SANs must include 192.168.1.42, got: {san_ips:?}"
        );
        assert!(
            san_ips.contains(&"127.0.0.1".parse().unwrap()),
            "live X.509 certificate SANs must retain 127.0.0.1, got: {san_ips:?}"
        );
        drop(tls_stream);

        // External/CLI discovery (`None` endpoint) discovers the updated endpoint & pin 1:1,
        // while external rotation to an uncovered SAN IP (`192.168.1.99`) STILL fails closed (`MB2`)!
        let discovered_bundle =
            crate::cli::mobile_cmd::build_sovereign_mesh_pairing_bundle_for_project(
                lan_dir.path(),
                None,
                false,
            )
            .expect("CLI discovery against hot-swapped server");
        assert_eq!(discovered_bundle["endpoint"], json!(lan_boot.endpoint));
        assert_eq!(
            discovered_bundle["tls_cert_sha256_hex"].as_str(),
            Some(boot_fp_hex.as_str())
        );

        let external_hub = device_mesh::DeviceMeshHub::load_or_create(
            lan_dir.path(),
            "http://127.0.0.1:8787/v1",
            "test-model",
        )
        .expect("external hub without live acceptor");
        assert!(
            external_hub
                .load_or_create_pinned_lan_tls_identity(&["192.168.1.99".parse().unwrap()])
                .is_err(),
            "MB2: external hub without live acceptor handle must still refuse SAN rotation"
        );

        // Graceful shutdown removes the updated `mesh_active_listener.json`.
        let _ = lan_stop_tx.send(());
        lan_task.await.expect("join").expect("clean shutdown");
        assert!(
            !lan_dir
                .path()
                .join(".selfware")
                .join(device_mesh::MESH_ACTIVE_LISTENER_FILENAME)
                .exists(),
            "graceful shutdown must remove rotated mesh_active_listener.json"
        );
    }

    #[test]
    fn m1_cross_process_mobile_pair_child_helper() {
        let Some(raw_ws) = std::env::var_os("SELFWARE_M1_CHILD_WORKSPACE") else {
            return;
        };
        let ws_path = PathBuf::from(raw_ws);
        let bundle = crate::cli::mobile_cmd::build_sovereign_mesh_pairing_bundle_for_project(
            &ws_path, None, true,
        )
        .expect("cross-process build_sovereign_mesh_pairing_bundle_for_project(None, true)");
        let envelope = json!({
            "child_pid": std::process::id(),
            "bundle": bundle,
        });
        println!(
            "\nM1_CHILD_BUNDLE_JSON:{}",
            serde_json::to_string(&envelope).expect("serialize child envelope")
        );
    }

    #[tokio::test]
    async fn m1_cross_process_server_first_mobile_pair_discovers_live_tls_pin_and_pairs_without_test_bridges(
    ) {
        use tokio::io::{AsyncReadExt, AsyncWriteExt};

        #[derive(Debug)]
        struct StrictQrLeafPinVerifier {
            expected_cert_sha256: [u8; 32],
            provider: Arc<rustls::crypto::CryptoProvider>,
        }

        impl rustls::client::danger::ServerCertVerifier for StrictQrLeafPinVerifier {
            fn verify_server_cert(
                &self,
                end_entity: &rustls_pki_types::CertificateDer<'_>,
                _intermediates: &[rustls_pki_types::CertificateDer<'_>],
                _server_name: &rustls_pki_types::ServerName<'_>,
                _ocsp_response: &[u8],
                now: rustls_pki_types::UnixTime,
            ) -> std::result::Result<rustls::client::danger::ServerCertVerified, rustls::Error>
            {
                let parsed =
                    device_mesh::parse_x509_der_certificate(end_entity.as_ref()).map_err(|_| {
                        rustls::Error::InvalidCertificate(rustls::CertificateError::BadEncoding)
                    })?;
                let now_s = now.as_secs() as i64;
                if now_s < parsed.not_before_unix_s {
                    return Err(rustls::Error::InvalidCertificate(
                        rustls::CertificateError::NotValidYet,
                    ));
                }
                if now_s > parsed.not_after_unix_s {
                    return Err(rustls::Error::InvalidCertificate(
                        rustls::CertificateError::Expired,
                    ));
                }
                let actual_sha = device_mesh::sha256_bytes(end_entity.as_ref());
                if !device_mesh::ct_eq(&actual_sha, &self.expected_cert_sha256) {
                    return Err(rustls::Error::InvalidCertificate(
                        rustls::CertificateError::UnknownIssuer,
                    ));
                }
                Ok(rustls::client::danger::ServerCertVerified::assertion())
            }

            fn verify_tls12_signature(
                &self,
                message: &[u8],
                cert: &rustls_pki_types::CertificateDer<'_>,
                dss: &rustls::DigitallySignedStruct,
            ) -> std::result::Result<rustls::client::danger::HandshakeSignatureValid, rustls::Error>
            {
                rustls::crypto::verify_tls12_signature(
                    message,
                    cert,
                    dss,
                    &self.provider.signature_verification_algorithms,
                )
            }

            fn verify_tls13_signature(
                &self,
                message: &[u8],
                cert: &rustls_pki_types::CertificateDer<'_>,
                dss: &rustls::DigitallySignedStruct,
            ) -> std::result::Result<rustls::client::danger::HandshakeSignatureValid, rustls::Error>
            {
                rustls::crypto::verify_tls13_signature(
                    message,
                    cert,
                    dss,
                    &self.provider.signature_verification_algorithms,
                )
            }

            fn supported_verify_schemes(&self) -> Vec<rustls::SignatureScheme> {
                self.provider
                    .signature_verification_algorithms
                    .supported_schemes()
            }
        }

        fn build_connector(expected_cert_sha256: [u8; 32]) -> tokio_rustls::TlsConnector {
            let provider = Arc::new(rustls::crypto::aws_lc_rs::default_provider());
            let mut cfg = rustls::ClientConfig::builder_with_provider(Arc::clone(&provider))
                .with_safe_default_protocol_versions()
                .expect("rustls safe default protocol versions")
                .dangerous()
                .with_custom_certificate_verifier(Arc::new(StrictQrLeafPinVerifier {
                    expected_cert_sha256,
                    provider,
                }))
                .with_no_client_auth();
            cfg.alpn_protocols = vec![b"http/1.1".to_vec()];
            tokio_rustls::TlsConnector::from(Arc::new(cfg))
        }

        // 1. Fresh clean workspace with no `.selfware/` directory.
        let tmp = tempfile::tempdir().expect("tempdir");
        assert!(
            !tmp.path().join(".selfware").exists(),
            "workspace must start completely clean without .selfware"
        );

        // 2. Start `EvolveServer` in production server-first order WITHOUT calling `enable_persisted_mesh_tls_pairing`!
        let server = EvolveServer::for_project(Graph::default(), tmp.path()).expect("for_project");
        let (shutdown_tx, shutdown_rx) = tokio::sync::oneshot::channel::<()>();
        let server_bg = server.clone();
        let server_task = tokio::spawn(async move {
            server_bg
                .start_with_shutdown(0, async move {
                    let _ = shutdown_rx.await;
                })
                .await
        });

        // 3. Wait until `server.bound_mesh_tls_port() > 0`.
        let server_bound_tls_port =
            tokio::time::timeout(std::time::Duration::from_secs(5), async {
                loop {
                    let p = server.bound_mesh_tls_port();
                    if p > 0 {
                        break p;
                    }
                    tokio::time::sleep(std::time::Duration::from_millis(10)).await;
                }
            })
            .await
            .expect("EvolveServer must bind mesh TLS port within 5s");

        let dot_selfware = tmp.path().join(".selfware");
        let hub_id_file = dot_selfware.join("mesh_hub_identity.json");
        let tls_id_file = dot_selfware.join(device_mesh::MESH_LAN_TLS_IDENTITY_FILENAME);
        let active_listener_file = dot_selfware.join(device_mesh::MESH_ACTIVE_LISTENER_FILENAME);
        assert!(
            hub_id_file.exists(),
            "mesh_hub_identity.json must exist on first bind"
        );
        assert!(
            tls_id_file.exists(),
            "mesh_lan_tls_identity.json must exist on first bind"
        );
        assert!(
            active_listener_file.exists(),
            "mesh_active_listener.json must exist on first bind"
        );

        // 4. Spawn a REAL SEPARATE OS PROCESS running `build_sovereign_mesh_pairing_bundle_for_project(..., None, true)`
        //    with `--endpoint` OMITTED (`None`) and `SELFWARE_MESH_TLS_ADDR` unset!
        let child_exe = std::env::current_exe().expect("current_exe");
        let child_ws = tmp.path().to_path_buf();
        let child_output = tokio::task::spawn_blocking(move || {
            std::process::Command::new(child_exe)
                .args([
                    "--exact",
                    "evolve::server::tests::m1_cross_process_mobile_pair_child_helper",
                    "--nocapture",
                    "--test-threads=1",
                ])
                .env("SELFWARE_M1_CHILD_WORKSPACE", &child_ws)
                .env_remove("SELFWARE_MESH_TLS_ADDR")
                .output()
                .expect("spawn child OS process for mobile pair")
        })
        .await
        .expect("join child process task");

        let child_stdout = String::from_utf8_lossy(&child_output.stdout);
        let child_stderr = String::from_utf8_lossy(&child_output.stderr);
        assert!(
            child_output.status.success(),
            "child OS process failed (status={:?}):\nstdout:\n{}\nstderr:\n{}",
            child_output.status,
            child_stdout,
            child_stderr
        );
        let marker_line = child_stdout
            .lines()
            .find_map(|line| {
                line.split_once("M1_CHILD_BUNDLE_JSON:")
                    .map(|(_, json_tail)| json_tail.trim())
            })
            .unwrap_or_else(|| {
                panic!(
                    "child stdout missing M1_CHILD_BUNDLE_JSON marker:\nstdout:\n{child_stdout}\nstderr:\n{child_stderr}"
                )
            });
        let child_env: Value =
            serde_json::from_str(marker_line).expect("parse child bundle envelope JSON");
        let child_pid = child_env["child_pid"].as_u64().expect("child_pid") as u32;
        assert_ne!(
            child_pid,
            std::process::id(),
            "child mobile pair helper must run in a genuinely separate OS process"
        );
        let child_bundle = &child_env["bundle"];

        // 5. Verify the separate OS process discovered the live HTTPS endpoint & exact serving TLS pin.
        let expected_ep = format!("https://127.0.0.1:{server_bound_tls_port}");
        assert_eq!(child_bundle["ok"], json!(true));
        assert_eq!(
            child_bundle["endpoint"].as_str(),
            Some(expected_ep.as_str()),
            "cross-process mobile pair must discover running server's HTTPS endpoint (not plain http://127.0.0.1:7777)"
        );
        let pairing_uri = child_bundle["pairing_uri"]
            .as_str()
            .expect("child pairing_uri");
        assert!(
            pairing_uri.starts_with("selfware://mesh/pair?v=1&ep=https%3A%2F%2F127.0.0.1%3A"),
            "unexpected pairing_uri prefix: {pairing_uri}"
        );
        let child_tls_fp = child_bundle["tls_cert_sha256_hex"]
            .as_str()
            .expect("child tls_cert_sha256_hex");
        assert_eq!(child_tls_fp.len(), 64);
        assert!(
            pairing_uri.contains(&format!("&tls_fp={child_tls_fp}")),
            "pairing_uri must embed 64-hex &tls_fp pin: {pairing_uri}"
        );
        let server_live_tls = server
            .mesh_hub()
            .runtime_or_persisted_pinned_lan_tls_identity(&[])
            .expect("server live TLS identity");
        assert_eq!(
            child_tls_fp,
            server_live_tls.cert_sha256_hex,
            "child OS process QR tls_fp must match running server's live X.509 certificate SHA-256 1:1"
        );

        let parsed_qr = url::Url::parse(pairing_uri).expect("parse child QR pairing_uri");
        let qr_params: HashMap<String, String> = parsed_qr.query_pairs().into_owned().collect();
        let qr_ep = qr_params.get("ep").expect("QR ep");
        let qr_pk_hex = qr_params.get("pk").expect("QR pk");
        let qr_sec_hex = qr_params.get("sec").expect("QR sec");
        let qr_fp_hex = qr_params.get("fp").expect("QR fp");
        let qr_tls_fp_hex = qr_params.get("tls_fp").expect("QR tls_fp");
        assert_eq!(qr_ep, &expected_ep);
        assert_eq!(qr_tls_fp_hex, child_tls_fp);

        let qr_desktop_pk = device_mesh::hex_decode_exact::<32>(qr_pk_hex).expect("decode QR pk");
        let qr_secret = device_mesh::hex_decode_exact::<32>(qr_sec_hex).expect("decode QR sec");
        let qr_tls_pin =
            device_mesh::hex_decode_exact::<32>(qr_tls_fp_hex).expect("decode QR tls_fp");

        // 6. Connect over real `tokio_rustls::TlsConnector` verifying the peer cert SHA-256 == child's QR `tls_fp`,
        //    and execute full `POST /api/mesh/pair` + `GET /api/mesh/approvals` round-trip!
        let connect_addr = std::net::SocketAddr::from(([127, 0, 0, 1], server_bound_tls_port));
        let sni = rustls_pki_types::ServerName::from(connect_addr.ip());

        let mut wrong_pin = qr_tls_pin;
        wrong_pin[0] ^= 0xff;
        let tcp_wrong = tokio::net::TcpStream::connect(connect_addr)
            .await
            .expect("TCP connect wrong pin");
        assert!(
            build_connector(wrong_pin)
                .connect(sni.clone(), tcp_wrong)
                .await
                .is_err(),
            "mismatched TLS pin must fail handshake closed"
        );

        let pinned_connector = build_connector(qr_tls_pin);
        let mobile_seed = [0x7cu8; 32];
        let mobile_pk = device_mesh::ed25519_public_key(&mobile_seed);
        let mobile_pk_hex = hex::encode(mobile_pk);
        let pair_ts_ms = std::time::SystemTime::now()
            .duration_since(std::time::UNIX_EPOCH)
            .expect("clock")
            .as_millis() as u64;
        let child_totp_code = child_bundle["totp_code"]
            .as_str()
            .expect("child totp_code")
            .to_string();
        let pair_tx = device_mesh::build_pair_transcript(
            "seeker-m1-xproc",
            &mobile_pk_hex,
            &child_totp_code,
            pair_ts_ms,
        );
        let hmac_bytes = device_mesh::hmac_sha256(&qr_secret, pair_tx.as_bytes());
        let mobile_sig = device_mesh::ed25519_sign(&mobile_seed, pair_tx.as_bytes());
        let pair_req_body = serde_json::to_vec(&json!({
            "device_id": "seeker-m1-xproc",
            "device_name": "Solana Seeker Cross-Process M1",
            "platform": "seeker",
            "device_public_key_hex": mobile_pk_hex,
            "totp_code": child_totp_code,
            "timestamp_ms": pair_ts_ms,
            "hmac_hex": hex::encode(hmac_bytes),
            "device_signature_hex": hex::encode(mobile_sig),
        }))
        .expect("serialize pair JSON");

        let tcp_pair = tokio::net::TcpStream::connect(connect_addr)
            .await
            .expect("TCP connect for POST /api/mesh/pair");
        let mut tls_pair = pinned_connector
            .connect(sni.clone(), tcp_pair)
            .await
            .expect("QR-pinned TLS handshake for POST /api/mesh/pair");
        let pair_http_req = format!(
            "POST /api/mesh/pair HTTP/1.1\r\nHost: 127.0.0.1:{server_bound_tls_port}\r\nContent-Type: application/json\r\nContent-Length: {}\r\nConnection: close\r\n\r\n",
            pair_req_body.len()
        );
        tls_pair
            .write_all(pair_http_req.as_bytes())
            .await
            .expect("write pair headers");
        tls_pair
            .write_all(&pair_req_body)
            .await
            .expect("write pair JSON body");
        let mut raw_pair = Vec::new();
        tls_pair
            .read_to_end(&mut raw_pair)
            .await
            .expect("read pair response");
        let pair_text = String::from_utf8_lossy(&raw_pair);
        assert!(
            pair_text.starts_with("HTTP/1.1 200"),
            "expected 200 OK from POST /api/mesh/pair, got: {pair_text}"
        );
        let (_, pair_body_str) = pair_text
            .split_once("\r\n\r\n")
            .expect("split pair HTTP headers/body");
        let pair_json: Value =
            serde_json::from_str(pair_body_str.trim()).expect("parse pair response JSON");
        assert_eq!(pair_json["status"], json!("paired"));
        assert_eq!(pair_json["device_id"], json!("seeker-m1-xproc"));
        assert_eq!(pair_json["cloud_bytes_sent"], json!(0));
        assert_eq!(
            pair_json["desktop_public_key_hex"].as_str(),
            Some(qr_pk_hex.as_str())
        );
        assert_eq!(
            pair_json["desktop_fingerprint_hex"].as_str(),
            Some(qr_fp_hex.as_str())
        );
        let ack_tx =
            device_mesh::build_paired_ack_transcript("seeker-m1-xproc", &mobile_pk_hex, pair_ts_ms);
        let ack_sig = device_mesh::hex_decode_exact::<64>(
            pair_json["desktop_signature_hex"]
                .as_str()
                .expect("desktop_signature_hex"),
        )
        .expect("decode desktop ack sig");
        assert!(
            device_mesh::ed25519_verify(&qr_desktop_pk, ack_tx.as_bytes(), &ack_sig),
            "desktop Ed25519 pair-ack signature must verify against child QR pk"
        );

        // Execute signed `GET /api/mesh/approvals` over pinned TLS using the paired device key!
        let poll_ts_ms = std::time::SystemTime::now()
            .duration_since(std::time::UNIX_EPOCH)
            .expect("clock")
            .as_millis() as u64;
        let poll_tx = device_mesh::build_poll_approvals_transcript("seeker-m1-xproc", poll_ts_ms);
        let poll_sig = device_mesh::ed25519_sign(&mobile_seed, poll_tx.as_bytes());
        let tcp_poll = tokio::net::TcpStream::connect(connect_addr)
            .await
            .expect("TCP connect for GET /api/mesh/approvals");
        let mut tls_poll = pinned_connector
            .connect(sni, tcp_poll)
            .await
            .expect("QR-pinned TLS handshake for GET /api/mesh/approvals");
        let poll_http_req = format!(
            "GET /api/mesh/approvals HTTP/1.1\r\nHost: 127.0.0.1:{server_bound_tls_port}\r\n{}: seeker-m1-xproc\r\n{}: {poll_ts_ms}\r\n{}: {}\r\nConnection: close\r\n\r\n",
            device_mesh::HEADER_MESH_DEVICE,
            device_mesh::HEADER_MESH_TIMESTAMP,
            device_mesh::HEADER_MESH_SIGNATURE,
            hex::encode(poll_sig),
        );
        tls_poll
            .write_all(poll_http_req.as_bytes())
            .await
            .expect("write GET /api/mesh/approvals");
        let mut raw_poll = Vec::new();
        tls_poll
            .read_to_end(&mut raw_poll)
            .await
            .expect("read GET /api/mesh/approvals response");
        let poll_text = String::from_utf8_lossy(&raw_poll);
        assert!(
            poll_text.starts_with("HTTP/1.1 200"),
            "expected 200 OK from GET /api/mesh/approvals, got: {poll_text}"
        );
        let (_, poll_body_str) = poll_text
            .split_once("\r\n\r\n")
            .expect("split poll HTTP headers/body");
        let poll_json: Value =
            serde_json::from_str(poll_body_str.trim()).expect("parse poll response JSON");
        assert_eq!(poll_json["cloud_bytes_sent"], json!(0));
        assert!(poll_json["approvals"].is_array());

        // 7. Shut down cleanly and verify `mesh_active_listener.json` is removed while
        //    `mesh_hub_identity.json` and `mesh_lan_tls_identity.json` remain `0600` on disk!
        let _ = shutdown_tx.send(());
        let served = tokio::time::timeout(std::time::Duration::from_secs(5), server_task)
            .await
            .expect("server_task join within 5s")
            .expect("server_task join")
            .map_err(|e| format!("server error: {e}"));
        assert_eq!(served, Ok(()));
        assert!(
            !active_listener_file.exists(),
            "mesh_active_listener.json must be cleaned up on graceful shutdown"
        );
        assert!(
            hub_id_file.exists() && tls_id_file.exists(),
            "persisted hub and LAN TLS identity files must remain on disk across restarts"
        );
        #[cfg(unix)]
        {
            use std::os::unix::fs::MetadataExt;
            for f in [&hub_id_file, &tls_id_file] {
                let meta = std::fs::symlink_metadata(f).expect("stat persisted identity");
                assert_eq!(
                    meta.mode() & 0o777,
                    0o600,
                    "{} must remain owner-only 0600",
                    f.display()
                );
                assert_eq!(meta.nlink(), 1);
            }
        }
    }

    async fn acquire_port_8443_test_permit() -> tokio::sync::OwnedSemaphorePermit {
        crate::cli::mobile_cmd::acquire_test_port_8443_async().await
    }

    fn build_strict_qr_pin_test_connector(
        expected_cert_sha256: [u8; 32],
    ) -> tokio_rustls::TlsConnector {
        #[derive(Debug)]
        struct Verifier {
            expected_cert_sha256: [u8; 32],
            provider: Arc<rustls::crypto::CryptoProvider>,
        }

        impl rustls::client::danger::ServerCertVerifier for Verifier {
            fn verify_server_cert(
                &self,
                end_entity: &rustls_pki_types::CertificateDer<'_>,
                _intermediates: &[rustls_pki_types::CertificateDer<'_>],
                _server_name: &rustls_pki_types::ServerName<'_>,
                _ocsp_response: &[u8],
                now: rustls_pki_types::UnixTime,
            ) -> std::result::Result<rustls::client::danger::ServerCertVerified, rustls::Error>
            {
                let parsed =
                    device_mesh::parse_x509_der_certificate(end_entity.as_ref()).map_err(|_| {
                        rustls::Error::InvalidCertificate(rustls::CertificateError::BadEncoding)
                    })?;
                let now_s = now.as_secs() as i64;
                if now_s < parsed.not_before_unix_s {
                    return Err(rustls::Error::InvalidCertificate(
                        rustls::CertificateError::NotValidYet,
                    ));
                }
                if now_s > parsed.not_after_unix_s {
                    return Err(rustls::Error::InvalidCertificate(
                        rustls::CertificateError::Expired,
                    ));
                }
                let actual_sha = device_mesh::sha256_bytes(end_entity.as_ref());
                if !device_mesh::ct_eq(&actual_sha, &self.expected_cert_sha256) {
                    return Err(rustls::Error::InvalidCertificate(
                        rustls::CertificateError::UnknownIssuer,
                    ));
                }
                Ok(rustls::client::danger::ServerCertVerified::assertion())
            }

            fn verify_tls12_signature(
                &self,
                message: &[u8],
                cert: &rustls_pki_types::CertificateDer<'_>,
                dss: &rustls::DigitallySignedStruct,
            ) -> std::result::Result<rustls::client::danger::HandshakeSignatureValid, rustls::Error>
            {
                rustls::crypto::verify_tls12_signature(
                    message,
                    cert,
                    dss,
                    &self.provider.signature_verification_algorithms,
                )
            }

            fn verify_tls13_signature(
                &self,
                message: &[u8],
                cert: &rustls_pki_types::CertificateDer<'_>,
                dss: &rustls::DigitallySignedStruct,
            ) -> std::result::Result<rustls::client::danger::HandshakeSignatureValid, rustls::Error>
            {
                rustls::crypto::verify_tls13_signature(
                    message,
                    cert,
                    dss,
                    &self.provider.signature_verification_algorithms,
                )
            }

            fn supported_verify_schemes(&self) -> Vec<rustls::SignatureScheme> {
                self.provider
                    .signature_verification_algorithms
                    .supported_schemes()
            }
        }

        let provider = Arc::new(rustls::crypto::aws_lc_rs::default_provider());
        let mut cfg = rustls::ClientConfig::builder_with_provider(Arc::clone(&provider))
            .with_safe_default_protocol_versions()
            .expect("rustls safe default protocol versions")
            .dangerous()
            .with_custom_certificate_verifier(Arc::new(Verifier {
                expected_cert_sha256,
                provider,
            }))
            .with_no_client_auth();
        cfg.alpn_protocols = vec![b"http/1.1".to_vec()];
        tokio_rustls::TlsConnector::from(Arc::new(cfg))
    }

    #[tokio::test]
    async fn m1_pair_first_pre_generated_qr_adopted_by_evolve_server_and_pairs_end_to_end() {
        use tokio::io::{AsyncReadExt, AsyncWriteExt};

        let _port_guard = acquire_port_8443_test_permit().await;
        let tmp = tempfile::tempdir().expect("tempdir");
        assert!(
            !tmp.path().join(".selfware").exists(),
            "workspace must start completely clean without .selfware"
        );

        // Choose default 8443 when free on the host, or a reserved loopback port if an external
        // host daemon outside cargo test already occupies 127.0.0.1:8443.
        let (target_tls_port, use_explicit_bind) =
            match std::net::TcpListener::bind(("127.0.0.1", DEFAULT_MESH_TLS_PORT)) {
                Ok(probe) => {
                    drop(probe);
                    (DEFAULT_MESH_TLS_PORT, false)
                }
                Err(_) => {
                    let probe =
                        std::net::TcpListener::bind("127.0.0.1:0").expect("reserve loopback port");
                    let p = probe.local_addr().unwrap().port();
                    drop(probe);
                    (p, true)
                }
            };
        let explicit_ep = format!("https://127.0.0.1:{target_tls_port}");

        // 1. Pair-first: `mobile pair` runs BEFORE `EvolveServer` is constructed or started!
        let pre_bundle = crate::cli::mobile_cmd::build_sovereign_mesh_pairing_bundle_for_project(
            tmp.path(),
            if use_explicit_bind {
                Some(explicit_ep.as_str())
            } else {
                None
            },
            true,
        )
        .expect("pair-first bundle on clean workspace");
        assert_eq!(pre_bundle["ok"], json!(true));
        assert_eq!(pre_bundle["endpoint"], json!(explicit_ep));
        assert!(
            tmp.path()
                .join(".selfware")
                .join("mesh_hub_identity.json")
                .exists()
                && tmp
                    .path()
                    .join(".selfware")
                    .join(device_mesh::MESH_LAN_TLS_IDENTITY_FILENAME)
                    .exists(),
            "pair-first must persist both mesh_hub_identity.json and mesh_lan_tls_identity.json"
        );

        let pre_pairing_uri = pre_bundle["pairing_uri"]
            .as_str()
            .expect("pre_pairing_uri")
            .to_string();
        let parsed_qr = url::Url::parse(&pre_pairing_uri).expect("parse pre-generated QR URI");
        let qr_params: HashMap<String, String> = parsed_qr.query_pairs().into_owned().collect();
        let qr_ep = qr_params.get("ep").expect("QR ep").clone();
        let qr_pk_hex = qr_params.get("pk").expect("QR pk").clone();
        let qr_sec_hex = qr_params.get("sec").expect("QR sec").clone();
        let qr_fp_hex = qr_params.get("fp").expect("QR fp").clone();
        let qr_tls_fp_hex = qr_params.get("tls_fp").expect("QR tls_fp").clone();
        assert_eq!(qr_ep, explicit_ep);
        assert_eq!(qr_tls_fp_hex.len(), 64);

        let qr_desktop_pk = device_mesh::hex_decode_exact::<32>(&qr_pk_hex).expect("decode QR pk");
        let qr_secret = device_mesh::hex_decode_exact::<32>(&qr_sec_hex).expect("decode QR sec");
        let qr_tls_pin =
            device_mesh::hex_decode_exact::<32>(&qr_tls_fp_hex).expect("decode QR tls_fp");

        // 2. Now construct and start `EvolveServer` AFTER `mobile pair` has already emitted the QR.
        let mut server =
            EvolveServer::for_project(Graph::default(), tmp.path()).expect("for_project");
        if use_explicit_bind {
            server = server.with_mesh_tls_bind_addr(std::net::SocketAddr::from((
                [127, 0, 0, 1],
                target_tls_port,
            )));
        }
        let shutdown_notify = Arc::new(tokio::sync::Notify::new());
        let shutdown_trigger = Arc::clone(&shutdown_notify);
        let server_bg = server.clone();
        let server_task = tokio::spawn(async move {
            for attempt in 0..8 {
                let probe_http =
                    std::net::TcpListener::bind("127.0.0.1:0").expect("probe free HTTP port");
                let candidate_http_port = probe_http.local_addr().unwrap().port();
                drop(probe_http);
                let waiter = Arc::clone(&shutdown_notify);
                match server_bg
                    .start_with_shutdown(candidate_http_port, async move {
                        waiter.notified().await;
                    })
                    .await
                {
                    Ok(()) => return Ok(()),
                    Err(e) if attempt < 7 && e.to_string().contains("Address already in use") => {
                        continue;
                    }
                    Err(e) => return Err(e),
                }
            }
            unreachable!()
        });

        let bound_tls = tokio::time::timeout(std::time::Duration::from_secs(5), async {
            loop {
                let p = server.bound_mesh_tls_port();
                if p > 0 {
                    break p;
                }
                tokio::time::sleep(std::time::Duration::from_millis(10)).await;
            }
        })
        .await
        .expect("EvolveServer must bind mesh TLS port within 5s");
        assert_eq!(bound_tls, target_tls_port);
        assert_eq!(server.mesh_hub().desktop_public_key_hex(), qr_pk_hex);
        let server_tls = server
            .mesh_hub()
            .runtime_or_persisted_pinned_lan_tls_identity(&[])
            .expect("server_tls");
        assert_eq!(
            server_tls.cert_sha256_hex, qr_tls_fp_hex,
            "EvolveServer starting after `mobile pair` must adopt the exact pre-generated QR TLS cert DER SHA-256"
        );

        // 3. Mobile client pairs cleanly using ONLY the pre-generated QR!
        let pinned_connector = build_strict_qr_pin_test_connector(qr_tls_pin);
        let connect_addr = std::net::SocketAddr::from(([127, 0, 0, 1], bound_tls));
        let sni = rustls_pki_types::ServerName::from(connect_addr.ip());

        let mobile_seed = [0x6bu8; 32];
        let mobile_pk = device_mesh::ed25519_public_key(&mobile_seed);
        let mobile_pk_hex = hex::encode(mobile_pk);
        let pair_ts_ms = std::time::SystemTime::now()
            .duration_since(std::time::UNIX_EPOCH)
            .expect("clock")
            .as_millis() as u64;
        let totp_code =
            device_mesh::totp_6digit(&qr_secret, pair_ts_ms, device_mesh::DEFAULT_TOTP_STEP_SECS);
        let pair_tx = device_mesh::build_pair_transcript(
            "iphone-pair-first",
            &mobile_pk_hex,
            &totp_code,
            pair_ts_ms,
        );
        let hmac_bytes = device_mesh::hmac_sha256(&qr_secret, pair_tx.as_bytes());
        let mobile_sig = device_mesh::ed25519_sign(&mobile_seed, pair_tx.as_bytes());
        let pair_req_body = serde_json::to_vec(&json!({
            "device_id": "iphone-pair-first",
            "device_name": "iPhone Pair-First",
            "platform": "ios",
            "device_public_key_hex": mobile_pk_hex,
            "totp_code": totp_code,
            "timestamp_ms": pair_ts_ms,
            "hmac_hex": hex::encode(hmac_bytes),
            "device_signature_hex": hex::encode(mobile_sig),
        }))
        .expect("serialize pair JSON");

        let tcp_pair = tokio::net::TcpStream::connect(connect_addr)
            .await
            .expect("TCP connect for pair-first POST /api/mesh/pair");
        let mut tls_pair = pinned_connector
            .connect(sni, tcp_pair)
            .await
            .expect("pre-generated QR tls_fp handshake must succeed against EvolveServer");
        let pair_http_req = format!(
            "POST /api/mesh/pair HTTP/1.1\r\nHost: 127.0.0.1:{bound_tls}\r\nContent-Type: application/json\r\nContent-Length: {}\r\nConnection: close\r\n\r\n",
            pair_req_body.len()
        );
        tls_pair
            .write_all(pair_http_req.as_bytes())
            .await
            .expect("write pair headers");
        tls_pair
            .write_all(&pair_req_body)
            .await
            .expect("write pair body");
        let mut raw_pair = Vec::new();
        tls_pair
            .read_to_end(&mut raw_pair)
            .await
            .expect("read pair response");
        let pair_text = String::from_utf8_lossy(&raw_pair);
        assert!(
            pair_text.starts_with("HTTP/1.1 200"),
            "expected 200 OK from pair-first POST /api/mesh/pair, got: {pair_text}"
        );
        let (_, pair_body_str) = pair_text.split_once("\r\n\r\n").expect("split HTTP body");
        let pair_json: Value = serde_json::from_str(pair_body_str.trim()).expect("parse pair JSON");
        assert_eq!(pair_json["status"], json!("paired"));
        assert_eq!(pair_json["device_id"], json!("iphone-pair-first"));
        assert_eq!(
            pair_json["desktop_public_key_hex"].as_str(),
            Some(qr_pk_hex.as_str())
        );
        assert_eq!(
            pair_json["desktop_fingerprint_hex"].as_str(),
            Some(qr_fp_hex.as_str())
        );
        let ack_tx = device_mesh::build_paired_ack_transcript(
            "iphone-pair-first",
            &mobile_pk_hex,
            pair_ts_ms,
        );
        let ack_sig = device_mesh::hex_decode_exact::<64>(
            pair_json["desktop_signature_hex"]
                .as_str()
                .expect("desktop_signature_hex"),
        )
        .expect("decode desktop ack sig");
        assert!(
            device_mesh::ed25519_verify(&qr_desktop_pk, ack_tx.as_bytes(), &ack_sig),
            "desktop Ed25519 pair-ack signature must verify against pre-generated QR desktop public key"
        );
        assert_eq!(server.mesh_hub().list_paired_devices().len(), 1);

        shutdown_trigger.notify_waiters();
        let _ = tokio::time::timeout(std::time::Duration::from_secs(5), server_task)
            .await
            .expect("server shutdown");
    }

    #[tokio::test]
    async fn m1_busy_8443_dummy_listener_falls_back_to_ephemeral_port_and_mobile_pair_discovers_and_pairs_cleanly(
    ) {
        use tokio::io::{AsyncReadExt, AsyncWriteExt};

        let _port_guard = acquire_port_8443_test_permit().await;
        let tmp = tempfile::tempdir().expect("tempdir");

        // Hold `127.0.0.1:8443` busy with an unrelated dummy socket (or observe it already held by an
        // external host process) so:
        //   (1) CLI-first `mobile pair` (before `EvolveServer` starts) fails closed instead of
        //       pointing a QR at the foreign `:8443` listener; and
        //   (2) Server-first `EvolveServer` with non-zero HTTP port falls back from `:8443` to an
        //       ephemeral TLS port, writes `mesh_active_listener.json`, and `mobile pair` discovers it!
        let _dummy_8443 = std::net::TcpListener::bind(("127.0.0.1", DEFAULT_MESH_TLS_PORT)).ok();

        let cli_first_err = crate::cli::mobile_cmd::build_sovereign_mesh_pairing_bundle_for_project(
            tmp.path(),
            None,
            false,
        )
        .expect_err(
            "CLI-first mobile pair must fail closed when 127.0.0.1:8443 is occupied by a foreign listener",
        );
        let cli_first_msg = cli_first_err.to_string();
        assert!(
            cli_first_msg.contains("127.0.0.1:8443")
                && cli_first_msg.contains("self-evolve")
                && cli_first_msg.contains("--endpoint"),
            "expected actionable busy-8443 error in CLI-first mode, got: {cli_first_msg}"
        );
        assert!(
            !tmp.path()
                .join(".selfware")
                .join(device_mesh::MESH_LAN_TLS_IDENTITY_FILENAME)
                .exists(),
            "failed CLI-first mobile pair on busy 8443 must not emit or persist a LAN TLS QR pin"
        );

        let server = EvolveServer::for_project(Graph::default(), tmp.path()).expect("for_project");
        let shutdown_notify = Arc::new(tokio::sync::Notify::new());
        let shutdown_trigger = Arc::clone(&shutdown_notify);
        let server_bg = server.clone();
        let server_task = tokio::spawn(async move {
            for attempt in 0..8 {
                let probe_http =
                    std::net::TcpListener::bind("127.0.0.1:0").expect("probe free port");
                let candidate_port = probe_http.local_addr().unwrap().port();
                drop(probe_http);
                let waiter = Arc::clone(&shutdown_notify);
                match server_bg
                    .start_with_shutdown(candidate_port, async move {
                        waiter.notified().await;
                    })
                    .await
                {
                    Ok(()) => return Ok(()),
                    Err(e) if attempt < 7 && e.to_string().contains("Address already in use") => {
                        continue;
                    }
                    Err(e) => return Err(e),
                }
            }
            unreachable!()
        });

        let bound_tls = tokio::time::timeout(std::time::Duration::from_secs(5), async {
            loop {
                let p = server.bound_mesh_tls_port();
                if p > 0 {
                    break p;
                }
                tokio::time::sleep(std::time::Duration::from_millis(10)).await;
            }
        })
        .await
        .expect("server must bind ephemeral mesh TLS port when 8443 is busy");
        assert!(bound_tls > 0);
        assert_ne!(
            bound_tls, DEFAULT_MESH_TLS_PORT,
            "EvolveServer must fall back to an ephemeral port != 8443 when 127.0.0.1:8443 is occupied"
        );

        // Run `mobile pair` (with `--endpoint` omitted) directly against `tmp.path()`:
        // `discover_live_active_tls_listener_endpoint` performs a live TLS handshake against the
        // ephemeral port in `mesh_active_listener.json`, ignores the dummy `:8443` socket completely,
        // and returns the exact ephemeral endpoint + matching `tls_fp`!
        let discovered_bundle =
            crate::cli::mobile_cmd::build_sovereign_mesh_pairing_bundle_for_project(
                tmp.path(),
                None,
                true,
            )
            .expect("mobile pair must discover fallback ephemeral TLS port when 8443 is busy");
        let expected_ep = format!("https://127.0.0.1:{bound_tls}");
        assert_eq!(
            discovered_bundle["endpoint"],
            json!(expected_ep),
            "mobile pair must discover exact ephemeral fallback port and ignore dummy :8443 socket"
        );

        let pairing_uri = discovered_bundle["pairing_uri"]
            .as_str()
            .expect("pairing_uri");
        let parsed_qr = url::Url::parse(pairing_uri).expect("parse QR URI");
        let qr_params: HashMap<String, String> = parsed_qr.query_pairs().into_owned().collect();
        let qr_pk_hex = qr_params.get("pk").expect("QR pk");
        let qr_sec_hex = qr_params.get("sec").expect("QR sec");
        let qr_tls_fp_hex = qr_params.get("tls_fp").expect("QR tls_fp");
        let qr_desktop_pk = device_mesh::hex_decode_exact::<32>(qr_pk_hex).expect("decode QR pk");
        let qr_secret = device_mesh::hex_decode_exact::<32>(qr_sec_hex).expect("decode QR sec");
        let qr_tls_pin =
            device_mesh::hex_decode_exact::<32>(qr_tls_fp_hex).expect("decode QR tls_fp");

        // Complete real TLS-pinned `POST /api/mesh/pair` against the ephemeral port!
        let pinned_connector = build_strict_qr_pin_test_connector(qr_tls_pin);
        let connect_addr = std::net::SocketAddr::from(([127, 0, 0, 1], bound_tls));
        let sni = rustls_pki_types::ServerName::from(connect_addr.ip());
        let mobile_seed = [0x8du8; 32];
        let mobile_pk = device_mesh::ed25519_public_key(&mobile_seed);
        let mobile_pk_hex = hex::encode(mobile_pk);
        let pair_ts_ms = std::time::SystemTime::now()
            .duration_since(std::time::UNIX_EPOCH)
            .expect("clock")
            .as_millis() as u64;
        let totp_code = discovered_bundle["totp_code"]
            .as_str()
            .expect("totp_code")
            .to_string();
        let pair_tx = device_mesh::build_pair_transcript(
            "seeker-busy-8443",
            &mobile_pk_hex,
            &totp_code,
            pair_ts_ms,
        );
        let hmac_bytes = device_mesh::hmac_sha256(&qr_secret, pair_tx.as_bytes());
        let mobile_sig = device_mesh::ed25519_sign(&mobile_seed, pair_tx.as_bytes());
        let pair_req_body = serde_json::to_vec(&json!({
            "device_id": "seeker-busy-8443",
            "device_name": "Seeker Busy 8443 Fallback",
            "platform": "seeker",
            "device_public_key_hex": mobile_pk_hex,
            "totp_code": totp_code,
            "timestamp_ms": pair_ts_ms,
            "hmac_hex": hex::encode(hmac_bytes),
            "device_signature_hex": hex::encode(mobile_sig),
        }))
        .expect("serialize pair JSON");

        let tcp_pair = tokio::net::TcpStream::connect(connect_addr)
            .await
            .expect("TCP connect to ephemeral fallback port");
        let mut tls_pair = pinned_connector
            .connect(sni, tcp_pair)
            .await
            .expect("QR-pinned TLS handshake on ephemeral fallback port");
        let pair_http_req = format!(
            "POST /api/mesh/pair HTTP/1.1\r\nHost: 127.0.0.1:{bound_tls}\r\nContent-Type: application/json\r\nContent-Length: {}\r\nConnection: close\r\n\r\n",
            pair_req_body.len()
        );
        tls_pair
            .write_all(pair_http_req.as_bytes())
            .await
            .expect("write pair headers");
        tls_pair
            .write_all(&pair_req_body)
            .await
            .expect("write pair body");
        let mut raw_pair = Vec::new();
        tls_pair
            .read_to_end(&mut raw_pair)
            .await
            .expect("read pair response");
        let pair_text = String::from_utf8_lossy(&raw_pair);
        assert!(
            pair_text.starts_with("HTTP/1.1 200"),
            "expected 200 OK on ephemeral fallback port, got: {pair_text}"
        );
        let (_, pair_body_str) = pair_text.split_once("\r\n\r\n").expect("split HTTP body");
        let pair_json: Value = serde_json::from_str(pair_body_str.trim()).expect("parse pair JSON");
        assert_eq!(pair_json["status"], json!("paired"));
        let ack_tx = device_mesh::build_paired_ack_transcript(
            "seeker-busy-8443",
            &mobile_pk_hex,
            pair_ts_ms,
        );
        let ack_sig = device_mesh::hex_decode_exact::<64>(
            pair_json["desktop_signature_hex"]
                .as_str()
                .expect("desktop_signature_hex"),
        )
        .expect("decode ack sig");
        assert!(device_mesh::ed25519_verify(
            &qr_desktop_pk,
            ack_tx.as_bytes(),
            &ack_sig
        ));
        assert_eq!(server.mesh_hub().list_paired_devices().len(), 1);

        shutdown_trigger.notify_waiters();
        let _ = tokio::time::timeout(std::time::Duration::from_secs(5), server_task)
            .await
            .expect("server shutdown");
    }

    #[tokio::test]
    async fn mb2_evolve_server_blocks_live_san_rotation_and_fails_closed_on_stale_listener_record()
    {
        let tmp = tempfile::tempdir().expect("tempdir");
        let server = EvolveServer::for_project(Graph::default(), tmp.path()).expect("for_project");
        let (shutdown_tx, shutdown_rx) = tokio::sync::oneshot::channel::<()>();
        let server_bg = server.clone();
        let server_task = tokio::spawn(async move {
            server_bg
                .start_with_shutdown(0, async move {
                    let _ = shutdown_rx.await;
                })
                .await
        });

        let bound_tls = tokio::time::timeout(std::time::Duration::from_secs(5), async {
            loop {
                let p = server.bound_mesh_tls_port();
                if p > 0 {
                    break p;
                }
                tokio::time::sleep(std::time::Duration::from_millis(10)).await;
            }
        })
        .await
        .expect("EvolveServer must bind mesh TLS port within 5s");

        let tls_file = tmp
            .path()
            .join(".selfware")
            .join(device_mesh::MESH_LAN_TLS_IDENTITY_FILENAME);
        let before_bytes = std::fs::read(&tls_file).expect("read mesh_lan_tls_identity.json");
        let serving_tls = server
            .mesh_hub()
            .runtime_or_persisted_pinned_lan_tls_identity(&[])
            .expect("serving TLS identity");

        // 1. Running `mobile pair --endpoint https://192.168.1.50:<port>` while EvolveServer is
        //    actively serving `127.0.0.1` MUST fail closed without rotating `mesh_lan_tls_identity.json`!
        let lan_ep = format!("https://192.168.1.50:{bound_tls}");
        assert!(
            crate::cli::mobile_cmd::build_sovereign_mesh_pairing_bundle_for_project(
                tmp.path(),
                Some(&lan_ep),
                false,
            )
            .is_err(),
            "MB2: mobile pair requesting new SAN IP must fail closed under a running EvolveServer"
        );
        assert_eq!(
            std::fs::read(&tls_file).expect("re-read mesh_lan_tls_identity.json"),
            before_bytes,
            "MB2: mesh_lan_tls_identity.json must not rotate out from under a running server"
        );

        let _ = shutdown_tx.send(());
        let served = tokio::time::timeout(std::time::Duration::from_secs(5), server_task)
            .await
            .expect("server_task join within 5s")
            .expect("server_task join");
        assert!(served.is_ok());

        // 2. If a stale `mesh_active_listener.json` remains on disk after an abnormal crash
        //    (unreachable closed port), `mobile pair` fails closed (`Err`) rather than silently
        //    defaulting to `https://127.0.0.1:8443`!
        let stale_ep = format!("https://127.0.0.1:{bound_tls}");
        server
            .mesh_hub()
            .write_active_tls_listener_record(&stale_ep, &serving_tls)
            .expect("simulate crashed server leaving stale mesh_active_listener.json");
        assert!(
            crate::cli::mobile_cmd::build_sovereign_mesh_pairing_bundle_for_project(
                tmp.path(),
                None,
                false,
            )
            .is_err(),
            "MB2: failed mesh_active_listener.json probe must fail closed rather than defaulting to :8443"
        );
    }

    #[test]
    fn resolve_mesh_tls_bind_addr_rejects_env_zero_port_while_preserving_internal_ephemeral_zero() {
        let _env = crate::test_support::EnvGuard::capture(&["SELFWARE_MESH_TLS_ADDR"]);
        let tmp = tempfile::tempdir().unwrap();

        // 1. Default internal `http_port == 0` uses ephemeral port `0` when env is unset.
        std::env::remove_var("SELFWARE_MESH_TLS_ADDR");
        let srv = EvolveServer::for_project(Graph::default(), tmp.path()).unwrap();
        let (default_ephemeral, explicit) = srv.resolve_mesh_tls_bind_addr(0).unwrap();
        assert_eq!(default_ephemeral.port(), 0);
        assert!(!explicit);

        // 2. Explicit programmatic `.with_mesh_tls_bind_addr(127.0.0.1:0)` remains allowed for tests.
        let srv_builder_zero = EvolveServer::for_project(Graph::default(), tmp.path())
            .unwrap()
            .with_mesh_tls_bind_addr("127.0.0.1:0".parse().unwrap());
        let (builder_addr, builder_explicit) =
            srv_builder_zero.resolve_mesh_tls_bind_addr(8888).unwrap();
        assert_eq!(builder_addr.port(), 0);
        assert!(builder_explicit);

        // 3. User `SELFWARE_MESH_TLS_ADDR=127.0.0.1:0` MUST be rejected fail-closed.
        std::env::set_var("SELFWARE_MESH_TLS_ADDR", "127.0.0.1:0");
        let err = srv
            .resolve_mesh_tls_bind_addr(8888)
            .expect_err("SELFWARE_MESH_TLS_ADDR=127.0.0.1:0 must fail closed");
        assert!(
            err.to_string().contains("SELFWARE_MESH_TLS_ADDR") && err.to_string().contains(":0"),
            "expected port :0 rejection, got: {err:#}"
        );
    }

    #[tokio::test]
    async fn p3_3_xray_concept_index_caches_coalesces_single_flight_and_preserves_prior_on_fault() {
        use axum::body::Body;
        use axum::http::Request;
        use tower::ServiceExt;

        async fn get_xray(router: &Router, uri: &str) -> (StatusCode, Value) {
            let resp = router
                .clone()
                .oneshot(Request::builder().uri(uri).body(Body::empty()).unwrap())
                .await
                .unwrap();
            let status = resp.status();
            let bytes = axum::body::to_bytes(resp.into_body(), usize::MAX)
                .await
                .unwrap();
            (status, serde_json::from_slice(&bytes).unwrap())
        }

        let tmp = tempfile::tempdir().expect("tempdir");
        let src_dir = tmp.path().join("src");
        std::fs::create_dir_all(&src_dir).expect("mkdir src");
        let lib_rs = src_dir.join("lib.rs");
        std::fs::write(
            &lib_rs,
            "pub struct InitialConcept;\npub trait CoreRole {}\nimpl CoreRole for InitialConcept {}\n",
        )
        .expect("write initial lib.rs");

        let server = EvolveServer::for_project(Graph::default(), tmp.path()).expect("for_project");
        let router = server.router();
        assert_eq!(
            server.concept_index_build_count(),
            1,
            "initial EvolveServer::for_project builds ConceptIndex once"
        );

        // 1. Cache reuse: repeated GETs to `/api/xray` and `/api/xray/hubs` when `src/` is
        //    unchanged reuse the cached `ConceptIndex` with 0 AST rebuilds!
        for _ in 0..4 {
            let (st1, body1) = get_xray(&router, "/api/xray?concept=InitialConcept").await;
            assert_eq!(st1, StatusCode::OK, "{body1}");
            assert_eq!(body1["concept"], json!("InitialConcept"));
            let (st2, body2) = get_xray(&router, "/api/xray/hubs?limit=10").await;
            assert_eq!(st2, StatusCode::OK, "{body2}");
            assert_eq!(body2["complete"], json!(true));
        }
        assert_eq!(
            server.concept_index_build_count(),
            1,
            "unchanged src/ must reuse cached ConceptIndex without rebuilding"
        );

        // 2. Single-flight coalescing + invalidation on `src/*.rs` change:
        //    Modify `src/lib.rs` and fire 16 concurrent GETs across `/api/xray` and `/api/xray/hubs`.
        //    All 16 must see `AddedConcept` while `ConceptIndex::build` runs at most ONCE!
        std::fs::write(
            &lib_rs,
            "pub struct InitialConcept;\npub struct AddedConcept;\npub trait CoreRole {}\nimpl CoreRole for AddedConcept {}\n",
        )
        .expect("update lib.rs");

        let barrier = Arc::new(tokio::sync::Barrier::new(16));
        let mut handles = Vec::with_capacity(16);
        for i in 0..16 {
            let r = router.clone();
            let b = Arc::clone(&barrier);
            let uri = if i % 2 == 0 {
                "/api/xray?concept=AddedConcept"
            } else {
                "/api/xray/hubs?limit=10"
            };
            handles.push(tokio::spawn(async move {
                b.wait().await;
                get_xray(&r, uri).await
            }));
        }
        for (i, h) in handles.into_iter().enumerate() {
            let (st, payload) = h.await.expect("join concurrent xray task");
            assert_eq!(st, StatusCode::OK, "request {i}: {payload}");
            if i % 2 == 0 {
                assert_eq!(payload["concept"], json!("AddedConcept"));
            } else {
                assert!(payload["concept_count"].as_u64().unwrap_or(0) >= 3);
            }
        }
        assert_eq!(
            server.concept_index_build_count(),
            2,
            "16 concurrent xray requests after 1 src/ change must coalesce into 1 ConceptIndex::build"
        );

        // 3. Preserve prior valid `ConceptIndex` when `src/` becomes temporarily unreadable/faulty!
        #[cfg(unix)]
        {
            use std::os::unix::fs::PermissionsExt;
            let is_root = unsafe { libc::geteuid() == 0 };
            if !is_root {
                struct RestorePerm(PathBuf);
                impl Drop for RestorePerm {
                    fn drop(&mut self) {
                        let _ = std::fs::set_permissions(
                            &self.0,
                            std::fs::Permissions::from_mode(0o700),
                        );
                    }
                }
                let _guard = RestorePerm(src_dir.clone());
                std::fs::set_permissions(&src_dir, std::fs::Permissions::from_mode(0o000))
                    .expect("chmod 000 src/");

                let (st_xray, body_xray) =
                    get_xray(&router, "/api/xray?concept=AddedConcept").await;
                assert_eq!(
                    st_xray,
                    StatusCode::OK,
                    "unreadable src/ must preserve prior valid ConceptIndex: {body_xray}"
                );
                assert_eq!(body_xray["concept"], json!("AddedConcept"));

                let (st_hubs, body_hubs) = get_xray(&router, "/api/xray/hubs?limit=10").await;
                assert_eq!(st_hubs, StatusCode::OK, "{body_hubs}");
                assert!(
                    body_hubs["concept_count"].as_u64().unwrap_or(0) >= 3,
                    "unreadable src/ must not overwrite hubs with empty failed_walk: {body_hubs}"
                );
                assert_eq!(body_hubs["complete"], json!(true));
            }
        }

        // Also test temporarily moving `src/` aside (deterministic even under root in Docker!).
        let moved_src = tmp.path().join("src_temporarily_unavailable");
        std::fs::rename(&src_dir, &moved_src).expect("temporarily move src/ aside");
        let (st_missing, body_missing) = get_xray(&router, "/api/xray?concept=AddedConcept").await;
        std::fs::rename(&moved_src, &src_dir).expect("restore src/");
        assert_eq!(
            st_missing,
            StatusCode::OK,
            "temporarily missing src/ must preserve prior valid ConceptIndex: {body_missing}"
        );
        assert_eq!(body_missing["concept"], json!("AddedConcept"));

        // 4. Once `src/` recovers and gains a new type, the next GET refreshes cleanly!
        std::fs::write(
            &lib_rs,
            "pub struct InitialConcept;\npub struct AddedConcept;\npub struct RecoveredConcept;\n",
        )
        .expect("write recovered lib.rs");
        let (st_rec, body_rec) = get_xray(&router, "/api/xray?concept=RecoveredConcept").await;
        assert_eq!(st_rec, StatusCode::OK, "{body_rec}");
        assert_eq!(body_rec["concept"], json!("RecoveredConcept"));
    }

    #[tokio::test]
    async fn bound_server_lan_tls_pairing_includes_host_sans_without_rotating_and_reports_actionable_loopback_error(
    ) {
        use tokio::io::{AsyncReadExt, AsyncWriteExt};

        // 1. Bind `EvolveServer` on `0.0.0.0:0` with LAN mesh enabled.
        //    Verify initial certificate SANs already embed `127.0.0.1`, `::1`, and all local
        //    sovereign LAN/ULA/Tailscale interface IPs (`discover_local_sovereign_lan_san_ips`).
        let lan_tmp = tempfile::tempdir().expect("lan_tmp");
        std::fs::create_dir_all(lan_tmp.path().join("src")).expect("mkdir src");
        let lan_server = EvolveServer::for_project(Graph::default(), lan_tmp.path())
            .expect("for_project")
            .with_mesh_tls_bind_addr("0.0.0.0:0".parse().unwrap());
        lan_server.set_lan_mesh_enabled(true);
        let (lan_stop_tx, lan_stop_rx) = tokio::sync::oneshot::channel::<()>();
        let lan_bg = lan_server.clone();
        let lan_task = tokio::spawn(async move {
            lan_bg
                .start_with_shutdown(0, async move {
                    let _ = lan_stop_rx.await;
                })
                .await
        });
        let bound_port = tokio::time::timeout(std::time::Duration::from_secs(5), async {
            loop {
                let p = lan_server.bound_mesh_tls_port();
                if p > 0 {
                    break p;
                }
                tokio::time::sleep(std::time::Duration::from_millis(10)).await;
            }
        })
        .await
        .expect("0.0.0.0 EvolveServer must bind mesh TLS port within 5s");

        let tls_file = lan_tmp
            .path()
            .join(".selfware")
            .join(device_mesh::MESH_LAN_TLS_IDENTITY_FILENAME);
        let initial_tls_bytes =
            std::fs::read(&tls_file).expect("read initial mesh_lan_tls_identity.json");
        let initial_tls = lan_server
            .mesh_hub()
            .runtime_or_persisted_pinned_lan_tls_identity(&[])
            .expect("initial TLS identity");
        assert!(
            initial_tls
                .san_ips
                .contains(&std::net::IpAddr::V4(std::net::Ipv4Addr::LOCALHOST)),
            "initial SANs must include 127.0.0.1"
        );
        assert!(
            initial_tls
                .san_ips
                .contains(&std::net::IpAddr::V6(std::net::Ipv6Addr::LOCALHOST)),
            "initial SANs must include ::1"
        );
        let host_lan_ips = device_mesh::DeviceMeshHub::discover_local_sovereign_lan_san_ips();
        for &host_ip in &host_lan_ips {
            assert!(
                initial_tls.san_ips.contains(&host_ip),
                "initial SANs must automatically include host interface IP {host_ip}"
            );
        }

        // Pair against `https://<host-ipv4-lan-ip>:<bound_port>` (when the host has an active IPv4
        // LAN interface) AND `https://localhost:<bound_port>` WITHOUT rotating the live server's TLS key!
        let mut target_endpoints: Vec<(String, std::net::SocketAddr, Option<std::net::IpAddr>)> =
            vec![(
                format!("https://localhost:{bound_port}"),
                std::net::SocketAddr::from(([127, 0, 0, 1], bound_port)),
                None,
            )];
        if let Some(ipv4_lan) = host_lan_ips.iter().copied().find(|ip| ip.is_ipv4()) {
            target_endpoints.push((
                format!("https://{ipv4_lan}:{bound_port}"),
                std::net::SocketAddr::new(ipv4_lan, bound_port),
                Some(ipv4_lan),
            ));
        }

        for (idx, (ep_url, connect_addr, expected_san_ip)) in target_endpoints.iter().enumerate() {
            let bundle = crate::cli::mobile_cmd::build_sovereign_mesh_pairing_bundle_for_project(
                lan_tmp.path(),
                Some(ep_url),
                false,
            )
            .unwrap_or_else(|e| {
                panic!("CLI mobile pair against bound server {ep_url} failed: {e:#}")
            });
            assert_eq!(bundle["endpoint"], json!(ep_url));
            assert_eq!(
                bundle["tls_cert_sha256_hex"].as_str(),
                Some(initial_tls.cert_sha256_hex.as_str()),
                "pairing bundle must pin the live server's existing TLS certificate"
            );
            assert_eq!(
                std::fs::read(&tls_file).expect("re-read mesh_lan_tls_identity.json"),
                initial_tls_bytes,
                "mesh_lan_tls_identity.json must remain byte-for-byte unchanged (zero live TLS rotation)"
            );

            // Complete an actual pinned-TLS `POST /api/mesh/pair` handshake!
            let pairing_uri = bundle["pairing_uri"].as_str().expect("pairing_uri");
            let parsed_qr = url::Url::parse(pairing_uri).expect("parse QR URI");
            let qr_params: HashMap<String, String> = parsed_qr.query_pairs().into_owned().collect();
            let qr_sec =
                device_mesh::hex_decode_exact::<32>(qr_params.get("sec").expect("QR sec")).unwrap();
            let qr_pin =
                device_mesh::hex_decode_exact::<32>(qr_params.get("tls_fp").expect("QR tls_fp"))
                    .unwrap();
            let connector = build_strict_qr_pin_test_connector(qr_pin);
            let sni = match expected_san_ip {
                Some(ip) => rustls_pki_types::ServerName::from(*ip),
                None => rustls_pki_types::ServerName::try_from("localhost".to_string()).unwrap(),
            };

            if idx > 0 {
                lan_server.mesh_hub().advance_test_clock_ms(31_000);
            }
            let dev_id = format!("lan-bound-dev-{idx}");
            let mobile_seed = [0x42u8 + (idx as u8); 32];
            let mobile_pk = device_mesh::ed25519_public_key(&mobile_seed);
            let mobile_pk_hex = hex::encode(mobile_pk);
            let ts_ms = lan_server.mesh_hub().now_ms();
            let totp =
                device_mesh::totp_6digit(&qr_sec, ts_ms, device_mesh::DEFAULT_TOTP_STEP_SECS);
            let tx = device_mesh::build_pair_transcript(&dev_id, &mobile_pk_hex, &totp, ts_ms);
            let mac = device_mesh::hmac_sha256(&qr_sec, tx.as_bytes());
            let sig = device_mesh::ed25519_sign(&mobile_seed, tx.as_bytes());
            let req_body = serde_json::to_vec(&json!({
                "device_id": dev_id,
                "device_name": "Bound LAN Device",
                "platform": "android",
                "device_public_key_hex": mobile_pk_hex,
                "totp_code": totp,
                "timestamp_ms": ts_ms,
                "hmac_hex": hex::encode(mac),
                "device_signature_hex": hex::encode(sig),
            }))
            .unwrap();

            // Connect via loopback into the `0.0.0.0:<bound_port>` wildcard listener while
            // presenting `sni` (`ServerName::from(ipv4_lan)` for LAN IP targets) so `rustls`
            // verifies the live X.509 IP SAN and leaf pin deterministically without triggering
            // macOS `socketfilterfw` incoming-connection prompts on unsigned `/tmp` test binaries.
            let mut tls = {
                let s = tokio::net::TcpStream::connect(("127.0.0.1", bound_port))
                    .await
                    .expect("TCP connect to wildcard-bound mesh TLS listener");
                connector
                    .connect(sni, s)
                    .await
                    .expect("pinned TLS handshake on bound address")
            };
            if let Some(target_ip) = expected_san_ip {
                let peer_certs = tls
                    .get_ref()
                    .1
                    .peer_certificates()
                    .expect("peer X.509 certificate chain");
                let parsed_leaf = device_mesh::parse_x509_der_certificate(peer_certs[0].as_ref())
                    .expect("parse peer leaf X.509 DER");
                let live_sans = parsed_leaf.san_ips().expect("extract live X.509 SAN IPs");
                assert!(
                    live_sans.contains(target_ip),
                    "live TLS certificate SANs must include {target_ip}, got: {live_sans:?}"
                );
            }
            let http_req = format!(
                "POST /api/mesh/pair HTTP/1.1\r\nHost: {connect_addr}\r\nContent-Type: application/json\r\nContent-Length: {}\r\nConnection: close\r\n\r\n",
                req_body.len()
            );
            tls.write_all(http_req.as_bytes()).await.unwrap();
            tls.write_all(&req_body).await.unwrap();
            let mut resp_bytes = Vec::new();
            tls.read_to_end(&mut resp_bytes).await.unwrap();
            let resp_str = String::from_utf8_lossy(&resp_bytes);
            assert!(
                resp_str.starts_with("HTTP/1.1 200"),
                "expected 200 OK from POST /api/mesh/pair on {ep_url}, got: {resp_str}"
            );
        }

        let _ = lan_stop_tx.send(());
        lan_task.await.expect("join").expect("clean shutdown");

        // 2. When `EvolveServer` binds strictly to `127.0.0.1:0`, CLI `mobile pair --endpoint https://<lan-ip>:<port>`
        //    (even when `<lan-ip>` IS covered by the server's X.509 SANs!) MUST fail closed with a
        //    clear actionable error telling the operator to bind `<lan-ip>` or `0.0.0.0`!
        let loop_tmp = tempfile::tempdir().expect("loop_tmp");
        std::fs::create_dir_all(loop_tmp.path().join("src")).expect("mkdir src");
        let extra_covered_lan: std::net::IpAddr = host_lan_ips
            .iter()
            .copied()
            .find(|ip| ip.is_ipv4())
            .unwrap_or_else(|| "192.168.1.77".parse().unwrap());
        let loop_server = EvolveServer::for_project(Graph::default(), loop_tmp.path())
            .expect("for_project")
            .with_mesh_tls_bind_addr("127.0.0.1:0".parse().unwrap())
            .with_mesh_tls_san_ips([extra_covered_lan]);
        let (loop_stop_tx, loop_stop_rx) = tokio::sync::oneshot::channel::<()>();
        let loop_bg = loop_server.clone();
        let loop_task = tokio::spawn(async move {
            loop_bg
                .start_with_shutdown(0, async move {
                    let _ = loop_stop_rx.await;
                })
                .await
        });
        let loop_port = tokio::time::timeout(std::time::Duration::from_secs(5), async {
            loop {
                let p = loop_server.bound_mesh_tls_port();
                if p > 0 {
                    break p;
                }
                tokio::time::sleep(std::time::Duration::from_millis(10)).await;
            }
        })
        .await
        .expect("127.0.0.1 EvolveServer must bind mesh TLS port within 5s");

        let lan_req_url = format!("https://{extra_covered_lan}:{loop_port}");
        let cli_err = crate::cli::mobile_cmd::build_sovereign_mesh_pairing_bundle_for_project(
            loop_tmp.path(),
            Some(&lan_req_url),
            false,
        )
        .expect_err("127.0.0.1-bound server must reject LAN endpoint pairing");
        let cli_msg = format!("{cli_err:#}");
        assert!(
            cli_msg.contains("loopback")
                && cli_msg.contains("0.0.0.0")
                && cli_msg.contains(&extra_covered_lan.to_string())
                && cli_msg.contains("SELFWARE_MESH_TLS_ADDR"),
            "expected actionable loopback bind error naming {extra_covered_lan} and 0.0.0.0, got: {cli_msg}"
        );

        let _ = loop_stop_tx.send(());
        loop_task.await.expect("join").expect("clean shutdown");
    }

    #[tokio::test]
    async fn xray_cached_snapshot_hits_within_ttl_invalidates_on_mutations_and_refreshes_after_ttl()
    {
        use axum::body::Body;
        use axum::http::Request;
        use tower::ServiceExt;

        async fn send_req(
            router: &Router,
            method: &str,
            uri: &str,
            token: Option<&str>,
            body_json: Option<Value>,
        ) -> (StatusCode, Value) {
            let mut builder = Request::builder().method(method).uri(uri);
            if let Some(tok) = token {
                builder = builder.header(SESSION_HEADER, tok);
            }
            let body = match body_json {
                Some(v) => {
                    builder = builder.header("content-type", "application/json");
                    Body::from(serde_json::to_vec(&v).unwrap())
                }
                None => Body::empty(),
            };
            let resp = router
                .clone()
                .oneshot(builder.body(body).unwrap())
                .await
                .unwrap();
            let status = resp.status();
            let bytes = axum::body::to_bytes(resp.into_body(), usize::MAX)
                .await
                .unwrap();
            (status, serde_json::from_slice(&bytes).unwrap())
        }

        let tmp = tempfile::tempdir().expect("tempdir");
        let src_dir = tmp.path().join("src");
        std::fs::create_dir_all(&src_dir).expect("mkdir src");
        std::fs::write(
            src_dir.join("lib.rs"),
            "pub struct CachedAlpha;\npub trait RoleAlpha {}\nimpl RoleAlpha for CachedAlpha {}\n",
        )
        .expect("write initial lib.rs");

        let server = EvolveServer::for_project(Graph::default(), tmp.path())
            .expect("for_project")
            .with_xray_cache_ttl(std::time::Duration::from_millis(800));
        let router = server.router();
        assert_eq!(server.concept_index_build_count(), 1);

        // 1. Cache hit within TTL: refresh once right before timing-sensitive assertions so
        //    800ms of fresh TTL headroom starts now even under heavy parallel CI CPU load,
        //    then verify repeated `/api/xray` and `/api/xray/hubs` reuse the exact
        //    `Arc<ConceptIndex>` in `CachedXraySnapshot` with 0 rebuilds.
        server.invalidate_xray_cache();
        let (st0, b0) = send_req(&router, "GET", "/api/xray?concept=CachedAlpha", None, None).await;
        assert_eq!(st0, StatusCode::OK, "{b0}");
        assert_eq!(server.concept_index_build_count(), 2);
        let snap_before = server
            .xray_cache
            .read()
            .unwrap()
            .as_ref()
            .map(|s| Arc::clone(&s.index))
            .expect("CachedXraySnapshot must be populated");
        let (st1, b1) = send_req(&router, "GET", "/api/xray?concept=CachedAlpha", None, None).await;
        assert_eq!(st1, StatusCode::OK, "{b1}");
        let (st2, b2) = send_req(&router, "GET", "/api/xray/hubs?limit=5", None, None).await;
        assert_eq!(st2, StatusCode::OK, "{b2}");
        assert_eq!(
            server.concept_index_build_count(),
            2,
            "requests within TTL must hit CachedXraySnapshot without rebuilding"
        );
        let snap_after_hit = server
            .xray_cache
            .read()
            .unwrap()
            .as_ref()
            .map(|s| Arc::clone(&s.index))
            .expect("CachedXraySnapshot must remain populated");
        assert!(
            Arc::ptr_eq(&snap_before, &snap_after_hit),
            "cache hit must reuse the exact Arc<ConceptIndex> allocation"
        );

        // 2. Explicit invalidation (`invalidate_xray_cache`) + server-side `/api/ide/write` mutation:
        server.invalidate_xray_cache();
        assert!(
            server.xray_cache.read().unwrap().is_none(),
            "invalidate_xray_cache must clear CachedXraySnapshot"
        );
        let (st3, _) = send_req(&router, "GET", "/api/xray?concept=CachedAlpha", None, None).await;
        assert_eq!(st3, StatusCode::OK);
        assert_eq!(
            server.concept_index_build_count(),
            3,
            "first request after explicit invalidation must rebuild CachedXraySnapshot"
        );

        // Mutate `src/lib.rs` through `POST /api/ide/write` -> invalidates & refreshes cache immediately.
        let (_, doc_body) = send_req(
            &router,
            "GET",
            "/api/ide/document?path=src/lib.rs",
            None,
            None,
        )
        .await;
        let expected_hash = doc_body["hash"]
            .as_str()
            .expect("document hash")
            .to_string();
        let (wr_st, wr_body) = send_req(
            &router,
            "POST",
            "/api/ide/write",
            Some(server.session_token()),
            Some(json!({
                "path": "src/lib.rs",
                "content": "pub struct CachedAlpha;\npub struct MutatedBeta;\n",
                "expected_hash": expected_hash,
            })),
        )
        .await;
        assert_eq!(wr_st, StatusCode::OK, "{wr_body}");
        let builds_after_write = server.concept_index_build_count();
        assert!(builds_after_write >= 4);
        let (st_beta, body_beta) =
            send_req(&router, "GET", "/api/xray?concept=MutatedBeta", None, None).await;
        assert_eq!(st_beta, StatusCode::OK, "{body_beta}");
        assert_eq!(body_beta["concept"], json!("MutatedBeta"));

        // 3. TTL expiry refresh: wait past the 800ms TTL without mutating any file and verify the
        //    next `/api/xray` request expires the stale snapshot and refreshes `CachedXraySnapshot`,
        //    followed by cache hits within the new TTL window!
        let builds_before_ttl = server.concept_index_build_count();
        tokio::time::sleep(std::time::Duration::from_millis(950)).await;
        let (st_ttl, _) =
            send_req(&router, "GET", "/api/xray?concept=MutatedBeta", None, None).await;
        assert_eq!(st_ttl, StatusCode::OK);
        assert_eq!(
            server.concept_index_build_count(),
            builds_before_ttl + 1,
            "expired TTL must trigger 1 fresh ConceptIndex build"
        );
        let (st_hit_after_ttl, _) =
            send_req(&router, "GET", "/api/xray/hubs?limit=5", None, None).await;
        assert_eq!(st_hit_after_ttl, StatusCode::OK);
        assert_eq!(
            server.concept_index_build_count(),
            builds_before_ttl + 1,
            "request immediately after TTL refresh must hit the refreshed cache"
        );
    }
}
