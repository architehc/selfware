//! Always-on bounded background device & resource monitor (`formal/PhiPolicyMetaAgentSimplexBounds.lean`, `formal/EndpointAndLocalStackEnablementBounds.lean`).
//!
//! Runs a lightweight (`<= 300 MiB` RSS budget target for Reflex FunctionGemma 270M)
//! monitoring loop on a configurable cadence (`default = 15s`, bounded alert queue)
//! polling:
//! 1. Hardware, memory (`measure_memory_snapshot()`), disk (`detect_available_disk_measured()`),
//!    CPU load, thermal pressure (`MobileThermalLevel`), and local `NativeGemma3Engine` /
//!    `llama-server` health (`probe_local_engine_status`).
//! 2. Primary endpoint reachability (`/v1/models` with 2s timeout), strictly **skipped
//!    with 0 outbound packets** when `air_gap == true` or `SELFWARE_OFFLINE=1`.
//! 3. Canonical `StateMachineState` & `ResourceRecommendation` plus `ProjectTracker` /
//!    `PhiPolicyEnforcer` timebox ticks (`50%`/`80%` checkpoints & `PhiPresence` routing).
//!
//! Exports a unified [`DeviceMonitorSnapshot`] schema wire-compatible with
//! `crates/selfware-mobile` (`LifecycleSnapshot` / `MobileThermalLevel`) without adding
//! any desktop crate dependencies to `selfware-mobile`.

use std::collections::VecDeque;
use std::path::{Path, PathBuf};
use std::sync::atomic::{AtomicBool, Ordering};
use std::sync::{Arc, Mutex, OnceLock};
use std::time::{Duration, Instant};

use anyhow::Result;
use chrono::{DateTime, Utc};
use serde::{Deserialize, Serialize};
use sysinfo::System;
use tokio::sync::watch;

use super::endpoint_scout::probe_openai_endpoint;
use super::model::{
    active_boot_server_kind, boot_dir, detect_available_disk_measured, find_llama_server,
    measure_memory_snapshot, BootMemorySnapshot, BOOT_PORT_RANGE,
};
use super::offline_fallback::{
    is_offline_forced, resolve_cached_offline_gguf, spawn_inprocess_offline_server,
    OfflineFallbackState,
};
use super::state_machine::{
    recommend_resources_for_state, GardenStatus, ReadinessEvidenceLevel, ResourceRecommendation,
    STANDARD_DISK_RESERVE_MB,
};
use crate::config::Config;
use crate::engine::hardware_probe::{probe_hardware, MobileThermalLevel};
use crate::engine::{probe_local_engine_status, EngineKind};
use crate::lifecycle::{ResourceEvent, ResourceKind};
use crate::phi::policy::{PhiPolicy, PhiPresence};
use crate::phi::project_policy::{
    PhiPolicyEnforcer, PhiProjectPolicy, PolicyDirective, TickContext,
};
use crate::phi::project_tracker::{ProjectTracker, DEFAULT_PROJECT_STORE_REL_PATH};
use crate::resources::{NewResource, ResourceHandle, ResourceRegistry};

/// Schema version for [`DeviceMonitorSnapshot`].
pub const MONITOR_SCHEMA_VERSION: u32 = 1;

/// Default monitor polling cadence in seconds.
pub const DEFAULT_MONITOR_INTERVAL_SECS: u64 = 15;

/// Target RSS ceiling (300 MiB) for always-on Reflex monitoring mode.
pub const MONITOR_RSS_TARGET_MB: u64 = 300;

/// Maximum bounded alerts retained by [`DeviceMonitorService`].
pub const MAX_MONITOR_ALERTS: usize = 32;

/// Mobile-compatible lifecycle event enum (`crates/selfware-mobile/src/ffi.rs::LifecycleEvent`).
#[derive(Debug, Clone, Copy, PartialEq, Eq, Default, Serialize, Deserialize)]
#[serde(rename_all = "snake_case")]
pub enum MonitorLifecycleEvent {
    #[default]
    Foreground,
    Background,
    MemoryWarning,
    ThermalChange,
}

fn default_true() -> bool {
    true
}

/// Wire-compatible lifecycle snapshot matching `crates/selfware-mobile` `LifecycleSnapshot`.
#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
pub struct MonitorLifecycleSnapshot {
    pub last_event: MonitorLifecycleEvent,
    #[serde(default = "default_true")]
    pub app_in_foreground: bool,
    pub kv_cache_warm: bool,
    pub active_model_loaded: bool,
}

impl Default for MonitorLifecycleSnapshot {
    fn default() -> Self {
        Self {
            last_event: MonitorLifecycleEvent::Foreground,
            app_in_foreground: true,
            kv_cache_warm: false,
            active_model_loaded: false,
        }
    }
}

/// Severity classification for bounded monitor alerts.
#[derive(Debug, Clone, Copy, PartialEq, Eq, Serialize, Deserialize)]
#[serde(rename_all = "snake_case")]
pub enum DeviceMonitorAlertSeverity {
    Info,
    Warn,
    Critical,
}

/// Actionable alert emitted by the always-on monitor.
#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
pub struct DeviceMonitorAlert {
    pub id: String,
    pub severity: DeviceMonitorAlertSeverity,
    pub title: String,
    pub detail: String,
    pub state_machine_id: String,
    pub emitted_at_utc: DateTime<Utc>,
}

/// Summary of the Phi project tracker & policy tick evaluated during a monitor sample.
#[derive(Debug, Clone, Default, PartialEq, Eq, Serialize, Deserialize)]
pub struct PhiMonitorTickSummary {
    pub active_projects: usize,
    pub verified_tasks: usize,
    pub caveated_tasks: usize,
    pub in_flight_tasks: usize,
    pub blocked_tasks: usize,
    pub directives_emitted: usize,
    pub non_p0_spawns_frozen: bool,
    pub stalled_workers: usize,
}

/// Serializable memory footprint snapshot derived from [`BootMemorySnapshot`].
#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
pub struct MonitorMemorySnapshot {
    pub selfware_rss_mb: u64,
    pub llama_server_pid: Option<u32>,
    pub llama_server_rss_mb: Option<u64>,
    pub llama_server_ctx: Option<usize>,
    pub combined_rss_mb: u64,
    pub system_available_mb: u64,
    pub system_total_mb: u64,
    pub measured: bool,
}

impl From<&BootMemorySnapshot> for MonitorMemorySnapshot {
    fn from(src: &BootMemorySnapshot) -> Self {
        Self {
            selfware_rss_mb: src.selfware_rss_mb,
            llama_server_pid: src.llama_server_pid,
            llama_server_rss_mb: src.llama_server_rss_mb,
            llama_server_ctx: src.llama_server_ctx,
            combined_rss_mb: src.combined_rss_mb,
            system_available_mb: src.system_available_mb,
            system_total_mb: src.system_total_mb,
            measured: src.measured,
        }
    }
}

/// Provenance of [`DeviceMonitorSnapshot::thermal_level`] (`AGENTS.md` Rule 3).
#[derive(Debug, Clone, Copy, PartialEq, Eq, Default, Serialize, Deserialize)]
#[serde(rename_all = "snake_case")]
pub enum ThermalTelemetrySource {
    /// Directly measured from a host hardware/OS thermal sensor (Linux sysfs thermal_zone or macOS `pmset -g therm`).
    HardwareSensorMeasured,
    /// Derived resource-pressure heuristic from CPU% and RAM% because no hardware thermal sensor was readable.
    #[default]
    DerivedFromCpuMemUnmeasured,
    /// Neither a hardware thermal sensor nor CPU/RAM pressure could be measured.
    Unmeasured,
}

