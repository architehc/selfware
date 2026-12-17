//! Automatic zero-internet offline neural fallback (`FunctionGemma 270M` via
//! in-process [`NativeGemma3Engine`]).
//!
//! Strict invariants (`SPEC.md` §3.4 & `AGENTS.md` Rules 3–5):
//! - **NEVER** invokes `ensure_embedded_functiongemma_server()` (`EngineKind::StubHarness`).
//!   If no verified local GGUF exists on disk, fails honestly with a download/import
//!   diagnostic rather than masquerading a non-neural stub as inference.
//! - Resolves cached, symlink-checked, SHA-256 / GGUF-header verified local weights
//!   (`functiongemma-270m-boot-rlvr-v6.1-{q8_0,q6_k}.gguf` -> `v5` ->
//!   `functiongemma-270m-it-UD-Q6_K_XL.gguf`) or user-selected larger local GGUF.
//! - Spawns genuine in-process pure-Rust neural inference on `127.0.0.1` loopback
//!   (`spawn_native_openai_server_with_config`), guaranteeing `0` outbound network bytes
//!   once `OfflineFallbackState::ActiveOfflineFallback` latches.
//! - Emits the honest capability banner and never claims `BLOOM` cloud/deep
//!   verification while running on Reflex fallback.
//! - Runs a bounded `15s` background primary-endpoint probe ONLY when `air_gap == false`,
//!   enabling `/restore-primary` (`T122`) once the primary backend recovers.

use std::collections::VecDeque;
use std::path::{Path, PathBuf};
use std::sync::atomic::{AtomicBool, AtomicU64, Ordering};
use std::sync::{Arc, Mutex};
use std::time::Duration;

use anyhow::{bail, Context, Result};
use chrono::Utc;
use serde::{Deserialize, Serialize};
use tokio::sync::watch;

use super::endpoint_scout::{is_endpoint_down_error, probe_openai_endpoint, ScoutedEndpoint};
use super::model::{
    boot_dir, find_boot_model_spec, resolve_boot_model_context, sha256_file,
    validate_custom_boot_gemma3_gguf, verify_any_boot_model_file, verify_model_file_spec,
    BootServerRuntimeSnapshot, FINETUNED_BOOT_MODEL_SUBDIR, FUNCTIONGEMMA_CTX_32K, MODEL_FILE_NAME,
    SHIPPED_BOOT_MODEL_ID,
};
use crate::config::Config;
use crate::engine::kv_cache::KvPrecision;
use crate::engine::native_server::{spawn_native_openai_server_with_config, NativeServerConfig};
use crate::engine::{
    inspect_gguf_file, EngineKind, NativeBonsaiEngine, NativeCausalModel, NativeGemma3Engine,
    NativeInkling2Engine, NativeLfm3Engine, NativeLlamaEngine, NativeServerHandle,
};
use crate::session::device_journal::DevicePreImage;
use crate::token_count::estimate_content_tokens;

/// Honest capability banner displayed whenever offline Reflex fallback is active.
pub const OFFLINE_CAPABILITY_BANNER: &str =
    "OFFLINE FALLBACK: FunctionGemma-270M (Reflex Tier — 0 outbound network bytes; local tools active, deep synthesis queued). Run `selfware guide` or `selfware boot` for guided model setup, or `/restore-primary` once connectivity returns.";

/// Default interval between primary-endpoint recovery checks when not air-gapped.
pub const DEFAULT_RECOVERY_PROBE_INTERVAL: Duration = Duration::from_secs(15);

/// Maximum number of queued deep-synthesis task descriptions retained in memory.
pub const MAX_QUEUED_DEEP_SYNTHESIS: usize = 64;

/// Ordered preference of locally cached FunctionGemma 270M GGUF filenames,
/// preferring the v6.1 RLVR artifacts first, then earlier RLVR/SFT checkpoints,
/// then the pinned base `functiongemma-270m-it-UD-Q6_K_XL.gguf`.
pub const OFFLINE_FUNCTIONGEMMA_GGUF_PREFERENCE: &[&str] = &[
    "functiongemma-270m-boot-rlvr-v6.1-q8_0.gguf",
    "functiongemma-270m-boot-rlvr-v6.1-q6_k.gguf",
    "functiongemma-270m-boot-rlvr-q8_0.gguf",
    "functiongemma-270m-boot-rlvr-q6_k.gguf",
    "functiongemma-270m-boot-sft-q8_0.gguf",
    "functiongemma-270m-boot-sft-q6_k.gguf",
    MODEL_FILE_NAME,
];

/// Lifecycle state of the automatic zero-internet offline fallback controller.
#[derive(Debug, Clone, Copy, PartialEq, Eq, Default, Serialize, Deserialize)]
#[serde(rename_all = "snake_case")]
pub enum OfflineFallbackState {
    /// Operating against the configured primary endpoint.
    #[default]
    OnlinePrimary,
    /// Latched into local loopback neural inference with `0` outbound network bytes.
    ActiveOfflineFallback,
    /// Primary endpoint responded to a recovery probe; `/restore-primary` is ready (`T122`).
    RecoveryCandidateReady,
}

impl OfflineFallbackState {
    pub const fn as_str(self) -> &'static str {
        match self {
            Self::OnlinePrimary => "online_primary",
            Self::ActiveOfflineFallback => "active_offline_fallback",
            Self::RecoveryCandidateReady => "recovery_candidate_ready",
        }
    }
}

/// Resolved, verified local GGUF artifact ready for zero-network loading.
#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
pub struct ResolvedOfflineGguf {
    pub path: PathBuf,
    pub model_id: String,
    pub architecture: String,
    pub sha256: String,
    pub size_bytes: u64,
    pub context_length: usize,
    pub pinned_sha256_verified: bool,
}

/// Snapshot of the primary endpoint saved before failing over so `/restore-primary`
/// and causal `/undo` (`DevicePreImage::ModelSwitch`) can restore cleanly.
#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
pub struct PrimaryEndpointSnapshot {
    pub endpoint: String,
    pub model: String,
    pub context_length: usize,
    pub max_tokens: usize,
    pub native_function_calling: bool,
    pub profile_name: Option<String>,
    /// Preserved in memory only; never serialized into logs or status payloads.
    #[serde(skip)]
    pub api_key: Option<crate::config::RedactedString>,
}

impl PrimaryEndpointSnapshot {
    pub fn from_config(config: &Config) -> Self {
        Self {
            endpoint: config.endpoint.clone(),
            model: config.model.clone(),
            context_length: config.context_length,
            max_tokens: config.max_tokens,
            native_function_calling: config.agent.native_function_calling,
            profile_name: None,
            api_key: config.api_key.clone(),
        }
    }

    pub fn to_device_pre_image(&self) -> DevicePreImage {
        DevicePreImage::ModelSwitch {
            prev_endpoint: self.endpoint.clone(),
            prev_model: self.model.clone(),
            prev_context_length: self.context_length,
            prev_max_tokens: self.max_tokens,
            prev_boot_server: BootServerRuntimeSnapshot::default(),
        }
    }
}

/// Honest runtime telemetry for offline fallback status, tool profile sizing, and recovery.
#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
pub struct OfflineFallbackStatus {
    pub state: OfflineFallbackState,
    pub air_gap: bool,
    pub active_model_id: Option<String>,
    pub active_model_path: Option<PathBuf>,
    pub active_endpoint: Option<String>,
    pub engine_kind: Option<EngineKind>,
    pub model_sha256: Option<String>,
    pub capability_banner: String,
    pub outbound_network_bytes: u64,
    pub primary_endpoint: Option<String>,
    pub primary_recovered: bool,
    pub queued_deep_synthesis_tasks: Vec<String>,
    pub last_probe_unix_ms: Option<u64>,
    pub compact_tool_profile_active: bool,
    pub compact_prompt_tokens: usize,
    pub bloom_verification_claimed: bool,
}