impl ThermalTelemetrySource {
    pub const fn as_str(self) -> &'static str {
        match self {
            Self::HardwareSensorMeasured => "hardware_sensor_measured",
            Self::DerivedFromCpuMemUnmeasured => "derived_from_cpu_mem_unmeasured",
            Self::Unmeasured => "unmeasured",
        }
    }
}

/// Unified desktop + mobile-compatible monitor snapshot (`AGENTS.md` Rules 3 & 4).
#[derive(Debug, Clone, PartialEq, Serialize, Deserialize)]
pub struct DeviceMonitorSnapshot {
    pub schema_version: u32,
    pub captured_at_utc: DateTime<Utc>,
    /// Explicitly `false` for live host probes; `true` only for simulated runs.
    pub simulated: bool,
    pub tick_index: u64,
    pub memory: MonitorMemorySnapshot,
    pub rss_within_monitor_budget: bool,
    pub rss_budget_target_mb: u64,
    pub disk_available_mb: u64,
    pub disk_measured: bool,
    pub disk_reserve_ok: bool,
    pub thermal_level: MobileThermalLevel,
    /// `true` strictly when [`Self::thermal_level`] came from a real hardware/OS thermal sensor.
    #[serde(default)]
    pub thermal_sensor_measured: bool,
    /// Explicit provenance distinguishing hardware thermal sensor readings from derived CPU/RAM heuristics.
    #[serde(default)]
    pub thermal_telemetry_source: ThermalTelemetrySource,
    /// Measured host battery state (`Some(true)` = on battery, `Some(false)` = AC power, `None` = unmeasured).
    #[serde(default)]
    pub on_battery: Option<bool>,
    /// `true` when [`Self::on_battery`] was measured via the host OS power reader.
    #[serde(default)]
    pub power_state_measured: bool,
    pub cpu_usage_pct: Option<f32>,
    pub gpu_vendor: Option<String>,
    pub lifecycle: MonitorLifecycleSnapshot,
    pub engine_kind: Option<EngineKind>,
    pub engine_healthy: bool,
    pub endpoint_reachable: Option<bool>,
    pub air_gap: bool,
    pub outbound_probe_packets: u64,
    pub offline_fallback_state: OfflineFallbackState,
    pub active_model_id: String,
    pub state_machine_id: String,
    pub garden_status: GardenStatus,
    #[serde(default)]
    pub readiness_evidence: ReadinessEvidenceLevel,
    #[serde(default)]
    pub status_badge: String,
    pub resource_recommendation: ResourceRecommendation,
    pub phi_timebox_summary: PhiMonitorTickSummary,
    pub alerts: Vec<DeviceMonitorAlert>,
}

/// Configuration for [`DeviceMonitorService`] and `selfware boot --monitor`.
#[derive(Debug, Clone)]
pub struct DeviceMonitorConfig {
    pub interval_secs: u64,
    pub air_gap: bool,
    pub endpoint_url: Option<String>,
    pub model_id: Option<String>,
    pub max_ticks: Option<u64>,
    pub json_output: bool,
    pub workspace_dir: PathBuf,
    pub start_local_reflex: bool,
}

impl Default for DeviceMonitorConfig {
    fn default() -> Self {
        Self {
            interval_secs: DEFAULT_MONITOR_INTERVAL_SECS,
            air_gap: false,
            endpoint_url: None,
            model_id: None,
            max_ticks: None,
            json_output: false,
            workspace_dir: std::env::current_dir().unwrap_or_else(|_| PathBuf::from(".")),
            start_local_reflex: false,
        }
    }
}

impl DeviceMonitorConfig {
    pub fn clamped_interval(&self) -> Duration {
        Duration::from_secs(self.interval_secs.clamp(1, 3600))
    }

    pub fn from_config(config: &Config, air_gap_override: bool) -> Self {
        let forced_offline = air_gap_override || is_offline_forced(config);
        Self {
            interval_secs: DEFAULT_MONITOR_INTERVAL_SECS,
            air_gap: forced_offline,
            endpoint_url: Some(config.endpoint.clone()),
            model_id: Some(config.model.clone()),
            max_ticks: None,
            json_output: false,
            workspace_dir: std::env::current_dir().unwrap_or_else(|_| PathBuf::from(".")),
            start_local_reflex: false,
        }
    }
}

static GLOBAL_LATEST_SNAPSHOT: OnceLock<Mutex<Option<DeviceMonitorSnapshot>>> = OnceLock::new();
static GLOBAL_MONITOR_ACTIVE: AtomicBool = AtomicBool::new(false);

fn global_snapshot_slot() -> &'static Mutex<Option<DeviceMonitorSnapshot>> {
    GLOBAL_LATEST_SNAPSHOT.get_or_init(|| Mutex::new(None))
}

/// Store the latest monitor snapshot for CLI / Web Panel inspection.
pub fn record_global_monitor_snapshot(snapshot: DeviceMonitorSnapshot) {
    if let Ok(mut guard) = global_snapshot_slot().lock() {
        *guard = Some(snapshot);
    }
}

/// Read the latest recorded monitor snapshot, if any.
pub fn latest_global_monitor_snapshot() -> Option<DeviceMonitorSnapshot> {
    global_snapshot_slot()
        .lock()
        .ok()
        .and_then(|guard| guard.clone())
}

/// Whether a background device monitor is currently running in this process.
pub fn is_global_monitor_active() -> bool {
    GLOBAL_MONITOR_ACTIVE.load(Ordering::Acquire)
}

/// Classify monitor state-machine node, garden health, 5-stage readiness evidence, and status badge
/// without ever reporting `GardenStatus::Bloom` unless `FirstTaskVerified` evidence is present (`P0.3`).
pub fn classify_monitor_readiness_state(
    air_gap: bool,
    engine_healthy: bool,
    endpoint_reachable: Option<bool>,
    verified_readiness: Option<ReadinessEvidenceLevel>,
) -> (&'static str, GardenStatus, ReadinessEvidenceLevel, String) {
    if air_gap {
        if engine_healthy {
            if verified_readiness == Some(ReadinessEvidenceLevel::FirstTaskVerified) {
                (
                    "C_COUPLED_BLOOM_READY",
                    GardenStatus::Bloom,
                    ReadinessEvidenceLevel::FirstTaskVerified,
                    GardenStatus::Bloom.as_str().to_string(),
                )
            } else {
                let ev = verified_readiness.unwrap_or(ReadinessEvidenceLevel::EndpointVerified);
                (
                    "P_BACKEND_FAILOVER_SWITCH",
                    GardenStatus::Grow,
                    ev,
                    GardenStatus::Grow.as_str().to_string(),
                )
            }
        } else {
            (
                "E_LOCAL_WARMING_UP",
                GardenStatus::Wilt,
                ReadinessEvidenceLevel::Unmeasured,
                GardenStatus::Wilt.as_str().to_string(),
            )
        }
    } else if endpoint_reachable == Some(false) {
        (
            "F_ENGINE_MIDTASK_CRASH_FROST",
            GardenStatus::Frost,
            ReadinessEvidenceLevel::ConfigWrittenUnverified,
            GardenStatus::Frost.as_str().to_string(),
        )
    } else if engine_healthy || endpoint_reachable == Some(true) {
        if verified_readiness == Some(ReadinessEvidenceLevel::FirstTaskVerified) {
            (
                "C_COUPLED_BLOOM_READY",
                GardenStatus::Bloom,
                ReadinessEvidenceLevel::FirstTaskVerified,
                GardenStatus::Bloom.as_str().to_string(),
            )
        } else {
            let ev = verified_readiness.unwrap_or(ReadinessEvidenceLevel::EndpointVerified);
            let state_id = if engine_healthy {
                "E_LOCAL_SERVING_READY"
            } else {
                "E_CLOUD_SERVING_READY"
            };
            (
                state_id,
                GardenStatus::Grow,
                ev,
                GardenStatus::Grow.as_str().to_string(),
            )
        }
    } else {
        (
            "H_CONFIG_BOOTSTRAP",
            GardenStatus::Unmeasured,
            ReadinessEvidenceLevel::Unmeasured,
            GardenStatus::Unmeasured.as_str().to_string(),
        )
    }
}