impl Default for OfflineFallbackStatus {
    fn default() -> Self {
        Self {
            state: OfflineFallbackState::OnlinePrimary,
            air_gap: false,
            active_model_id: None,
            active_model_path: None,
            active_endpoint: None,
            engine_kind: None,
            model_sha256: None,
            capability_banner: String::new(),
            outbound_network_bytes: 0,
            primary_endpoint: None,
            primary_recovered: false,
            queued_deep_synthesis_tasks: Vec::new(),
            last_probe_unix_ms: None,
            compact_tool_profile_active: false,
            compact_prompt_tokens: 0,
            bloom_verification_claimed: false,
        }
    }
}

/// Outcome returned when activating offline fallback.
#[derive(Debug, Clone)]
pub struct OfflineActivationOutcome {
    pub endpoint_url: String,
    pub resolved_gguf: ResolvedOfflineGguf,
    pub status: OfflineFallbackStatus,
    pub device_pre_image: DevicePreImage,
    pub previous_endpoint: String,
    pub previous_model: String,
}

/// Outcome returned when restoring the primary endpoint (`T122`).
#[derive(Debug, Clone)]
pub struct RestorePrimaryOutcome {
    pub restored_endpoint: String,
    pub restored_model: String,
    pub scouted: ScoutedEndpoint,
    pub device_pre_image: DevicePreImage,
}

struct ProbeHandle {
    shutdown_tx: watch::Sender<bool>,
    task: tokio::task::JoinHandle<()>,
}

impl ProbeHandle {
    fn stop(&mut self) {
        let _ = self.shutdown_tx.send(true);
        self.task.abort();
    }
}

/// Coordinates zero-internet neural failover, capability badging, deep-synthesis
/// queuing, and optional 15s primary endpoint recovery probing.
pub struct OfflineFallbackController {
    state: OfflineFallbackState,
    air_gap: bool,
    outbound_network_bytes: Arc<AtomicU64>,
    primary_snapshot: Option<PrimaryEndpointSnapshot>,
    active_gguf: Option<ResolvedOfflineGguf>,
    active_endpoint: Option<String>,
    engine_kind: Option<EngineKind>,
    primary_recovered_flag: Arc<AtomicBool>,
    last_probe_unix_ms: Arc<AtomicU64>,
    queued_deep_synthesis: VecDeque<String>,
    compact_tool_profile_active: bool,
    compact_prompt_tokens: usize,
    native_server: Mutex<Option<NativeServerHandle>>,
    probe_handle: Mutex<Option<ProbeHandle>>,
}

impl std::fmt::Debug for OfflineFallbackController {
    fn fmt(&self, f: &mut std::fmt::Formatter<'_>) -> std::fmt::Result {
        f.debug_struct("OfflineFallbackController")
            .field("state", &self.state)
            .field("air_gap", &self.air_gap)
            .field("active_endpoint", &self.active_endpoint)
            .field("engine_kind", &self.engine_kind)
            .field(
                "primary_recovered",
                &self.primary_recovered_flag.load(Ordering::Acquire),
            )
            .finish()
    }
}

impl Default for OfflineFallbackController {
    fn default() -> Self {
        Self::new()
    }
}

impl Drop for OfflineFallbackController {
    fn drop(&mut self) {
        if let Ok(mut guard) = self.probe_handle.lock() {
            if let Some(mut handle) = guard.take() {
                handle.stop();
            }
        }
    }
}

impl OfflineFallbackController {
    pub fn new() -> Self {
        Self {
            state: OfflineFallbackState::OnlinePrimary,
            air_gap: false,
            outbound_network_bytes: Arc::new(AtomicU64::new(0)),
            primary_snapshot: None,
            active_gguf: None,
            active_endpoint: None,
            engine_kind: None,
            primary_recovered_flag: Arc::new(AtomicBool::new(false)),
            last_probe_unix_ms: Arc::new(AtomicU64::new(0)),
            queued_deep_synthesis: VecDeque::new(),
            compact_tool_profile_active: false,
            compact_prompt_tokens: 0,
            native_server: Mutex::new(None),
            probe_handle: Mutex::new(None),
        }
    }

    pub fn is_active(&self) -> bool {
        matches!(
            self.state,
            OfflineFallbackState::ActiveOfflineFallback
                | OfflineFallbackState::RecoveryCandidateReady
        )
    }

    pub fn state(&self) -> OfflineFallbackState {
        if self.state == OfflineFallbackState::ActiveOfflineFallback
            && self.primary_recovered_flag.load(Ordering::Acquire)
        {
            OfflineFallbackState::RecoveryCandidateReady
        } else {
            self.state
        }
    }

    pub fn is_air_gap(&self) -> bool {
        self.air_gap
    }

    pub fn primary_recovered(&self) -> bool {
        self.primary_recovered_flag.load(Ordering::Acquire)
    }

    pub fn outbound_network_bytes(&self) -> u64 {
        self.outbound_network_bytes.load(Ordering::Acquire)
    }

    pub fn set_air_gap(&mut self, air_gap: bool) {
        self.air_gap = air_gap;
        if air_gap {
            self.stop_recovery_probe();
            self.primary_recovered_flag.store(false, Ordering::Release);
        }
    }

    pub fn queue_deep_synthesis_task(&mut self, task_desc: impl Into<String>) {
        let trimmed = task_desc.into().trim().to_string();
        if trimmed.is_empty() {
            return;
        }
        if self.queued_deep_synthesis.len() >= MAX_QUEUED_DEEP_SYNTHESIS {
            self.queued_deep_synthesis.pop_front();
        }
        self.queued_deep_synthesis.push_back(trimmed);
    }

    pub fn queued_deep_synthesis_tasks(&self) -> Vec<String> {
        self.queued_deep_synthesis.iter().cloned().collect()
    }

    pub fn primary_snapshot(&self) -> Option<&PrimaryEndpointSnapshot> {
        self.primary_snapshot.as_ref()
    }

    pub fn status(&self) -> OfflineFallbackStatus {
        let effective_state = self.state();
        let active = effective_state != OfflineFallbackState::OnlinePrimary;
        let last_probe = self.last_probe_unix_ms.load(Ordering::Acquire);
        OfflineFallbackStatus {
            state: effective_state,
            air_gap: self.air_gap,
            active_model_id: self.active_gguf.as_ref().map(|g| g.model_id.clone()),
            active_model_path: self.active_gguf.as_ref().map(|g| g.path.clone()),
            active_endpoint: self.active_endpoint.clone(),
            engine_kind: self.engine_kind,
            model_sha256: self.active_gguf.as_ref().map(|g| g.sha256.clone()),
            capability_banner: if active {
                self.capability_banner()
            } else {
                String::new()
            },
            outbound_network_bytes: self.outbound_network_bytes(),
            primary_endpoint: self
                .primary_snapshot
                .as_ref()
                .map(|s| crate::config::redact_endpoint(&s.endpoint)),
            primary_recovered: self.primary_recovered(),
            queued_deep_synthesis_tasks: self.queued_deep_synthesis_tasks(),
            last_probe_unix_ms: (last_probe > 0).then_some(last_probe),
            compact_tool_profile_active: self.compact_tool_profile_active,
            compact_prompt_tokens: self.compact_prompt_tokens,
            // Honest capability rule (`AGENTS.md` Rule 3): Reflex fallback never claims BLOOM.
            bloom_verification_claimed: false,
        }
    }