/// Bounded stateful sampler executing each monitor tick.
pub struct DeviceMonitorService {
    config: DeviceMonitorConfig,
    tick_index: u64,
    start_instant: Instant,
    alerts: VecDeque<DeviceMonitorAlert>,
    sys: System,
    total_outbound_probe_packets: u64,
    local_reflex_server: Option<crate::engine::NativeServerHandle>,
    local_reflex_attempted: bool,
    verified_readiness: Option<ReadinessEvidenceLevel>,
    local_port_range_override: Option<std::ops::RangeInclusive<u16>>,
}

impl DeviceMonitorService {
    pub fn new(config: DeviceMonitorConfig) -> Self {
        Self {
            config,
            tick_index: 0,
            start_instant: Instant::now(),
            alerts: VecDeque::with_capacity(MAX_MONITOR_ALERTS),
            sys: System::new(),
            total_outbound_probe_packets: 0,
            local_reflex_server: None,
            local_reflex_attempted: false,
            verified_readiness: None,
            local_port_range_override: None,
        }
    }

    pub fn with_readiness_evidence(mut self, level: ReadinessEvidenceLevel) -> Self {
        self.verified_readiness = Some(level);
        self
    }

    pub fn set_readiness_evidence(&mut self, level: Option<ReadinessEvidenceLevel>) {
        self.verified_readiness = level;
    }

    #[cfg(test)]
    fn with_local_port_range(mut self, range: std::ops::RangeInclusive<u16>) -> Self {
        self.local_port_range_override = Some(range);
        self
    }

    pub async fn shutdown(&mut self) {
        if let Some(handle) = self.local_reflex_server.take() {
            handle.shutdown().await;
        }
    }

    pub fn config(&self) -> &DeviceMonitorConfig {
        &self.config
    }

    fn push_alert(&mut self, alert: DeviceMonitorAlert) {
        if self.alerts.len() >= MAX_MONITOR_ALERTS {
            self.alerts.pop_front();
        }
        self.alerts.push_back(alert);
    }

    fn classify_thermal_level_from_pressure(
        &self,
        mem: &BootMemorySnapshot,
        cpu_pct: Option<f32>,
    ) -> MobileThermalLevel {
        let mem_pct = if mem.system_total_mb > 0 {
            let used = mem.system_total_mb.saturating_sub(mem.system_available_mb);
            (used as f64 / mem.system_total_mb as f64) * 100.0
        } else {
            0.0
        };
        let cpu = cpu_pct.unwrap_or(0.0);
        if (mem.measured && mem_pct >= 95.0) || cpu >= 97.0 {
            MobileThermalLevel::Critical
        } else if (mem.measured && mem_pct >= 88.0) || cpu >= 85.0 {
            MobileThermalLevel::Serious
        } else if (mem.measured && mem_pct >= 75.0) || cpu >= 65.0 {
            MobileThermalLevel::Fair
        } else {
            MobileThermalLevel::Nominal
        }
    }

    fn probe_thermal_telemetry(
        &self,
        mem: &BootMemorySnapshot,
        cpu_pct: Option<f32>,
    ) -> (MobileThermalLevel, ThermalTelemetrySource, bool) {
        if let Some(measured) = probe_host_thermal_sensor() {
            return (
                measured,
                ThermalTelemetrySource::HardwareSensorMeasured,
                true,
            );
        }
        if mem.measured || cpu_pct.is_some() {
            return (
                self.classify_thermal_level_from_pressure(mem, cpu_pct),
                ThermalTelemetrySource::DerivedFromCpuMemUnmeasured,
                false,
            );
        }
        (
            MobileThermalLevel::Nominal,
            ThermalTelemetrySource::Unmeasured,
            false,
        )
    }