    /// Honest capability banner emitted while offline fallback is active.
    pub fn capability_banner(&self) -> String {
        let model_label = self
            .active_gguf
            .as_ref()
            .map(|g| g.model_id.as_str())
            .unwrap_or("FunctionGemma-270M");
        if self.primary_recovered() && !self.air_gap {
            format!(
                "{OFFLINE_CAPABILITY_BANNER} [model={model_label}; primary recovered — run `/restore-primary` to re-verify]"
            )
        } else if model_label.eq_ignore_ascii_case("functiongemma-270m-it")
            || model_label.to_ascii_lowercase().contains("functiongemma")
            || model_label == SHIPPED_BOOT_MODEL_ID
        {
            OFFLINE_CAPABILITY_BANNER.to_string()
        } else {
            format!(
                "OFFLINE FALLBACK: {model_label} (Local Neural Tier — 0 outbound network bytes; local tools active, deep synthesis queued). Run `selfware guide` or `selfware boot` for guided model setup, or `/restore-primary` once connectivity returns."
            )
        }
    }

    /// Honest completion caveat note for runs executed while in Reflex offline fallback.
    pub fn honest_completion_tier_note(&self) -> Option<String> {
        if !self.is_active() {
            return None;
        }
        Some(
            "CompletedWithCaveat (Reflex Tier offline fallback; zero outbound bytes — not BLOOM cloud/deep verified; run `/restore-primary` when online)"
                .to_string(),
        )
    }

    pub fn stop_recovery_probe(&mut self) {
        if let Ok(mut guard) = self.probe_handle.lock() {
            if let Some(mut handle) = guard.take() {
                handle.stop();
            }
        }
    }

    pub async fn shutdown(&mut self) {
        self.stop_recovery_probe();
        let handle = self
            .native_server
            .lock()
            .ok()
            .and_then(|mut guard| guard.take());
        if let Some(h) = handle {
            h.shutdown().await;
        }
    }

    /// Activate genuine in-process neural fallback (`NativeGemma3Engine` / local
    /// pure-Rust GGUF server) on `127.0.0.1` loopback.
    ///
    /// Never invokes `ensure_embedded_functiongemma_server()` (`StubHarness`).
    pub async fn activate(
        &mut self,
        config: &mut Config,
        preferred_model_or_path: Option<&str>,
        air_gap: bool,
    ) -> Result<OfflineActivationOutcome> {
        let prev_snapshot = PrimaryEndpointSnapshot::from_config(config);
        let device_pre_image = prev_snapshot.to_device_pre_image();
        let prev_endpoint = config.endpoint.clone();
        let prev_model = config.model.clone();

        let cwd = std::env::current_dir().ok();
        let exe_dir = std::env::current_exe()
            .ok()
            .and_then(|p| p.parent().map(Path::to_path_buf));
        let resolved = resolve_cached_offline_gguf(
            &boot_dir(),
            exe_dir.as_deref(),
            cwd.as_deref(),
            preferred_model_or_path,
        )?;

        let handle = spawn_inprocess_offline_server(&resolved).await?;
        let base_url = handle.base_url();
        let actual_ctx = resolved.context_length;

        if let Ok(mut guard) = self.native_server.lock() {
            *guard = Some(handle);
        }

        // Preserve original primary snapshot across repeated activations while offline.
        if self.primary_snapshot.is_none() {
            self.primary_snapshot = Some(prev_snapshot);
        }

        self.air_gap = air_gap;
        self.outbound_network_bytes.store(0, Ordering::Release);
        self.primary_recovered_flag.store(false, Ordering::Release);
        self.state = OfflineFallbackState::ActiveOfflineFallback;
        self.active_endpoint = Some(base_url.clone());
        self.engine_kind = Some(EngineKind::InProcessRust);

        // Apply loopback neural endpoint & compact tool profile to `config`.
        config.endpoint = base_url.clone();
        config.model = resolved.model_id.clone();
        config.context_length = actual_ctx;
        if config.max_tokens >= actual_ctx {
            config.max_tokens = (actual_ctx / 4).max(1024);
        }
        config.agent.offline_mode = air_gap;
        config.sync_default_model_profile();

        let compact_tokens = estimate_compact_profile_tokens();
        self.compact_tool_profile_active = true;
        self.compact_prompt_tokens = compact_tokens;
        self.active_gguf = Some(resolved.clone());

        if self.air_gap {
            self.stop_recovery_probe();
        } else {
            self.start_recovery_probe_if_eligible(DEFAULT_RECOVERY_PROBE_INTERVAL);
        }

        Ok(OfflineActivationOutcome {
            endpoint_url: base_url,
            resolved_gguf: resolved,
            status: self.status(),
            device_pre_image,
            previous_endpoint: prev_endpoint,
            previous_model: prev_model,
        })
    }

    /// Attach an already-running local loopback neural server (used by tests or
    /// callers that constructed the `NativeServerHandle` externally) without
    /// touching `StubHarness`.
    pub fn latch_with_running_loopback_server(
        &mut self,
        config: &mut Config,
        resolved: ResolvedOfflineGguf,
        endpoint_url: String,
        air_gap: bool,
    ) -> OfflineActivationOutcome {
        let prev_snapshot = PrimaryEndpointSnapshot::from_config(config);
        let device_pre_image = prev_snapshot.to_device_pre_image();
        let prev_endpoint = config.endpoint.clone();
        let prev_model = config.model.clone();

        if self.primary_snapshot.is_none() {
            self.primary_snapshot = Some(prev_snapshot);
        }
        self.air_gap = air_gap;
        self.outbound_network_bytes.store(0, Ordering::Release);
        self.primary_recovered_flag.store(false, Ordering::Release);
        self.state = OfflineFallbackState::ActiveOfflineFallback;
        self.active_endpoint = Some(endpoint_url.clone());
        self.engine_kind = Some(EngineKind::InProcessRust);

        config.endpoint = endpoint_url.clone();
        config.model = resolved.model_id.clone();
        config.context_length = resolved.context_length;
        if config.max_tokens >= resolved.context_length {
            config.max_tokens = (resolved.context_length / 4).max(1024);
        }
        config.agent.offline_mode = air_gap;
        config.sync_default_model_profile();

        self.compact_tool_profile_active = true;
        self.compact_prompt_tokens = estimate_compact_profile_tokens();
        self.active_gguf = Some(resolved.clone());

        if self.air_gap {
            self.stop_recovery_probe();
        }

        OfflineActivationOutcome {
            endpoint_url,
            resolved_gguf: resolved,
            status: self.status(),
            device_pre_image,
            previous_endpoint: prev_endpoint,
            previous_model: prev_model,
        }
    }

    /// Spawn the bounded `15s` background recovery probe (strictly skipped when
    /// `air_gap == true`, process offline mode is active, or the primary endpoint is unset).
    pub fn start_recovery_probe_if_eligible(&mut self, interval: Duration) {
        if self.air_gap || is_process_offline_mode() {
            return;
        }
        let Some(ref primary) = self.primary_snapshot else {
            return;
        };
        let target_endpoint = primary.endpoint.clone();
        let target_model = primary.model.clone();
        let target_key = primary
            .api_key
            .as_ref()
            .map(|k| k.expose().to_string())
            .filter(|k| !k.trim().is_empty());

        self.stop_recovery_probe();
        let (shutdown_tx, mut shutdown_rx) = watch::channel(false);
        let recovered_flag = Arc::clone(&self.primary_recovered_flag);
        let last_probe = Arc::clone(&self.last_probe_unix_ms);
        let cadence = interval.max(Duration::from_millis(50));

        let Ok(runtime_handle) = tokio::runtime::Handle::try_current() else {
            return;
        };
        let task = runtime_handle.spawn(async move {
            let mut ticker = tokio::time::interval(cadence);
            ticker.set_missed_tick_behavior(tokio::time::MissedTickBehavior::Skip);
            // Consume initial immediate tick so the probe waits one interval first.
            ticker.tick().await;
            loop {
                tokio::select! {
                    _ = shutdown_rx.changed() => {
                        if *shutdown_rx.borrow() {
                            break;
                        }
                    }
                    _ = ticker.tick() => {
                        let now_ms = Utc::now().timestamp_millis().max(0) as u64;
                        last_probe.store(now_ms, Ordering::Release);
                        let found = probe_openai_endpoint(
                            &target_endpoint,
                            "Primary Endpoint Recovery Probe",
                            target_key.as_deref(),
                            Some(&target_model),
                            None,
                            None,
                            Duration::from_secs(2),
                        )
                        .await;
                        if found.is_some() {
                            recovered_flag.store(true, Ordering::Release);
                        }
                    }
                }
            }
        });

        if let Ok(mut guard) = self.probe_handle.lock() {
            *guard = Some(ProbeHandle { shutdown_tx, task });
        }
    }