    /// Execute one bounded monitoring sample across hardware, connectivity,
    /// state machine, and Phi timeboxes.
    pub async fn sample_once(
        &mut self,
        tracker: &mut ProjectTracker,
        enforcer: &mut PhiPolicyEnforcer,
        presence: &mut PhiPresence,
        stalled_workers: usize,
    ) -> DeviceMonitorSnapshot {
        self.tick_index += 1;
        let now_utc = Utc::now();
        let now_ms = self.start_instant.elapsed().as_millis() as u64;

        // 1. Hardware, memory, disk & CPU load
        self.sys.refresh_cpu_usage();
        let cpu_usage_pct = {
            let cpus = self.sys.cpus();
            if cpus.is_empty() {
                None
            } else {
                let sum: f32 = cpus.iter().map(|c| c.cpu_usage()).sum();
                Some((sum / cpus.len() as f32).clamp(0.0, 100.0))
            }
        };

        let hw = probe_hardware();
        let mem = measure_memory_snapshot();
        let (disk_available_mb, disk_measured) = detect_available_disk_measured(&boot_dir());
        let disk_reserve_ok = disk_measured && disk_available_mb >= STANDARD_DISK_RESERVE_MB;
        let (thermal_level, thermal_telemetry_source, thermal_sensor_measured) =
            self.probe_thermal_telemetry(&mem, cpu_usage_pct);
        let gpu_vendor = hw
            .primary_gpu()
            .map(|g| format!("{:?}:{}", g.vendor, g.name));

        // 2. Local engine health (pure loopback)
        let llama_bin = find_llama_server();
        let port_range = self
            .local_port_range_override
            .clone()
            .unwrap_or(BOOT_PORT_RANGE);
        let local_report = probe_local_engine_status(
            &hw,
            port_range,
            active_boot_server_kind(),
            llama_bin.as_deref(),
            Duration::from_millis(200),
        );
        let mut engine_kind = if local_report.kind == EngineKind::StandbyNoServer {
            None
        } else {
            Some(local_report.kind)
        };
        let mut engine_healthy =
            local_report.neural_inference && engine_kind != Some(EngineKind::StubHarness);
        let mut local_reflex_model_id: Option<String> = None;
        if self.local_reflex_server.is_some() {
            engine_kind = Some(EngineKind::InProcessRust);
            engine_healthy = true;
        } else if self.config.start_local_reflex && !engine_healthy && !self.local_reflex_attempted
        {
            self.local_reflex_attempted = true;
            let exe_dir = std::env::current_exe()
                .ok()
                .and_then(|p| p.parent().map(Path::to_path_buf));
            match resolve_cached_offline_gguf(
                &boot_dir(),
                exe_dir.as_deref(),
                Some(&self.config.workspace_dir),
                self.config.model_id.as_deref(),
            ) {
                Ok(resolved) => match spawn_inprocess_offline_server(&resolved).await {
                    Ok(handle) => {
                        local_reflex_model_id = Some(resolved.model_id);
                        self.local_reflex_server = Some(handle);
                        engine_kind = Some(EngineKind::InProcessRust);
                        engine_healthy = true;
                    }
                    Err(err) => {
                        self.push_alert(DeviceMonitorAlert {
                            id: format!("local-reflex-spawn-{}", self.tick_index),
                            severity: DeviceMonitorAlertSeverity::Warn,
                            title: "Local Reflex engine startup failed".to_string(),
                            detail: err.to_string(),
                            state_machine_id: "E_LOCAL_WARMING_UP".to_string(),
                            emitted_at_utc: now_utc,
                        });
                    }
                },
                Err(err) => {
                    self.push_alert(DeviceMonitorAlert {
                        id: format!("local-reflex-gguf-{}", self.tick_index),
                        severity: DeviceMonitorAlertSeverity::Warn,
                        title: "No cached local FunctionGemma GGUF for monitor".to_string(),
                        detail: err.to_string(),
                        state_machine_id: "E_LOCAL_WARMING_UP".to_string(),
                        emitted_at_utc: now_utc,
                    });
                }
            }
        }

        // 3. Connectivity watchdog (0 outbound packets when air_gap / offline)
        let env_offline = super::offline_fallback::is_process_offline_mode();
        let air_gap = self.config.air_gap || env_offline;
        let mut tick_packets: u64 = 0;
        let endpoint_reachable = if air_gap {
            None
        } else if let Some(ref ep) = self.config.endpoint_url {
            let trimmed = ep.trim();
            if trimmed.is_empty() {
                None
            } else {
                tick_packets = 1;
                self.total_outbound_probe_packets += 1;
                let res = probe_openai_endpoint(
                    trimmed,
                    "Monitor Endpoint Watchdog",
                    None,
                    self.config.model_id.as_deref(),
                    None,
                    None,
                    Duration::from_secs(2),
                )
                .await;
                Some(res.is_some())
            }
        } else {
            None
        };

        // 4. Derive state-machine node + readiness evidence + resource recommendation
        let (state_id, garden_status, readiness_evidence, status_badge) =
            classify_monitor_readiness_state(
                air_gap,
                engine_healthy,
                endpoint_reachable,
                self.verified_readiness,
            );
        let rec = recommend_resources_for_state(
            state_id,
            Some(&hw),
            disk_measured.then_some(disk_available_mb),
            None,
        );

        // 5. Evaluate Phi ProjectTracker & PhiPolicyEnforcer tick using real host power state
        let on_battery_probed = crate::schedule::probe_host_on_battery();
        let power_state_measured = on_battery_probed.is_some();
        let tick_ctx = TickContext {
            now_ms,
            now_utc,
            on_battery: on_battery_probed.unwrap_or(false),
            active_frost_incidents: if endpoint_reachable == Some(false) && !air_gap {
                vec!["primary_endpoint_unreachable".to_string()]
            } else {
                Vec::new()
            },
            pending_permissions: Vec::new(),
            session_taint_active: false,
            recent_caveated_runs: Vec::new(),
        };
        let eval = enforcer.evaluate_tick(tracker, presence, &tick_ctx);
        let mut verified_tasks = 0usize;
        let mut caveated_tasks = 0usize;
        let mut in_flight_tasks = 0usize;
        let mut blocked_tasks = 0usize;
        for proj in &tracker.projects {
            for ms in &proj.milestones {
                let bd = ms.breakdown();
                verified_tasks += bd.verified_count;
                caveated_tasks += bd.caveated_count;
                in_flight_tasks += bd.in_flight_count;
                blocked_tasks += bd.blocked_count;
            }
        }

        // 6. Record bounded alerts from thermal, RSS, disk, endpoint, or Phi directives
        let rss_within_monitor_budget = mem.combined_rss_mb <= MONITOR_RSS_TARGET_MB;
        if !rss_within_monitor_budget {
            self.push_alert(DeviceMonitorAlert {
                id: format!("rss-budget-{}", self.tick_index),
                severity: DeviceMonitorAlertSeverity::Warn,
                title: "Monitor RSS exceeds 300 MiB target".to_string(),
                detail: format!(
                    "combined_rss_mb={} MiB (selfware={} MiB)",
                    mem.combined_rss_mb, mem.selfware_rss_mb
                ),
                state_machine_id: state_id.to_string(),
                emitted_at_utc: now_utc,
            });
        }
        if disk_measured && !disk_reserve_ok {
            self.push_alert(DeviceMonitorAlert {
                id: format!("disk-reserve-{}", self.tick_index),
                severity: DeviceMonitorAlertSeverity::Critical,
                title: "Free disk below 4,096 MiB reserve".to_string(),
                detail: format!("disk_available_mb={} MiB", disk_available_mb),
                state_machine_id: state_id.to_string(),
                emitted_at_utc: now_utc,
            });
        }
        if matches!(
            thermal_level,
            MobileThermalLevel::Serious | MobileThermalLevel::Critical
        ) {
            let title = if thermal_sensor_measured {
                format!("Elevated hardware thermal state ({thermal_level:?})")
            } else {
                format!(
                    "Elevated derived CPU/memory pressure ({thermal_level:?}; thermal sensor unmeasured)"
                )
            };
            self.push_alert(DeviceMonitorAlert {
                id: format!("thermal-{}", self.tick_index),
                severity: DeviceMonitorAlertSeverity::Warn,
                title,
                detail: format!(
                    "source={} cpu={:.1}% avail_ram={} MiB",
                    thermal_telemetry_source.as_str(),
                    cpu_usage_pct.unwrap_or(0.0),
                    mem.system_available_mb
                ),
                state_machine_id: state_id.to_string(),
                emitted_at_utc: now_utc,
            });
        }
        for d in &eval.directives {
            match d {
                PolicyDirective::Steer {
                    task_id,
                    action,
                    reason,
                } => self.push_alert(DeviceMonitorAlert {
                    id: format!("phi-steer-{task_id}"),
                    severity: DeviceMonitorAlertSeverity::Warn,
                    title: format!("Phi 50% checkpoint steer ({action})"),
                    detail: reason.clone(),
                    state_machine_id: state_id.to_string(),
                    emitted_at_utc: now_utc,
                }),
                PolicyDirective::FreezeNonP0Spawns {
                    milestone_id,
                    reason,
                    ..
                } => self.push_alert(DeviceMonitorAlert {
                    id: format!("phi-freeze-{milestone_id}"),
                    severity: DeviceMonitorAlertSeverity::Critical,
                    title: "Phi 80% checkpoint froze non-P0 spawns".to_string(),
                    detail: reason.clone(),
                    state_machine_id: state_id.to_string(),
                    emitted_at_utc: now_utc,
                }),
                PolicyDirective::ImmediateInterrupt {
                    trigger, reason, ..
                } => self.push_alert(DeviceMonitorAlert {
                    id: format!("phi-int-{trigger:?}-{}", self.tick_index),
                    severity: DeviceMonitorAlertSeverity::Critical,
                    title: format!("Phi interrupt: {trigger:?}"),
                    detail: reason.clone(),
                    state_machine_id: state_id.to_string(),
                    emitted_at_utc: now_utc,
                }),
                _ => {}
            }
        }

        let last_event = if matches!(
            thermal_level,
            MobileThermalLevel::Serious | MobileThermalLevel::Critical
        ) {
            MonitorLifecycleEvent::ThermalChange
        } else if !rss_within_monitor_budget {
            MonitorLifecycleEvent::MemoryWarning
        } else {
            MonitorLifecycleEvent::Foreground
        };

        let offline_fallback_state = if air_gap {
            OfflineFallbackState::ActiveOfflineFallback
        } else {
            OfflineFallbackState::OnlinePrimary
        };

        let active_model_id = local_reflex_model_id
            .or_else(|| local_report.model_id.clone())
            .or_else(|| self.config.model_id.clone())
            .unwrap_or_else(|| "functiongemma-270m-it".to_string());

        let snapshot = DeviceMonitorSnapshot {
            schema_version: MONITOR_SCHEMA_VERSION,
            captured_at_utc: now_utc,
            simulated: false,
            tick_index: self.tick_index,
            memory: MonitorMemorySnapshot::from(&mem),
            rss_within_monitor_budget,
            rss_budget_target_mb: MONITOR_RSS_TARGET_MB,
            disk_available_mb,
            disk_measured,
            disk_reserve_ok,
            thermal_level,
            thermal_sensor_measured,
            thermal_telemetry_source,
            on_battery: on_battery_probed,
            power_state_measured,
            cpu_usage_pct,
            gpu_vendor,
            lifecycle: MonitorLifecycleSnapshot {
                last_event,
                app_in_foreground: true,
                kv_cache_warm: engine_healthy,
                active_model_loaded: engine_healthy,
            },
            engine_kind,
            engine_healthy,
            endpoint_reachable,
            air_gap,
            outbound_probe_packets: tick_packets,
            offline_fallback_state,
            active_model_id,
            state_machine_id: state_id.to_string(),
            garden_status,
            readiness_evidence,
            status_badge,
            resource_recommendation: rec,
            phi_timebox_summary: PhiMonitorTickSummary {
                active_projects: tracker.projects.len(),
                verified_tasks,
                caveated_tasks,
                in_flight_tasks,
                blocked_tasks,
                directives_emitted: eval.directives.len(),
                non_p0_spawns_frozen: eval.non_p0_spawns_frozen,
                stalled_workers,
            },
            alerts: self.alerts.iter().cloned().collect(),
        };

        record_global_monitor_snapshot(snapshot.clone());
        snapshot
    }
}

/// Handle to an always-on background monitor task registered in [`ResourceRegistry`].
pub struct MonitorHandle {
    resource_id: Option<String>,
    registry: Option<Arc<ResourceRegistry>>,
    shutdown_tx: watch::Sender<bool>,
    running: Arc<AtomicBool>,
    latest: Arc<Mutex<Option<DeviceMonitorSnapshot>>>,
    task: Option<tokio::task::JoinHandle<()>>,
}

impl std::fmt::Debug for MonitorHandle {
    fn fmt(&self, f: &mut std::fmt::Formatter<'_>) -> std::fmt::Result {
        f.debug_struct("MonitorHandle")
            .field("resource_id", &self.resource_id)
            .field("running", &self.is_running())
            .finish()
    }
}

impl Drop for MonitorHandle {
    fn drop(&mut self) {
        let _ = self.shutdown_tx.send(true);
        self.running.store(false, Ordering::Release);
        GLOBAL_MONITOR_ACTIVE.store(false, Ordering::Release);
        if let Some(task) = self.task.take() {
            task.abort();
        }
        self.release_resource_record();
    }
}

impl MonitorHandle {
    fn release_resource_record(&self) {
        if let Some(ref rid) = self.resource_id {
            let reg: &ResourceRegistry = match self.registry {
                Some(ref r) => r.as_ref(),
                None => ResourceRegistry::global(),
            };
            let _ = reg.transition(rid, ResourceEvent::Drain, "monitor stopped", None);
            let _ = reg.transition(rid, ResourceEvent::Stopped, "monitor released", None);
        }
    }

    pub fn is_running(&self) -> bool {
        self.running.load(Ordering::Acquire)
    }

    pub fn resource_id(&self) -> Option<&str> {
        self.resource_id.as_deref()
    }

    pub fn latest_snapshot(&self) -> Option<DeviceMonitorSnapshot> {
        self.latest.lock().ok().and_then(|g| g.clone())
    }

    /// Gracefully stop the background monitor task via `watch` channel, await task
    /// exit, and release its `ResourceRegistry` entry cleanly.
    pub async fn stop(mut self) {
        let _ = self.shutdown_tx.send(true);
        self.running.store(false, Ordering::Release);
        GLOBAL_MONITOR_ACTIVE.store(false, Ordering::Release);
        if let Some(task) = self.task.take() {
            let _ = tokio::time::timeout(Duration::from_secs(2), task).await;
        }
        self.release_resource_record();
        self.resource_id = None;
    }
}

/// Spawn the always-on background device monitor registered with [`ResourceRegistry::global()`].
pub fn spawn_background_monitor(config: DeviceMonitorConfig) -> Result<MonitorHandle> {
    spawn_background_monitor_with_registry(config, None)
}

/// Spawn the background device monitor against an explicit [`ResourceRegistry`]
/// (or [`ResourceRegistry::global()`] when `None`).
pub fn spawn_background_monitor_with_registry(
    config: DeviceMonitorConfig,
    registry: Option<Arc<ResourceRegistry>>,
) -> Result<MonitorHandle> {
    let reg_ref: &ResourceRegistry = match registry {
        Some(ref r) => r.as_ref(),
        None => ResourceRegistry::global(),
    };
    let pid = std::process::id();
    let new_res = NewResource::new(
        ResourceKind::Server,
        ResourceHandle::Process {
            pid,
            pgid: None,
            start_time: crate::resources::process_start_time(pid),
            managed_id: Some("device_monitor".to_string()),
        },
        format!(
            "always-on monitor ({}s)",
            config.interval_secs.clamp(1, 3600)
        ),
    );
    let resource_id = reg_ref.register(new_res).ok();

    let (shutdown_tx, mut shutdown_rx) = watch::channel(false);
    let running = Arc::new(AtomicBool::new(true));
    let running_clone = Arc::clone(&running);
    let latest = Arc::new(Mutex::new(None));
    let latest_clone = Arc::clone(&latest);
    GLOBAL_MONITOR_ACTIVE.store(true, Ordering::Release);

    let interval = config.clamped_interval();
    let max_ticks = config.max_ticks;
    let store_path = config.workspace_dir.join(DEFAULT_PROJECT_STORE_REL_PATH);

    let task = tokio::spawn(async move {
        let mut service = DeviceMonitorService::new(config);
        let mut enforcer = PhiPolicyEnforcer::new(PhiProjectPolicy::default());
        let mut presence = PhiPresence::new(&PhiPolicy::from_env());
        let mut ticker = tokio::time::interval(interval);
        ticker.set_missed_tick_behavior(tokio::time::MissedTickBehavior::Skip);

        let mut ticks_done = 0u64;
        loop {
            tokio::select! {
                _ = shutdown_rx.changed() => {
                    if *shutdown_rx.borrow() {
                        break;
                    }
                }
                _ = ticker.tick() => {
                    if *shutdown_rx.borrow() {
                        break;
                    }
                    let mut tracker = load_tracker_best_effort(&store_path);
                    let snap = service.sample_once(&mut tracker, &mut enforcer, &mut presence, 0).await;
                    if let Ok(mut guard) = latest_clone.lock() {
                        *guard = Some(snap);
                    }
                    ticks_done += 1;
                    if max_ticks.is_some_and(|cap| ticks_done >= cap) {
                        break;
                    }
                }
            }
        }
        service.shutdown().await;
        running_clone.store(false, Ordering::Release);
        GLOBAL_MONITOR_ACTIVE.store(false, Ordering::Release);
    });

    Ok(MonitorHandle {
        resource_id,
        registry,
        shutdown_tx,
        running,
        latest,
        task: Some(task),
    })
}