    /// Re-verify and restore the saved primary endpoint (`/restore-primary`, `T122`).
    pub async fn restore_primary(&mut self, config: &mut Config) -> Result<RestorePrimaryOutcome> {
        if self.air_gap || is_process_offline_mode() {
            return Err(offline_egress_blocked_error(
                "restore_primary",
                self.primary_snapshot
                    .as_ref()
                    .map(|s| crate::config::redact_endpoint(&s.endpoint))
                    .unwrap_or_else(|| "<primary>".to_string()),
                "Cannot `/restore-primary` while air-gap / `--offline` mode is active (0 outbound packets enforced)",
            ));
        }
        let snapshot = self.primary_snapshot.clone().ok_or_else(|| {
            anyhow::anyhow!("No saved primary endpoint snapshot is available to restore.")
        })?;
        let key_opt = snapshot
            .api_key
            .as_ref()
            .map(|k| k.expose().to_string())
            .filter(|k| !k.trim().is_empty());

        let first_probe = probe_openai_endpoint(
            &snapshot.endpoint,
            "Restored Primary Endpoint",
            key_opt.as_deref(),
            Some(&snapshot.model),
            Some(snapshot.context_length),
            snapshot.profile_name.clone(),
            Duration::from_secs(3),
        )
        .await;
        let scouted = match first_probe {
            Some(s) => Some(s),
            None => {
                probe_openai_endpoint(
                    &snapshot.endpoint,
                    "Restored Primary Endpoint",
                    key_opt.as_deref(),
                    None,
                    Some(snapshot.context_length),
                    snapshot.profile_name.clone(),
                    Duration::from_secs(2),
                )
                .await
            }
        }
        .ok_or_else(|| {
            anyhow::anyhow!(
                "Primary endpoint `{}` is still unreachable (kept Reflex offline fallback active).",
                crate::config::redact_endpoint(&snapshot.endpoint)
            )
        })?;

        // Run `llm-doctor` endpoint preflight verification before restoring (`T122`).
        let mut candidate_cfg = config.clone();
        candidate_cfg.endpoint = snapshot.endpoint.clone();
        candidate_cfg.model = scouted.model.clone();
        candidate_cfg.api_key = snapshot.api_key.clone();
        candidate_cfg.context_length = scouted
            .context_length
            .filter(|&c| c > 0)
            .unwrap_or(snapshot.context_length);
        candidate_cfg.max_tokens = snapshot.max_tokens;
        candidate_cfg.agent.native_function_calling = snapshot.native_function_calling;
        candidate_cfg.agent.offline_mode = false;
        candidate_cfg.sync_default_model_profile();

        crate::llm_doctor::preflight_endpoint(&candidate_cfg)
            .await
            .with_context(|| {
                format!(
                    "Primary endpoint `{}` failed llm-doctor preflight verification",
                    crate::config::redact_endpoint(&snapshot.endpoint)
                )
            })?;

        let pre_image = DevicePreImage::ModelSwitch {
            prev_endpoint: config.endpoint.clone(),
            prev_model: config.model.clone(),
            prev_context_length: config.context_length,
            prev_max_tokens: config.max_tokens,
            prev_boot_server: BootServerRuntimeSnapshot::default(),
        };

        self.shutdown().await;
        self.state = OfflineFallbackState::OnlinePrimary;
        self.active_gguf = None;
        self.active_endpoint = None;
        self.engine_kind = None;
        self.primary_recovered_flag.store(false, Ordering::Release);
        self.compact_tool_profile_active = false;
        self.compact_prompt_tokens = 0;

        *config = candidate_cfg;

        Ok(RestorePrimaryOutcome {
            restored_endpoint: config.endpoint.clone(),
            restored_model: config.model.clone(),
            scouted,
            device_pre_image: pre_image,
        })
    }
}

/// Canonical structured error code for outbound egress blocked in offline mode.
pub const OFFLINE_EGRESS_BLOCKED_CODE: &str = "offline_egress_blocked";

/// Process-wide atomic `--offline` latch activated immediately after CLI parsing
/// (and before telemetry/OTLP or early-dispatch subcommands run).
static PROCESS_OFFLINE_MODE: AtomicBool = AtomicBool::new(false);

#[cfg(test)]
std::thread_local! {
    static TEST_THREAD_OFFLINE_MODE: std::cell::Cell<Option<bool>> = const { std::cell::Cell::new(None) };
}

/// Set or clear the process-wide atomic offline mode latch.
pub fn set_process_offline_mode(enabled: bool) {
    PROCESS_OFFLINE_MODE.store(enabled, Ordering::SeqCst);
}

/// Returns `true` when process-wide offline mode is latched via `--offline`
/// (`set_process_offline_mode(true)`) or `SELFWARE_OFFLINE=1` / `true`.
pub fn is_process_offline_mode() -> bool {
    #[cfg(test)]
    if let Some(thread_override) = TEST_THREAD_OFFLINE_MODE.with(|c| c.get()) {
        return thread_override || env_flag_truthy("SELFWARE_OFFLINE");
    }
    PROCESS_OFFLINE_MODE.load(Ordering::Acquire) || env_flag_truthy("SELFWARE_OFFLINE")
}

/// Typed error returned whenever an outbound non-loopback HTTP/HTTPS/OTLP/HF
/// operation is attempted while `--offline` / `SELFWARE_OFFLINE` is active.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct OfflineEgressBlockedError {
    pub operation: String,
    pub target: String,
    pub reason: String,
}

impl OfflineEgressBlockedError {
    pub fn new(
        operation: impl Into<String>,
        target: impl Into<String>,
        reason: impl Into<String>,
    ) -> Self {
        Self {
            operation: operation.into(),
            target: target.into(),
            reason: reason.into(),
        }
    }

    pub fn for_endpoint(operation: impl Into<String>, raw_url: &str) -> Self {
        let redacted = crate::config::redact_endpoint(raw_url.trim());
        Self::new(
            operation,
            redacted,
            "only loopback hosts (`127.0.0.1`, `::1`, `[::1]`, `localhost`) are permitted in `--offline` mode",
        )
    }

    pub const fn code(&self) -> &'static str {
        OFFLINE_EGRESS_BLOCKED_CODE
    }
}

impl std::fmt::Display for OfflineEgressBlockedError {
    fn fmt(&self, f: &mut std::fmt::Formatter<'_>) -> std::fmt::Result {
        write!(
            f,
            "{}: {} refused outbound egress to `{}` while offline mode is active ({})",
            OFFLINE_EGRESS_BLOCKED_CODE, self.operation, self.target, self.reason
        )
    }
}

impl std::error::Error for OfflineEgressBlockedError {}

/// Build an `anyhow::Error` wrapping [`OfflineEgressBlockedError`].
pub fn offline_egress_blocked_error(
    operation: impl Into<String>,
    target: impl Into<String>,
    reason: impl Into<String>,
) -> anyhow::Error {
    anyhow::Error::new(OfflineEgressBlockedError::new(operation, target, reason))
}

/// Strictly classifies whether `raw_url` targets an explicit loopback host
/// (`127.0.0.1`, `::1`, `[::1]`, or `localhost`) over `http`/`https` without
/// embedded userinfo credentials and without performing any DNS resolution.
pub fn is_offline_loopback_url(raw_url: &str) -> bool {
    let trimmed = raw_url.trim();
    if trimmed.is_empty() {
        return false;
    }
    let normalized = if let Some(rest) = trimmed.strip_prefix("http://::1") {
        if rest.is_empty() || rest.starts_with('/') || rest.starts_with('?') {
            Some(format!("http://[::1]{rest}"))
        } else {
            None
        }
    } else if let Some(rest) = trimmed.strip_prefix("https://::1") {
        if rest.is_empty() || rest.starts_with('/') || rest.starts_with('?') {
            Some(format!("https://[::1]{rest}"))
        } else {
            None
        }
    } else {
        None
    };
    let candidate = normalized.as_deref().unwrap_or(trimmed);
    let Ok(parsed) = url::Url::parse(candidate) else {
        return false;
    };
    if !matches!(parsed.scheme(), "http" | "https") {
        return false;
    }
    if !parsed.username().is_empty() || parsed.password().is_some() {
        return false;
    }
    match parsed.host() {
        Some(url::Host::Ipv4(ip)) => ip == std::net::Ipv4Addr::LOCALHOST,
        Some(url::Host::Ipv6(ip)) => ip == std::net::Ipv6Addr::LOCALHOST,
        Some(url::Host::Domain(domain)) => domain.eq_ignore_ascii_case("localhost"),
        None => false,
    }
}

/// Ensures `url` is permitted under the active process offline latch
/// (`set_process_offline_mode(true)` or `SELFWARE_OFFLINE=1`/`true`).
///
/// Rejects all non-loopback URLs with a typed [`OfflineEgressBlockedError`]
/// (`offline_egress_blocked`) before any DNS lookup or socket connection occurs.
pub fn ensure_endpoint_allowed_in_offline_mode(url: &str) -> Result<()> {
    ensure_endpoint_allowed_for_offline_state(url, false)
}

/// Ensures `url` is permitted when either `config_offline` or
/// [`is_process_offline_mode`] is active.
pub fn ensure_endpoint_allowed_for_offline_state(url: &str, config_offline: bool) -> Result<()> {
    if !config_offline && !is_process_offline_mode() {
        return Ok(());
    }
    if is_offline_loopback_url(url) {
        return Ok(());
    }
    Err(anyhow::Error::new(OfflineEgressBlockedError::for_endpoint(
        "outbound_endpoint",
        url,
    )))
}

#[cfg(test)]
pub(crate) struct ScopedProcessOfflineMode {
    _lock: crate::test_support::StateLockGuard,
    prev: Option<bool>,
}

#[cfg(test)]
impl ScopedProcessOfflineMode {
    pub(crate) fn enter(enabled: bool) -> Self {
        let lock = crate::test_support::state_lock();
        let prev = TEST_THREAD_OFFLINE_MODE.with(|c| c.replace(Some(enabled)));
        Self { _lock: lock, prev }
    }
}

#[cfg(test)]
impl Drop for ScopedProcessOfflineMode {
    fn drop(&mut self) {
        let prev = self.prev;
        TEST_THREAD_OFFLINE_MODE.with(|c| c.set(prev));
    }
}

/// Returns `true` when explicit offline / air-gap mode is requested via CLI/config/env
/// (`--offline`, `SELFWARE_OFFLINE=1`, or `agent.offline_mode = true`).
pub fn is_offline_forced(config: &Config) -> bool {
    is_process_offline_mode() || config.agent.offline_mode
}

/// Returns `true` when a verified local offline GGUF exists in the host cache,
/// executable directory, or current working directory (zero network I/O).
pub fn has_cached_offline_gguf_for_host() -> bool {
    let cwd = std::env::current_dir().ok();
    let exe_dir = std::env::current_exe()
        .ok()
        .and_then(|p| p.parent().map(Path::to_path_buf));
    resolve_cached_offline_gguf(&boot_dir(), exe_dir.as_deref(), cwd.as_deref(), None).is_ok()
}

/// Returns `true` when connectivity errors should trigger automatic neural fallback.
pub fn should_auto_offline_fallback(config: &Config) -> bool {
    config.agent.auto_offline_fallback || is_offline_forced(config)
}

/// Returns `true` when `error` matches a connectivity / mid-task engine failure
/// warranting automatic offline failover (`is_endpoint_down_error` + TLS/timeout/FROST).
pub fn is_offline_connectivity_error(error: &str) -> bool {
    if is_endpoint_down_error(error) {
        return true;
    }
    let lower = error.to_ascii_lowercase();
    lower.contains("f_stream_timeout_or_proxy_drop")
        || lower.contains("f_engine_midtask_crash_frost")
        || lower.contains("connection reset")
        || lower.contains("broken pipe")
        || lower.contains("unexpected eof")
        || lower.contains("timed out")
        || lower.contains("tls handshake")
}

pub(crate) fn env_flag_truthy(name: &str) -> bool {
    std::env::var(name).ok().is_some_and(|v| {
        matches!(
            v.trim().to_ascii_lowercase().as_str(),
            "1" | "true" | "yes" | "on"
        )
    })
}

/// Estimate compact core tool prompt tokens using `crate::token_count::estimate_content_tokens`
/// (`AGENTS.md` Rule 4).
pub fn estimate_compact_profile_tokens() -> usize {
    let tools_list = crate::agent::COMPACT_LOCAL_CORE_TOOLS.join(", ");
    let compact_desc = format!(
        "Compact local Reflex profile active: core tools [{tools_list}], tool_search, boot diagnostics. Keep edits surgical and verify locally."
    );
    estimate_content_tokens(&compact_desc)
}

fn reject_if_symlink_or_non_regular(path: &Path) -> Result<()> {
    let meta = std::fs::symlink_metadata(path)
        .with_context(|| format!("stat cached GGUF `{}`", path.display()))?;
    if meta.file_type().is_symlink() || !meta.file_type().is_file() {
        bail!(
            "Refusing symlinked or non-regular GGUF file at `{}`",
            path.display()
        );
    }
    Ok(())
}