fn load_tracker_best_effort(store_path: &Path) -> ProjectTracker {
    if store_path.is_file() {
        ProjectTracker::load_from_path(store_path).unwrap_or_else(|_| ProjectTracker::new())
    } else {
        ProjectTracker::new()
    }
}

/// Parse a Linux `/sys/class/thermal`-shaped directory (`thermal_zone*/temp` in millidegrees C).
/// Returns `None` when no readable, plausible sensor temperatures exist.
pub fn parse_linux_thermal_zone_dir(dir: &Path) -> Option<MobileThermalLevel> {
    let entries = std::fs::read_dir(dir).ok()?;
    let mut max_temp_c: Option<f32> = None;
    for entry in entries.flatten() {
        let path = entry.path();
        let Some(name) = path.file_name().and_then(|n| n.to_str()) else {
            continue;
        };
        if !name.starts_with("thermal_zone") {
            continue;
        }
        let Ok(raw) = std::fs::read_to_string(path.join("temp")) else {
            continue;
        };
        let Ok(millideg) = raw.trim().parse::<i64>() else {
            continue;
        };
        if !(1_000..=150_000).contains(&millideg) {
            continue;
        }
        let temp_c = millideg as f32 / 1000.0;
        max_temp_c = Some(max_temp_c.map_or(temp_c, |cur| cur.max(temp_c)));
    }
    let temp = max_temp_c?;
    Some(if temp >= 90.0 {
        MobileThermalLevel::Critical
    } else if temp >= 80.0 {
        MobileThermalLevel::Serious
    } else if temp >= 70.0 {
        MobileThermalLevel::Fair
    } else {
        MobileThermalLevel::Nominal
    })
}

/// Parse macOS `pmset -g therm` stdout into a measured [`MobileThermalLevel`],
/// returning `None` when the output does not contain a recognized thermal reading.
pub fn parse_macos_pmset_therm_output(stdout: &str) -> Option<MobileThermalLevel> {
    for line in stdout.lines() {
        let trimmed = line.trim();
        if let Some((_, val_str)) = trimmed.split_once("CPU_Speed_Limit") {
            let digits: String = val_str
                .chars()
                .skip_while(|c| !c.is_ascii_digit())
                .take_while(|c| c.is_ascii_digit())
                .collect();
            if let Ok(limit) = digits.parse::<u32>() {
                return Some(if limit <= 50 {
                    MobileThermalLevel::Critical
                } else if limit <= 75 {
                    MobileThermalLevel::Serious
                } else if limit <= 95 {
                    MobileThermalLevel::Fair
                } else {
                    MobileThermalLevel::Nominal
                });
            }
        }
    }
    if stdout.contains("No thermal warning level has been recorded") {
        return Some(MobileThermalLevel::Nominal);
    }
    None
}

fn probe_host_thermal_sensor() -> Option<MobileThermalLevel> {
    #[cfg(target_os = "linux")]
    {
        parse_linux_thermal_zone_dir(Path::new("/sys/class/thermal"))
    }
    #[cfg(target_os = "macos")]
    {
        let mut cmd = std::process::Command::new("pmset");
        crate::safety::process_env::sanitize_std_command_env(&mut cmd);
        let out = cmd.args(["-g", "therm"]).output().ok()?;
        if !out.status.success() {
            return None;
        }
        let text = String::from_utf8_lossy(&out.stdout);
        parse_macos_pmset_therm_output(&text)
    }
    #[cfg(not(any(target_os = "linux", target_os = "macos")))]
    {
        None
    }
}

/// Format a human-readable summary of a [`DeviceMonitorSnapshot`].
pub fn render_monitor_snapshot_text(snap: &DeviceMonitorSnapshot) -> String {
    let rss_badge = if snap.rss_within_monitor_budget {
        "OK <=300 MiB"
    } else {
        "OVER 300 MiB"
    };
    let disk_str = if snap.disk_measured {
        format!(
            "{} MiB free (reserve_ok={})",
            snap.disk_available_mb, snap.disk_reserve_ok
        )
    } else {
        "unmeasured".to_string()
    };
    let net_str = if snap.air_gap {
        "AIR-GAP / OFFLINE (0 outbound packets)".to_string()
    } else {
        match snap.endpoint_reachable {
            Some(true) => "endpoint reachable".to_string(),
            Some(false) => "endpoint unreachable".to_string(),
            None => "no remote endpoint probed".to_string(),
        }
    };
    let badge = if snap.status_badge.is_empty() {
        snap.garden_status.as_str()
    } else {
        snap.status_badge.as_str()
    };
    let thermal_origin = match snap.thermal_telemetry_source {
        ThermalTelemetrySource::HardwareSensorMeasured => "sensor measured",
        ThermalTelemetrySource::DerivedFromCpuMemUnmeasured => {
            "derived from CPU/RAM; thermal sensor unmeasured"
        }
        ThermalTelemetrySource::Unmeasured => "unmeasured",
    };
    let power_str = match snap.on_battery {
        Some(true) => "battery (measured)",
        Some(false) => "ac_power (measured)",
        None => "unmeasured",
    };
    let mut lines = vec![
        format!(
            "Selfware Always-On Device Monitor [tick #{}, state={}, garden={}, readiness={}]",
            snap.tick_index,
            snap.state_machine_id,
            badge,
            snap.readiness_evidence.as_str()
        ),
        format!(
            "  Memory   : selfware={} MiB · combined={} MiB ({}) · avail={} MiB",
            snap.memory.selfware_rss_mb,
            snap.memory.combined_rss_mb,
            rss_badge,
            snap.memory.system_available_mb
        ),
        format!("  Disk     : {disk_str}"),
        format!(
            "  Thermal  : {:?} ({thermal_origin}) · Power={power_str} · CPU={:.1}% · GPU={}",
            snap.thermal_level,
            snap.cpu_usage_pct.unwrap_or(0.0),
            snap.gpu_vendor.as_deref().unwrap_or("none")
        ),
        format!(
            "  Engine   : {} (healthy={}, model={})",
            snap.engine_kind.map(|k| k.as_str()).unwrap_or("none"),
            snap.engine_healthy,
            snap.active_model_id
        ),
        format!(
            "  Network  : {net_str} · fallback={}",
            snap.offline_fallback_state.as_str()
        ),
        format!(
            "  Phi Tick : projects={} verified={} caveated={} in_flight={} blocked={} frozen={}",
            snap.phi_timebox_summary.active_projects,
            snap.phi_timebox_summary.verified_tasks,
            snap.phi_timebox_summary.caveated_tasks,
            snap.phi_timebox_summary.in_flight_tasks,
            snap.phi_timebox_summary.blocked_tasks,
            snap.phi_timebox_summary.non_p0_spawns_frozen
        ),
    ];
    if !snap.alerts.is_empty() {
        lines.push(format!("  Alerts ({}):", snap.alerts.len()));
        for a in snap.alerts.iter().rev().take(5) {
            lines.push(format!(
                "    - [{:?}] {}: {}",
                a.severity, a.title, a.detail
            ));
        }
    }
    lines.join("\n")
}

fn write_monitor_output_line_to<W: std::io::Write>(
    mut writer: W,
    line: &str,
) -> std::io::Result<()> {
    writeln!(writer, "{line}")?;
    writer.flush()
}