/// Resolve a cached, verified local GGUF purely from disk (zero network I/O).
///
/// Preference order when `preferred_model_or_path` is `None`:
/// 1. `functiongemma-270m-boot-rlvr-v6.1-q8_0.gguf`
/// 2. `functiongemma-270m-boot-rlvr-v6.1-q6_k.gguf`
/// 3. `functiongemma-270m-boot-rlvr-q8_0.gguf`
/// 4. `functiongemma-270m-boot-rlvr-q6_k.gguf`
/// 5. `functiongemma-270m-boot-sft-q8_0.gguf`
/// 6. `functiongemma-270m-boot-sft-q6_k.gguf`
/// 7. `functiongemma-270m-it-UD-Q6_K_XL.gguf` (SHA-256 verified against `MODEL_SHA256`)
pub fn resolve_cached_offline_gguf(
    boot_cache_dir: &Path,
    exe_dir: Option<&Path>,
    cwd: Option<&Path>,
    preferred_model_or_path: Option<&str>,
) -> Result<ResolvedOfflineGguf> {
    // 1. Explicit user-selected path or cohort model ID (e.g. LFM3-1.7B / Bonsai-27B).
    if let Some(raw_pref) = preferred_model_or_path
        .map(str::trim)
        .filter(|s| !s.is_empty())
    {
        if let Some(spec) = find_boot_model_spec(raw_pref) {
            let candidate = boot_cache_dir.join(spec.file_name);
            if candidate.exists() {
                reject_if_symlink_or_non_regular(&candidate)?;
                if !verify_model_file_spec(&candidate, spec)? {
                    bail!(
                        "Cached GGUF `{}` failed SHA-256 verification (expected {})",
                        candidate.display(),
                        spec.sha256
                    );
                }
                let pf = inspect_gguf_file(&candidate)?;
                let size_bytes = std::fs::metadata(&candidate)?.len();
                return Ok(ResolvedOfflineGguf {
                    path: candidate,
                    model_id: spec.id.to_string(),
                    architecture: pf.architecture,
                    sha256: spec.sha256.to_string(),
                    size_bytes,
                    context_length: resolve_boot_model_context(Some(spec.id), None),
                    pinned_sha256_verified: true,
                });
            }
        } else if raw_pref.ends_with(".gguf") || raw_pref.contains('/') || raw_pref.contains('\\') {
            let p = PathBuf::from(raw_pref);
            reject_if_symlink_or_non_regular(&p)?;
            if let Some(spec) = verify_any_boot_model_file(&p)? {
                let pf = inspect_gguf_file(&p)?;
                let size_bytes = std::fs::metadata(&p)?.len();
                return Ok(ResolvedOfflineGguf {
                    path: p,
                    model_id: spec.id.to_string(),
                    architecture: pf.architecture,
                    sha256: spec.sha256.to_string(),
                    size_bytes,
                    context_length: resolve_boot_model_context(Some(spec.id), None),
                    pinned_sha256_verified: true,
                });
            }
            let pf = inspect_gguf_file(&p)?;
            if pf.tensor_count == 0 {
                bail!("GGUF `{}` contains zero tensors", p.display());
            }
            let digest = sha256_file(&p)?;
            let size_bytes = std::fs::metadata(&p)?.len();
            let model_id = p
                .file_stem()
                .and_then(|s| s.to_str())
                .unwrap_or("local-gguf")
                .to_string();
            let ctx = (pf.context_length as usize).clamp(4096, 65536);
            return Ok(ResolvedOfflineGguf {
                path: p,
                model_id,
                architecture: pf.architecture,
                sha256: digest,
                size_bytes,
                context_length: ctx,
                pinned_sha256_verified: false,
            });
        }
    }

    // 2. Explicit SELFWARE_BOOT_MODEL custom GGUF path override.
    if let Ok(env_override) = std::env::var("SELFWARE_BOOT_MODEL") {
        let trimmed = env_override.trim();
        if !trimmed.is_empty() && find_boot_model_spec(trimmed).is_none() {
            let validated = validate_custom_boot_gemma3_gguf(Path::new(trimmed))?;
            let pf = inspect_gguf_file(&validated)?;
            let digest = sha256_file(&validated)?;
            let size_bytes = std::fs::metadata(&validated)?.len();
            return Ok(ResolvedOfflineGguf {
                path: validated,
                model_id: "functiongemma-270m-custom".to_string(),
                architecture: pf.architecture,
                sha256: digest,
                size_bytes,
                context_length: FUNCTIONGEMMA_CTX_32K,
                pinned_sha256_verified: false,
            });
        }
    }

    // 3. Search ordered FunctionGemma 270M GGUF candidates across local directories.
    let mut candidate_dirs: Vec<PathBuf> = vec![boot_cache_dir.to_path_buf()];
    let mut push_unique = |dir: PathBuf| {
        if !candidate_dirs.contains(&dir) {
            candidate_dirs.push(dir);
        }
    };
    if let Some(dir) = exe_dir {
        push_unique(dir.join(FINETUNED_BOOT_MODEL_SUBDIR));
        push_unique(dir.join("models"));
        for ancestor in dir.ancestors().skip(1).take(4) {
            push_unique(ancestor.join(FINETUNED_BOOT_MODEL_SUBDIR));
        }
        if let Some(manifest_dir) = option_env!("CARGO_MANIFEST_DIR") {
            push_unique(Path::new(manifest_dir).join(FINETUNED_BOOT_MODEL_SUBDIR));
        }
    }
    if let Some(dir) = cwd {
        push_unique(dir.join(FINETUNED_BOOT_MODEL_SUBDIR));
        push_unique(dir.join("models"));
    }

    let base_spec = find_boot_model_spec(SHIPPED_BOOT_MODEL_ID);
    for fname in OFFLINE_FUNCTIONGEMMA_GGUF_PREFERENCE {
        for dir in &candidate_dirs {
            let cand = dir.join(fname);
            match std::fs::symlink_metadata(&cand) {
                Ok(_) => {}
                Err(e) if e.kind() == std::io::ErrorKind::NotFound => continue,
                Err(e) => return Err(e).with_context(|| format!("stat {}", cand.display())),
            }
            reject_if_symlink_or_non_regular(&cand)?;
            if *fname == MODEL_FILE_NAME {
                let Some(spec) = base_spec else {
                    continue;
                };
                if !verify_model_file_spec(&cand, spec)? {
                    bail!(
                        "Cached base FunctionGemma GGUF `{}` failed SHA-256 verification (expected {}); refusing corrupted weights offline.",
                        cand.display(),
                        spec.sha256
                    );
                }
                let pf = inspect_gguf_file(&cand)?;
                let size_bytes = std::fs::metadata(&cand)?.len();
                return Ok(ResolvedOfflineGguf {
                    path: cand,
                    model_id: "functiongemma-270m-it".to_string(),
                    architecture: pf.architecture,
                    sha256: spec.sha256.to_string(),
                    size_bytes,
                    context_length: FUNCTIONGEMMA_CTX_32K,
                    pinned_sha256_verified: true,
                });
            }

            let validated = validate_custom_boot_gemma3_gguf(&cand)?;
            let pf = inspect_gguf_file(&validated)?;
            let digest = sha256_file(&validated)?;
            let size_bytes = std::fs::metadata(&validated)?.len();
            let model_id = cand
                .file_stem()
                .and_then(|s| s.to_str())
                .unwrap_or("functiongemma-270m-boot")
                .to_string();
            return Ok(ResolvedOfflineGguf {
                path: validated,
                model_id,
                architecture: pf.architecture,
                sha256: digest,
                size_bytes,
                context_length: FUNCTIONGEMMA_CTX_32K,
                pinned_sha256_verified: false,
            });
        }
    }

    bail!(
        "No verified local FunctionGemma 270M GGUF found in `{}` or `models/boot-assistant-ft/` for zero-internet offline fallback. Place `functiongemma-270m-it-UD-Q6_K_XL.gguf` (or run `selfware guide --use gemma` once online) before using `--offline`.",
        boot_cache_dir.display()
    );
}

/// Spawn an in-process pure-Rust neural OpenAI-compatible server on `127.0.0.1:0`
/// for the verified GGUF (`EngineKind::InProcessRust`, never `StubHarness`).
pub async fn spawn_inprocess_offline_server(
    resolved: &ResolvedOfflineGguf,
) -> Result<NativeServerHandle> {
    let path_owned = resolved.path.clone();
    let arch = resolved.architecture.trim().to_ascii_lowercase();
    let ctx = resolved.context_length.max(2048);

    let engine: Box<dyn NativeCausalModel> =
        tokio::task::spawn_blocking(move || -> Result<Box<dyn NativeCausalModel>> {
            match arch.as_str() {
                "gemma3" | "gemma" | "functiongemma" => {
                    // Q8_0 KV avoids single-head MQA logit drift on FunctionGemma 270M (~11 MiB @ 4k, ~85 MiB @ 32k).
                    Ok(Box::new(NativeGemma3Engine::load_with_kv_opts(
                        &path_owned,
                        ctx,
                        Some(KvPrecision::Q8_0),
                        false,
                    )?))
                }
                "lfm3" => Ok(Box::new(NativeLfm3Engine::load_with_kv_opts(
                    &path_owned,
                    ctx,
                    None,
                    false,
                )?)),
                "qwen35" => Ok(Box::new(NativeBonsaiEngine::load_with_kv_opts(
                    &path_owned,
                    ctx,
                    None,
                    false,
                )?)),
                "inkling2_loop" | "inkling2" => Ok(Box::new(
                    NativeInkling2Engine::load_with_kv_opts(&path_owned, ctx, None, false)?,
                )),
                "llama" | "qwen2" | "qwen3" | "mistral" => Ok(Box::new(
                    NativeLlamaEngine::load_with_kv_opts(&path_owned, ctx, None, false)?,
                )),
                other => bail!(
                    "Offline GGUF `{}` has unsupported in-process architecture `{other}`",
                    path_owned.display()
                ),
            }
        })
        .await
        .context("offline neural loader panicked")??;

    spawn_native_openai_server_with_config(engine, "127.0.0.1", 0, NativeServerConfig::default())
        .await
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::boot::model::{MODEL_SHA256, MODEL_SIZE_BYTES};
    use crate::config::AgentConfig;
    use crate::engine::{encode_synthetic_gguf_v3, GgmlType, SyntheticGgufSpec};
    use tokio::io::{AsyncReadExt, AsyncWriteExt};
    use tokio::net::TcpListener;

    fn write_synthetic_gemma3_gguf(path: &Path) {
        let spec = SyntheticGgufSpec {
            architecture: "gemma3".into(),
            name: "functiongemma-270m-test".into(),
            u32_kvs: vec![
                ("gemma3.block_count".into(), 1),
                ("gemma3.context_length".into(), 32768),
            ],
            bool_kvs: vec![],
            u32_array_kvs: vec![],
            string_array_kvs: vec![],
            tensors: vec![("output_norm.weight".into(), vec![32], GgmlType::F32)],
        };
        if let Some(parent) = path.parent() {
            std::fs::create_dir_all(parent).unwrap();
        }
        std::fs::write(path, encode_synthetic_gguf_v3(&spec)).unwrap();
    }

    #[test]
    fn agent_config_defaults_vs_mock_agent_config_preserve_network_tests() {
        let prod = AgentConfig::default();
        assert!(!prod.offline_mode);
        assert!(prod.auto_offline_fallback);

        let mock = crate::test_support::mock_agent_config("http://127.0.0.1:9/v1");
        assert!(!mock.agent.offline_mode);
        assert!(
            !mock.agent.auto_offline_fallback,
            "test_support::mock_agent_config MUST keep auto_offline_fallback = false so port-9 network error tests stay intact"
        );
    }

    #[test]
    fn resolve_cached_offline_gguf_prefers_v6_1_q8_rejects_symlinks_and_corrupt_base() {
        let tmp = tempfile::tempdir().unwrap();
        let boot = tmp.path().join("boot");
        let repo = tmp.path().join("repo");
        let ft_dir = repo.join(FINETUNED_BOOT_MODEL_SUBDIR);
        std::fs::create_dir_all(&boot).unwrap();
        std::fs::create_dir_all(&ft_dir).unwrap();

        // 1. Missing all GGUFs -> honest error (never StubHarness).
        let err = resolve_cached_offline_gguf(&boot, None, Some(&repo), None).unwrap_err();
        assert!(err.to_string().contains("No verified local FunctionGemma"));

        // 2. Corrupt base GGUF -> fails closed with SHA-256/size verification error.
        let base_path = boot.join(MODEL_FILE_NAME);
        write_synthetic_gemma3_gguf(&base_path);
        let corrupt_err = resolve_cached_offline_gguf(&boot, None, Some(&repo), None).unwrap_err();
        assert!(
            corrupt_err.to_string().contains("SHA-256 verification")
                || corrupt_err
                    .to_string()
                    .contains(&format!("{MODEL_SIZE_BYTES}"))
        );
        std::fs::remove_file(&base_path).unwrap();

        // 3. Symlinked v6.1 GGUF -> rejected fail-closed.
        let real_outside = tmp.path().join("outside.gguf");
        write_synthetic_gemma3_gguf(&real_outside);
        #[cfg(unix)]
        {
            let sym_v6 = ft_dir.join("functiongemma-270m-boot-rlvr-v6.1-q8_0.gguf");
            std::os::unix::fs::symlink(&real_outside, &sym_v6).unwrap();
            assert!(resolve_cached_offline_gguf(&boot, None, Some(&repo), None).is_err());
            std::fs::remove_file(&sym_v6).unwrap();
        }

        // 4. Valid regular v6.1 q6_k and q8_0 -> prefers q8_0.
        let q6 = ft_dir.join("functiongemma-270m-boot-rlvr-v6.1-q6_k.gguf");
        let q8 = ft_dir.join("functiongemma-270m-boot-rlvr-v6.1-q8_0.gguf");
        write_synthetic_gemma3_gguf(&q6);
        write_synthetic_gemma3_gguf(&q8);
        let resolved = resolve_cached_offline_gguf(&boot, None, Some(&repo), None).unwrap();
        assert_eq!(resolved.path, q8);
        assert_eq!(resolved.architecture, "gemma3");
        assert_eq!(resolved.context_length, FUNCTIONGEMMA_CTX_32K);
        assert!(!resolved.sha256.is_empty());
        assert_ne!(MODEL_SHA256, "");
    }

    #[tokio::test]
    async fn offline_controller_latches_zero_egress_honest_banner_and_restores_primary() {
        let tmp = tempfile::tempdir().unwrap();
        let gguf = tmp
            .path()
            .join("functiongemma-270m-boot-rlvr-v6.1-q8_0.gguf");
        write_synthetic_gemma3_gguf(&gguf);

        // Start a tiny mock primary OpenAI server to test `/restore-primary` (`T122`).
        let listener = TcpListener::bind("127.0.0.1:0").await.unwrap();
        let primary_port = listener.local_addr().unwrap().port();
        let primary_url = format!("http://127.0.0.1:{primary_port}/v1");
        let srv = tokio::spawn(async move {
            loop {
                let Ok((mut stream, _)) = listener.accept().await else {
                    break;
                };
                tokio::spawn(async move {
                    let mut buf = [0u8; 2048];
                    let _ = stream.read(&mut buf).await;
                    let req = String::from_utf8_lossy(&buf);
                    let body = if req.contains("POST") && req.contains("/chat/completions") {
                        r#"{"id":"c1","object":"chat.completion","choices":[{"index":0,"message":{"role":"assistant","content":"OK"},"finish_reason":"stop"}]}"#
                    } else if req.contains("GET /health") {
                        r#"{"status":"ok","slots_idle":1,"slots_processing":0,"model":"mock-primary"}"#
                    } else {
                        r#"{"object":"list","data":[{"id":"mock-primary","owned_by":"llama.cpp","max_model_len":65536}]}"#
                    };
                    let resp = format!(
                        "HTTP/1.1 200 OK\r\nContent-Type: application/json\r\nContent-Length: {}\r\nConnection: close\r\n\r\n{body}",
                        body.len()
                    );
                    let _ = stream.write_all(resp.as_bytes()).await;
                });
            }
        });

        let mut cfg = crate::test_support::mock_agent_config(&primary_url);
        cfg.model = "mock-primary".to_string();
        cfg.context_length = 65_536;

        let mut controller = OfflineFallbackController::new();
        let resolved = ResolvedOfflineGguf {
            path: gguf,
            model_id: "functiongemma-270m-boot-rlvr-v6.1-q8_0".to_string(),
            architecture: "gemma3".to_string(),
            sha256: "abc123".to_string(),
            size_bytes: 1024,
            context_length: FUNCTIONGEMMA_CTX_32K,
            pinned_sha256_verified: false,
        };

        // 1. Air-gapped latch guarantees 0 outbound bytes and blocks restore-primary.
        let outcome = controller.latch_with_running_loopback_server(
            &mut cfg,
            resolved,
            "http://127.0.0.1:41234/v1".to_string(),
            true,
        );
        assert_eq!(
            outcome.status.state,
            OfflineFallbackState::ActiveOfflineFallback
        );
        assert_eq!(outcome.status.outbound_network_bytes, 0);
        assert!(!outcome.status.bloom_verification_claimed);
        assert!(outcome.status.compact_tool_profile_active);
        assert!(outcome.status.compact_prompt_tokens > 0);
        assert!(outcome
            .status
            .capability_banner
            .contains("OFFLINE FALLBACK: FunctionGemma-270M"));
        assert!(controller.restore_primary(&mut cfg).await.is_err());

        // 2. Non-air-gap allows /restore-primary verification (`T122`).
        controller.set_air_gap(false);
        controller.queue_deep_synthesis_task("Refactor multi-file crate");
        assert_eq!(controller.queued_deep_synthesis_tasks().len(), 1);
        let restored = controller.restore_primary(&mut cfg).await.unwrap();
        assert_eq!(restored.restored_endpoint, primary_url);
        assert_eq!(restored.restored_model, "mock-primary");
        assert_eq!(controller.state(), OfflineFallbackState::OnlinePrimary);
        assert!(!controller.is_active());
        srv.abort();
    }

    #[test]
    fn offline_capability_banner_includes_rescue_guidance() {
        assert!(OFFLINE_CAPABILITY_BANNER.contains("OFFLINE FALLBACK: FunctionGemma-270M"));
        assert!(OFFLINE_CAPABILITY_BANNER.contains("0 outbound network bytes"));
        assert!(OFFLINE_CAPABILITY_BANNER.contains("selfware guide"));
        assert!(OFFLINE_CAPABILITY_BANNER.contains("selfware boot"));
        assert!(OFFLINE_CAPABILITY_BANNER.contains("/restore-primary"));
    }

    #[tokio::test]
    async fn air_gap_latch_stops_recovery_probe_and_keeps_zero_outbound_probes() {
        use std::sync::atomic::AtomicUsize;

        let tmp = tempfile::tempdir().unwrap();
        let gguf = tmp
            .path()
            .join("functiongemma-270m-boot-rlvr-v6.1-q8_0.gguf");
        write_synthetic_gemma3_gguf(&gguf);

        let hits = Arc::new(AtomicUsize::new(0));
        let hits_srv = Arc::clone(&hits);
        let listener = TcpListener::bind("127.0.0.1:0").await.unwrap();
        let primary_port = listener.local_addr().unwrap().port();
        let primary_url = format!("http://127.0.0.1:{primary_port}/v1");
        let srv = tokio::spawn(async move {
            loop {
                let Ok((mut stream, _)) = listener.accept().await else {
                    break;
                };
                hits_srv.fetch_add(1, Ordering::SeqCst);
                tokio::spawn(async move {
                    let mut buf = [0u8; 512];
                    let _ = stream.read(&mut buf).await;
                    let body = r#"{"object":"list","data":[{"id":"mock-primary","owned_by":"llama.cpp","max_model_len":65536}]}"#;
                    let resp = format!(
                        "HTTP/1.1 200 OK\r\nContent-Type: application/json\r\nContent-Length: {}\r\nConnection: close\r\n\r\n{body}",
                        body.len()
                    );
                    let _ = stream.write_all(resp.as_bytes()).await;
                });
            }
        });

        let mut cfg = crate::test_support::mock_agent_config(&primary_url);
        cfg.model = "mock-primary".to_string();
        let resolved = ResolvedOfflineGguf {
            path: gguf,
            model_id: "functiongemma-270m-boot-rlvr-v6.1-q8_0".to_string(),
            architecture: "gemma3".to_string(),
            sha256: "abc123".to_string(),
            size_bytes: 1024,
            context_length: FUNCTIONGEMMA_CTX_32K,
            pinned_sha256_verified: false,
        };

        let mut controller = OfflineFallbackController::new();
        controller.latch_with_running_loopback_server(
            &mut cfg,
            resolved.clone(),
            "http://127.0.0.1:41235/v1".to_string(),
            false,
        );
        // Re-latching with air_gap = true must cancel any running recovery probe
        // and prevent outbound probes even if `start_recovery_probe_if_eligible` is called.
        controller.start_recovery_probe_if_eligible(Duration::from_millis(50));
        controller.latch_with_running_loopback_server(
            &mut cfg,
            resolved,
            "http://127.0.0.1:41235/v1".to_string(),
            true,
        );
        let hits_before = hits.load(Ordering::SeqCst);
        tokio::time::sleep(Duration::from_millis(120)).await;
        assert_eq!(hits.load(Ordering::SeqCst), hits_before);
        assert_eq!(controller.outbound_network_bytes(), 0);
        assert!(controller.restore_primary(&mut cfg).await.is_err());
        srv.abort();
    }

    #[test]
    fn process_offline_latch_and_loopback_guard_block_non_loopback_egress() {
        let env_guard = crate::test_support::EnvGuard::capture(&["SELFWARE_OFFLINE"]);
        std::env::remove_var("SELFWARE_OFFLINE");
        let _offline = ScopedProcessOfflineMode::enter(false);
        assert!(!is_process_offline_mode());

        // Online mode permits remote endpoints.
        assert!(ensure_endpoint_allowed_in_offline_mode("https://api.openai.com/v1").is_ok());

        // SELFWARE_OFFLINE=1 and SELFWARE_OFFLINE=true activate offline mode.
        env_guard.set("SELFWARE_OFFLINE", "1");
        assert!(is_process_offline_mode());
        env_guard.set("SELFWARE_OFFLINE", "true");
        assert!(is_process_offline_mode());
        std::env::remove_var("SELFWARE_OFFLINE");
        assert!(!is_process_offline_mode());

        // Atomic process latch activates offline mode strictly.
        let _latched = ScopedProcessOfflineMode::enter(true);
        assert!(is_process_offline_mode());

        // Allowed loopback targets.
        for allowed in [
            "http://127.0.0.1:8080/v1",
            "https://127.0.0.1:8443/v1/chat/completions",
            "http://[::1]:11434/v1",
            "http://localhost:4317",
            "https://LOCALHOST:8000/v1/models",
        ] {
            assert!(
                ensure_endpoint_allowed_in_offline_mode(allowed).is_ok(),
                "expected loopback endpoint `{allowed}` to be allowed in offline mode"
            );
        }

        // Rejected non-loopback, spoofed userinfo, wildcard, or non-HTTP targets.
        for blocked in [
            "https://llm.selfware.design/v1",
            "https://huggingface.co/api/models",
            "https://otel.example.com:4317",
            "http://127.0.0.2:8080/v1",
            "http://0.0.0.0:8080/v1",
            "http://192.168.1.10:8000/v1",
            "http://127.0.0.1@evil.example.com/v1",
            "http://user:pass@127.0.0.1:8080/v1",
            "ftp://127.0.0.1:21/model.gguf",
            "not-a-url",
        ] {
            let err = ensure_endpoint_allowed_in_offline_mode(blocked)
                .expect_err(&format!("expected `{blocked}` to be blocked offline"));
            let typed = err
                .downcast_ref::<OfflineEgressBlockedError>()
                .expect("must return typed OfflineEgressBlockedError");
            assert_eq!(typed.code(), OFFLINE_EGRESS_BLOCKED_CODE);
            assert!(err.to_string().contains("offline_egress_blocked"));
        }
    }
}