fn finish_monitor_io_result(io_err: Option<std::io::Error>) -> Result<()> {
    if let Some(err) = io_err {
        if err.kind() != std::io::ErrorKind::BrokenPipe {
            return Err(
                anyhow::Error::new(err).context("failed writing monitor snapshot to stdout")
            );
        }
    }
    Ok(())
}

/// CLI monitoring loop (`selfware boot --monitor` and `selfware engine monitor`).
pub async fn run_monitor_cli_loop(config: DeviceMonitorConfig) -> Result<()> {
    let mut service = DeviceMonitorService::new(config.clone());
    let mut enforcer = PhiPolicyEnforcer::new(PhiProjectPolicy::default());
    let mut presence = PhiPresence::new(&PhiPolicy::from_env());
    let store_path = config.workspace_dir.join(DEFAULT_PROJECT_STORE_REL_PATH);
    let interval = config.clamped_interval();

    let (shutdown_tx, mut shutdown_rx) = watch::channel(false);
    let reg = ResourceRegistry::global();
    let pid = std::process::id();
    let res_id = reg
        .register(NewResource::new(
            ResourceKind::Server,
            ResourceHandle::Process {
                pid,
                pgid: None,
                start_time: crate::resources::process_start_time(pid),
                managed_id: Some("cli_device_monitor".to_string()),
            },
            "cli device monitor",
        ))
        .ok();
    GLOBAL_MONITOR_ACTIVE.store(true, Ordering::Release);

    let mut ticker = tokio::time::interval(interval);
    ticker.set_missed_tick_behavior(tokio::time::MissedTickBehavior::Skip);

    let mut ticks = 0u64;
    let mut loop_io_err: Option<std::io::Error> = None;
    loop {
        tokio::select! {
            _ = tokio::signal::ctrl_c() => {
                let _ = shutdown_tx.send(true);
                break;
            }
            _ = shutdown_rx.changed() => {
                if *shutdown_rx.borrow() {
                    break;
                }
            }
            _ = ticker.tick() => {
                let mut tracker = load_tracker_best_effort(&store_path);
                let snap = service.sample_once(&mut tracker, &mut enforcer, &mut presence, 0).await;
                let line = if config.json_output {
                    serde_json::to_string(&snap)?
                } else {
                    format!("{}\n", render_monitor_snapshot_text(&snap))
                };
                if let Err(err) = write_monitor_output_line_to(std::io::stdout().lock(), &line) {
                    loop_io_err = Some(err);
                    break;
                }
                ticks += 1;
                if config.max_ticks.is_some_and(|cap| ticks >= cap) {
                    break;
                }
            }
        }
    }

    service.shutdown().await;
    GLOBAL_MONITOR_ACTIVE.store(false, Ordering::Release);
    if let Some(ref rid) = res_id {
        let _ = reg.transition(rid, ResourceEvent::Drain, "cli monitor exited", None);
        let _ = reg.transition(rid, ResourceEvent::Stopped, "cli monitor released", None);
    }
    finish_monitor_io_result(loop_io_err)
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::phi::project_tracker::{ProjectTracker, TaskPriority, TrackedTask};

    #[tokio::test]
    async fn monitor_sample_respects_air_gap_zero_packets_and_phi_timebox_tick() {
        let tmp = tempfile::tempdir().unwrap();
        let cfg = DeviceMonitorConfig {
            interval_secs: 15,
            air_gap: true,
            endpoint_url: Some("http://127.0.0.1:9/v1".to_string()),
            model_id: Some("functiongemma-270m-it".to_string()),
            max_ticks: Some(1),
            json_output: true,
            workspace_dir: tmp.path().to_path_buf(),
            start_local_reflex: false,
        };
        let mut service = DeviceMonitorService::new(cfg);
        let mut tracker = ProjectTracker::new();
        tracker
            .create_project("p1", "Monitor Demo", None, None)
            .unwrap();
        tracker.add_milestone("p1", "m1", "M1", None).unwrap();
        tracker
            .add_task(
                "p1",
                "m1",
                TrackedTask::new("t1", "Check stall", TaskPriority::P0).with_timebox_secs(60),
            )
            .unwrap();
        // Force 50% timebox with 0 edits/tests so PhiPolicyEnforcer emits Steer alert.
        if let Some(t) = tracker.find_task_mut("t1") {
            t.time_ledger.active_compute_secs = 35;
        }

        let mut enforcer = PhiPolicyEnforcer::new(PhiProjectPolicy::default());
        let mut presence = PhiPresence::new(&PhiPolicy::default());
        let snap = service
            .sample_once(&mut tracker, &mut enforcer, &mut presence, 0)
            .await;

        assert!(!snap.simulated);
        assert!(snap.air_gap);
        assert_eq!(snap.outbound_probe_packets, 0);
        assert!(snap.endpoint_reachable.is_none());
        assert_eq!(
            snap.offline_fallback_state,
            OfflineFallbackState::ActiveOfflineFallback
        );
        assert!(snap.phi_timebox_summary.directives_emitted >= 1);
        assert!(snap
            .alerts
            .iter()
            .any(|a| a.title.contains("Phi 50% checkpoint steer")));

        // Verify wire compatibility with crates/selfware-mobile LifecycleSnapshot schema.
        let lifecycle_json = serde_json::to_value(&snap.lifecycle).unwrap();
        assert!(lifecycle_json.get("last_event").is_some());
        assert!(lifecycle_json.get("app_in_foreground").is_some());
        assert!(lifecycle_json.get("kv_cache_warm").is_some());
        assert!(lifecycle_json.get("active_model_loaded").is_some());
    }

    #[tokio::test]
    async fn background_monitor_registers_with_registry_and_stops_cleanly() {
        let tmp = tempfile::tempdir().unwrap();
        let reg = Arc::new(ResourceRegistry::in_memory());
        let cfg = DeviceMonitorConfig {
            interval_secs: 1,
            air_gap: true,
            endpoint_url: None,
            model_id: None,
            max_ticks: Some(2),
            json_output: false,
            workspace_dir: tmp.path().to_path_buf(),
            start_local_reflex: false,
        };
        let handle = spawn_background_monitor_with_registry(cfg, Some(Arc::clone(&reg))).unwrap();
        let rid = handle.resource_id().unwrap().to_string();
        assert!(reg
            .snapshot()
            .resources
            .iter()
            .any(|r| r.id == rid && !r.state.is_released()));

        tokio::time::sleep(Duration::from_millis(80)).await;
        assert!(handle.latest_snapshot().is_some());

        handle.stop().await;
        assert!(reg
            .snapshot()
            .resources
            .iter()
            .any(|r| r.id == rid && r.state.is_released()));
    }

    #[test]
    fn monitor_stdout_broken_pipe_exits_cleanly_while_non_pipe_errors_propagate() {
        struct PipeWriter;
        impl std::io::Write for PipeWriter {
            fn write(&mut self, _buf: &[u8]) -> std::io::Result<usize> {
                Err(std::io::Error::new(
                    std::io::ErrorKind::BrokenPipe,
                    "closed pipe",
                ))
            }
            fn flush(&mut self) -> std::io::Result<()> {
                Ok(())
            }
        }

        struct EnospcFlushWriter;
        impl std::io::Write for EnospcFlushWriter {
            fn write(&mut self, buf: &[u8]) -> std::io::Result<usize> {
                Ok(buf.len())
            }
            fn flush(&mut self) -> std::io::Result<()> {
                Err(std::io::Error::other("ENOSPC"))
            }
        }

        let pipe_err = write_monitor_output_line_to(PipeWriter, "{}").err();
        assert!(pipe_err.is_some());
        assert!(finish_monitor_io_result(pipe_err).is_ok());

        let enospc_err = write_monitor_output_line_to(EnospcFlushWriter, "{}").err();
        assert!(enospc_err.is_some());
        assert!(finish_monitor_io_result(enospc_err).is_err());
    }

    #[tokio::test]
    async fn monitor_renders_unmeasured_without_endpoint_or_engine_and_gates_bloom_on_first_task() {
        // 1. Pure classifier checks across all readiness states
        let (st_unm, gs_unm, ev_unm, badge_unm) =
            classify_monitor_readiness_state(false, false, None, None);
        assert_eq!(st_unm, "H_CONFIG_BOOTSTRAP");
        assert_eq!(gs_unm, GardenStatus::Unmeasured);
        assert_eq!(ev_unm, ReadinessEvidenceLevel::Unmeasured);
        assert_eq!(badge_unm, "UNMEASURED");

        // Endpoint reachable without FirstTaskVerified -> GROW / EndpointVerified, NEVER BLOOM!
        let (st_ep, gs_ep, ev_ep, badge_ep) =
            classify_monitor_readiness_state(false, false, Some(true), None);
        assert_eq!(st_ep, "E_CLOUD_SERVING_READY");
        assert_eq!(gs_ep, GardenStatus::Grow);
        assert_eq!(ev_ep, ReadinessEvidenceLevel::EndpointVerified);
        assert_eq!(badge_ep, "GROW");

        // Only FirstTaskVerified unlocks C_COUPLED_BLOOM_READY / BLOOM
        let (st_bloom, gs_bloom, ev_bloom, badge_bloom) = classify_monitor_readiness_state(
            false,
            true,
            Some(true),
            Some(ReadinessEvidenceLevel::FirstTaskVerified),
        );
        assert_eq!(st_bloom, "C_COUPLED_BLOOM_READY");
        assert_eq!(gs_bloom, GardenStatus::Bloom);
        assert_eq!(ev_bloom, ReadinessEvidenceLevel::FirstTaskVerified);
        assert_eq!(badge_bloom, "BLOOM");

        // 2. Full DeviceMonitorService::sample_once with no endpoint_url and an guaranteed-unbound local port
        let unbound_listener = std::net::TcpListener::bind("127.0.0.1:0").unwrap();
        let closed_port = unbound_listener.local_addr().unwrap().port();
        drop(unbound_listener);

        let tmp = tempfile::tempdir().unwrap();
        let cfg = DeviceMonitorConfig {
            interval_secs: 15,
            air_gap: false,
            endpoint_url: None,
            model_id: None,
            max_ticks: Some(1),
            json_output: true,
            workspace_dir: tmp.path().to_path_buf(),
            start_local_reflex: false,
        };
        let mut service =
            DeviceMonitorService::new(cfg).with_local_port_range(closed_port..=closed_port);
        let mut tracker = ProjectTracker::new();
        let mut enforcer = PhiPolicyEnforcer::new(PhiProjectPolicy::default());
        let mut presence = PhiPresence::new(&PhiPolicy::default());
        let snap = service
            .sample_once(&mut tracker, &mut enforcer, &mut presence, 0)
            .await;

        if !snap.air_gap && !snap.engine_healthy {
            assert_eq!(snap.garden_status, GardenStatus::Unmeasured);
            assert_eq!(snap.readiness_evidence, ReadinessEvidenceLevel::Unmeasured);
            assert_eq!(snap.status_badge, "UNMEASURED");
            assert_ne!(snap.state_machine_id, "C_COUPLED_BLOOM_READY");

            let rendered_text = render_monitor_snapshot_text(&snap);
            assert!(
                rendered_text.contains("garden=UNMEASURED"),
                "{rendered_text}"
            );
            assert!(
                rendered_text.contains("readiness=unmeasured"),
                "{rendered_text}"
            );
            assert!(!rendered_text.contains("BLOOM"), "{rendered_text}");

            let rendered_json = serde_json::to_string(&snap).unwrap();
            assert!(rendered_json.contains("\"garden_status\":\"UNMEASURED\""));
            assert!(rendered_json.contains("\"readiness_evidence\":\"unmeasured\""));
            assert!(rendered_json.contains("\"status_badge\":\"UNMEASURED\""));
        }
    }

    #[test]
    fn monitor_power_and_thermal_parsers_report_honest_measured_vs_unmeasured_telemetry() {
        // 1. Linux thermal zone parser maps millidegrees C accurately and returns None on empty dir.
        let empty = tempfile::tempdir().unwrap();
        assert_eq!(parse_linux_thermal_zone_dir(empty.path()), None);

        let therm_dir = tempfile::tempdir().unwrap();
        let z0 = therm_dir.path().join("thermal_zone0");
        std::fs::create_dir_all(&z0).unwrap();
        std::fs::write(z0.join("temp"), "62000\n").unwrap();
        assert_eq!(
            parse_linux_thermal_zone_dir(therm_dir.path()),
            Some(MobileThermalLevel::Nominal)
        );
        std::fs::write(z0.join("temp"), "84500\n").unwrap();
        assert_eq!(
            parse_linux_thermal_zone_dir(therm_dir.path()),
            Some(MobileThermalLevel::Serious)
        );
        std::fs::write(z0.join("temp"), "93000\n").unwrap();
        assert_eq!(
            parse_linux_thermal_zone_dir(therm_dir.path()),
            Some(MobileThermalLevel::Critical)
        );

        // 2. macOS pmset -g therm parser distinguishes Nominal, Fair, Serious, Critical, and None.
        assert_eq!(
            parse_macos_pmset_therm_output(
                "Note: No thermal warning level has been recorded\nCPU_Speed_Limit = 100\n"
            ),
            Some(MobileThermalLevel::Nominal)
        );
        assert_eq!(
            parse_macos_pmset_therm_output("CPU_Speed_Limit = 70\n"),
            Some(MobileThermalLevel::Serious)
        );
        assert_eq!(
            parse_macos_pmset_therm_output("CPU_Speed_Limit = 40\n"),
            Some(MobileThermalLevel::Critical)
        );
        assert_eq!(parse_macos_pmset_therm_output("unrecognized output"), None);

        // 3. Linux power supply reader reused from schedule::parse_linux_power_supply_dir.
        let psu_dir = tempfile::tempdir().unwrap();
        let bat = psu_dir.path().join("BAT0");
        std::fs::create_dir_all(&bat).unwrap();
        std::fs::write(bat.join("type"), "Battery\n").unwrap();
        std::fs::write(bat.join("status"), "Discharging\n").unwrap();
        assert_eq!(
            crate::schedule::parse_linux_power_supply_dir(psu_dir.path()),
            Ok(false),
            "discharging battery must report AC offline (on_battery = true)"
        );

        // 4. Unmeasured CPU/RAM fallback renders explicit unmeasured provenance instead of pretending sensor data.
        let svc = DeviceMonitorService::new(DeviceMonitorConfig::default());
        let unmeasured_mem = BootMemorySnapshot {
            selfware_rss_mb: 0,
            llama_server_pid: None,
            llama_server_rss_mb: None,
            llama_server_ctx: None,
            combined_rss_mb: 0,
            system_available_mb: 0,
            system_total_mb: 0,
            measured: false,
        };
        let (_, source, sensor_measured) = svc.probe_thermal_telemetry(&unmeasured_mem, None);
        if !sensor_measured {
            assert_eq!(source, ThermalTelemetrySource::Unmeasured);
        }
    }
}
