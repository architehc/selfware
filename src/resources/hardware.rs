//! Resource management for CPU, GPU, memory, and disk

use crate::config::ResourcesConfig;
use crate::errors::{ResourceError, SelfwareError};
use serde::{Deserialize, Serialize};
use std::sync::Arc;
use std::time::Duration;
use tokio::sync::RwLock;
use tracing::{debug, info, warn};

pub use super::disk::{self, DiskManager};
pub use super::gpu::{self, GpuManager};
pub use super::memory::{self, MemoryManager};
pub use super::quotas::{self, AdaptiveQuotas};

/// Resource manager for coordinating all resource types
pub struct ResourceManager {
    config: ResourcesConfig,
    gpu: Arc<GpuManager>,
    memory: Arc<MemoryManager>,
    disk: Arc<DiskManager>,
    quotas: Arc<RwLock<AdaptiveQuotas>>,
    usage: Arc<RwLock<ResourceUsage>>,
    shared_pressure: Arc<std::sync::RwLock<ResourcePressure>>,
}

/// Current resource usage
#[derive(Debug, Clone, Default, Serialize, Deserialize)]
#[serde(default)]
pub struct ResourceUsage {
    pub cpu_percent: f32,
    pub memory_used_bytes: u64,
    pub memory_total_bytes: u64,
    pub gpu_memory_used_bytes: u64,
    pub gpu_memory_total_bytes: u64,
    /// `true` ONLY when the GPU probe positively classified the host as having
    /// no discrete/NVML GPU (e.g. Apple Silicon unified memory covered by host
    /// RAM, or positively probed 0 discrete GPUs). `false` on `Default` or on
    /// failed/unrun GPU probes where `gpu_memory_total_bytes == 0`.
    #[serde(default)]
    pub gpu_absent: bool,
    pub gpu_utilization: f32,
    pub gpu_temperature: u32,
    pub disk_used_bytes: u64,
    pub disk_total_bytes: u64,
}

/// Resource pressure levels
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum ResourcePressure {
    /// No subsystem total (RAM, GPU VRAM, or disk) has been measured yet.
    Unknown,
    None,
    Low,
    Medium,
    High,
    Critical,
}

impl ResourcePressure {
    /// Check if pressure is critical
    pub fn is_critical(&self) -> bool {
        matches!(self, Self::Critical)
    }

    /// Check if pressure was actually measured (not [`Self::Unknown`]).
    pub fn is_measured(&self) -> bool {
        !matches!(self, Self::Unknown)
    }

    /// Check if pressure requires action
    pub fn requires_action(&self) -> bool {
        matches!(self, Self::Medium | Self::High | Self::Critical)
    }
}

static GLOBAL_RESOURCE_PRESSURE: std::sync::OnceLock<Arc<std::sync::RwLock<ResourcePressure>>> =
    std::sync::OnceLock::new();

/// Process-wide shared resource pressure handle updated by `ResourceManager::monitor_loop`.
///
/// Starts at [`ResourcePressure::Unknown`] (`is_measured() == false`) so subscribers
/// never observe false calm before `monitor_loop` records a live probe.
pub fn global_resource_pressure() -> Arc<std::sync::RwLock<ResourcePressure>> {
    Arc::clone(
        GLOBAL_RESOURCE_PRESSURE
            .get_or_init(|| Arc::new(std::sync::RwLock::new(ResourcePressure::Unknown))),
    )
}

impl ResourceManager {
    /// Create a new resource manager
    pub async fn new(config: &ResourcesConfig) -> Result<Self, SelfwareError> {
        let gpu = Arc::new(GpuManager::new(&config.gpu).await?);
        let memory = Arc::new(MemoryManager::new(&config.memory).await?);
        let disk = Arc::new(DiskManager::new(&config.disk).await?);

        let quotas = Arc::new(RwLock::new(AdaptiveQuotas::new(config.quotas.clone())));
        let usage = Arc::new(RwLock::new(ResourceUsage::default()));
        let shared_pressure = global_resource_pressure();

        Ok(Self {
            config: config.clone(),
            gpu,
            memory,
            disk,
            quotas,
            usage,
            shared_pressure,
        })
    }

    /// Start resource monitoring loop.
    ///
    /// The loop ticks every 5 seconds and can be cleanly shut down via the
    /// `shutdown` watch receiver.
    pub async fn monitor_loop(&self, mut shutdown: tokio::sync::watch::Receiver<bool>) {
        let mut interval = tokio::time::interval(Duration::from_secs(5));
        /// Disk maintenance cadence: every 720 ticks (1 hour at 5s).
        const MAINTENANCE_EVERY_TICKS: u64 = 720;
        let mut ticks = 0u64;

        if *shutdown.borrow() || shutdown.has_changed().is_err() {
            return;
        }

        loop {
            tokio::select! {
                biased;
                changed = shutdown.changed() => {
                    // `Err` means EVERY sender was dropped — the normal
                    // process-exit path drops the shutdown handle without
                    // ever sending `true`. Treat it as shutdown: previously
                    // only the *value* was checked, so `changed()` re-resolved
                    // instantly forever and the loop busy-spun full
                    // `System::new_all()` /proc scans (~0.7s each) on every
                    // command exit until tokio coop forced a yield.
                    if changed.is_err() || *shutdown.borrow() {
                        info!("Resource monitor loop shutting down");
                        return;
                    }
                }
                _ = interval.tick() => {}
            }

            // Update resource usage
            self.update_usage().await;

            // Check resource pressure
            let pressure = self.get_resource_pressure().await;

            // Publish to shared handle so other subsystems (e.g. Swarm) can read it.
            *self
                .shared_pressure
                .write()
                .unwrap_or_else(|e| e.into_inner()) = pressure;

            if pressure.requires_action() {
                warn!(pressure = ?pressure, "Resource pressure detected");
                self.handle_pressure(pressure).await;
            }

            // Update adaptive quotas
            {
                let quotas = self.quotas.write().await;
                quotas.adjust_for_pressure(pressure).await;
            }

            // Periodic disk maintenance (hourly): cleanup old logs, compress
            // old checkpoints, remove orphans. Best-effort — failures are
            // logged, never fatal to the monitor loop.
            ticks += 1;
            if ticks.is_multiple_of(MAINTENANCE_EVERY_TICKS) {
                if let Err(error) = self.disk.perform_maintenance().await {
                    warn!(error = %error, "disk maintenance failed");
                }
            }
        }
    }

    /// Update current resource usage
    async fn update_usage(&self) {
        let mut usage = self.usage.write().await;

        // Get GPU usage (only overwrite GPU metrics when NVML actually measured a device,
        // or mark `gpu_absent = true` only when the probe positively confirmed no discrete GPU)
        if self.gpu.has_nvml() {
            if let Ok(gpu_usage) = self.gpu.get_usage().await {
                if gpu_usage.is_measured() || gpu_usage.temperature > 0 {
                    usage.gpu_memory_used_bytes = gpu_usage.memory_used;
                    usage.gpu_memory_total_bytes = gpu_usage.memory_total;
                    usage.gpu_absent = false;
                    usage.gpu_utilization = gpu_usage.utilization;
                    usage.gpu_temperature = gpu_usage.temperature;
                } else {
                    usage.gpu_absent = self.gpu.is_discrete_gpu_confirmed_absent();
                }
            }
        } else {
            usage.gpu_absent = self.gpu.is_discrete_gpu_confirmed_absent();
        }

        // Get memory usage
        if let Ok(mem_usage) = self.memory.get_usage().await {
            usage.memory_used_bytes = mem_usage.used;
            usage.memory_total_bytes = mem_usage.total;
        }

        // Get disk usage
        if let Ok(disk_usage) = self.disk.get_usage().await {
            usage.disk_used_bytes = disk_usage.used;
            usage.disk_total_bytes = disk_usage.total;
        }
    }

    /// Get current resource pressure (`ResourcePressure::Unknown` when no subsystem
    /// total has been measured, while still evaluating measured subsystems when
    /// optional NVML is absent).
    pub async fn get_resource_pressure(&self) -> ResourcePressure {
        let usage = self.usage.read().await;

        let memory_ratio = (usage.memory_total_bytes > 0)
            .then(|| usage.memory_used_bytes as f32 / usage.memory_total_bytes as f32);
        let gpu_memory_ratio = (usage.gpu_memory_total_bytes > 0)
            .then(|| usage.gpu_memory_used_bytes as f32 / usage.gpu_memory_total_bytes as f32);
        let disk_ratio = (usage.disk_total_bytes > 0)
            .then(|| usage.disk_used_bytes as f32 / usage.disk_total_bytes as f32);
        let gpu_overheating = self.config.gpu.temperature_threshold > 0
            && usage.gpu_temperature > self.config.gpu.temperature_threshold;

        if memory_ratio.is_none()
            && gpu_memory_ratio.is_none()
            && disk_ratio.is_none()
            && !gpu_overheating
        {
            return ResourcePressure::Unknown;
        }

        let max_ratio = [memory_ratio, gpu_memory_ratio]
            .into_iter()
            .flatten()
            .fold(None::<f32>, |acc, r| Some(acc.map_or(r, |a| a.max(r))));
        let disk_exceeded = self.config.disk.max_usage_percent > 0.0
            && disk_ratio.is_some_and(|r| r > self.config.disk.max_usage_percent);

        if max_ratio.is_some_and(|r| r > self.config.memory.emergency_threshold) {
            ResourcePressure::Critical
        } else if max_ratio.is_some_and(|r| r > self.config.memory.critical_threshold)
            || gpu_overheating
            || disk_exceeded
        {
            ResourcePressure::High
        } else if max_ratio.is_some_and(|r| r > self.config.memory.warning_threshold) {
            ResourcePressure::Medium
        } else if memory_ratio.is_none()
            || disk_ratio.is_none()
            || (gpu_memory_ratio.is_none() && !usage.gpu_absent)
        {
            ResourcePressure::Unknown
        } else if max_ratio.is_some_and(|r| r > 0.5) {
            ResourcePressure::Low
        } else {
            ResourcePressure::None
        }
    }

    #[cfg(test)]
    pub(crate) async fn set_usage_for_test(&self, usage: ResourceUsage) {
        *self.usage.write().await = usage;
    }

    /// Handle resource pressure
    async fn handle_pressure(&self, pressure: ResourcePressure) {
        match pressure {
            ResourcePressure::Critical => {
                // Emergency measures
                self.memory.trigger_emergency_cleanup().await;
                self.gpu.throttle_compute(0.5).await;
            }
            ResourcePressure::High => {
                // Aggressive cleanup
                self.memory.trigger_critical_cleanup().await;
                self.gpu.reduce_batch_size().await;
            }
            ResourcePressure::Medium => {
                // Moderate cleanup
                self.memory.trigger_warning_cleanup().await;
            }
            _ => {}
        }
    }

    /// Get a shared handle to the current resource pressure, suitable for
    /// passing to other subsystems (e.g. `Swarm::set_resource_pressure`).
    pub fn shared_pressure(&self) -> Arc<std::sync::RwLock<ResourcePressure>> {
        Arc::clone(&self.shared_pressure)
    }

    /// Get current resource usage
    pub async fn get_usage(&self) -> ResourceUsage {
        self.usage.read().await.clone()
    }

    /// Check if operation is within quotas
    pub async fn check_quotas(&self, required: &ResourceRequest) -> Result<(), ResourceError> {
        let quotas = self.quotas.read().await;
        quotas.check(required).await
    }

    /// Reserve resources for an operation, atomically accounting the reserved
    /// amounts until [`ResourceReservation::release`] or drop.
    pub async fn reserve(
        &self,
        request: ResourceRequest,
    ) -> Result<ResourceReservation, ResourceError> {
        let ledger = {
            let quotas = self.quotas.read().await;
            quotas.try_acquire(&request).await?
        };
        let reserved_at = register_active_reservation(ledger, request.clone());

        Ok(ResourceReservation {
            request,
            reserved_at,
        })
    }

    /// Inspect currently reserved totals on this manager's [`AdaptiveQuotas`].
    pub async fn reserved_quotas(&self) -> quotas::ReservedQuotaUsage {
        self.quotas.read().await.reserved_usage()
    }
}

struct ActiveReservationEntry {
    ledger: Arc<quotas::QuotaLedger>,
    request: ResourceRequest,
    refs: std::sync::atomic::AtomicUsize,
    released: std::sync::atomic::AtomicBool,
}

impl ActiveReservationEntry {
    fn release_once(&self) {
        if self
            .released
            .compare_exchange(
                false,
                true,
                std::sync::atomic::Ordering::AcqRel,
                std::sync::atomic::Ordering::Acquire,
            )
            .is_ok()
        {
            self.ledger.release(&self.request);
        }
    }
}

fn reservation_table() -> &'static std::sync::Mutex<(
    Option<std::time::Instant>,
    std::collections::HashMap<std::time::Instant, Arc<ActiveReservationEntry>>,
)> {
    static TABLE: std::sync::OnceLock<
        std::sync::Mutex<(
            Option<std::time::Instant>,
            std::collections::HashMap<std::time::Instant, Arc<ActiveReservationEntry>>,
        )>,
    > = std::sync::OnceLock::new();
    TABLE.get_or_init(|| std::sync::Mutex::new((None, std::collections::HashMap::new())))
}

fn register_active_reservation(
    ledger: Arc<quotas::QuotaLedger>,
    request: ResourceRequest,
) -> std::time::Instant {
    let mut guard = reservation_table()
        .lock()
        .unwrap_or_else(|e| e.into_inner());
    let now = std::time::Instant::now();
    let stamp = match guard.0 {
        Some(prev) if now <= prev => prev + Duration::from_nanos(1),
        _ => now,
    };
    guard.0 = Some(stamp);
    guard.1.insert(
        stamp,
        Arc::new(ActiveReservationEntry {
            ledger,
            request,
            refs: std::sync::atomic::AtomicUsize::new(1),
            released: std::sync::atomic::AtomicBool::new(false),
        }),
    );
    stamp
}

/// Resource request
#[derive(Debug, Clone)]
pub struct ResourceRequest {
    pub gpu_memory_bytes: u64,
    pub system_memory_bytes: u64,
    pub disk_bytes: u64,
    pub duration_estimate: Duration,
}

/// Resource reservation
#[derive(Debug)]
pub struct ResourceReservation {
    pub request: ResourceRequest,
    reserved_at: std::time::Instant,
}

impl Clone for ResourceReservation {
    fn clone(&self) -> Self {
        if let Some(entry) = reservation_table()
            .lock()
            .unwrap_or_else(|e| e.into_inner())
            .1
            .get(&self.reserved_at)
        {
            entry.refs.fetch_add(1, std::sync::atomic::Ordering::AcqRel);
        }
        Self {
            request: self.request.clone(),
            reserved_at: self.reserved_at,
        }
    }
}

impl Drop for ResourceReservation {
    fn drop(&mut self) {
        let to_release = {
            let mut guard = reservation_table()
                .lock()
                .unwrap_or_else(|e| e.into_inner());
            let should_remove = guard.1.get(&self.reserved_at).is_some_and(|entry| {
                entry.refs.fetch_sub(1, std::sync::atomic::Ordering::AcqRel) <= 1
            });
            if should_remove {
                guard.1.remove(&self.reserved_at)
            } else {
                None
            }
        };
        if let Some(entry) = to_release {
            entry.release_once();
        }
    }
}

impl ResourceReservation {
    /// Timestamp when this reservation was registered (read-only so callers
    /// cannot mutate the ledger map key).
    pub fn reserved_at(&self) -> std::time::Instant {
        self.reserved_at
    }

    /// Release this reservation handle. Decrements the handle reference count
    /// and rolls back reserved quota accounting only when the final live copy
    /// of the reservation is released or dropped.
    pub fn release(self) {
        drop(self);
        debug!("Resource reservation released");
    }
}

#[cfg(test)]
#[path = "../../tests/unit/resource/mod_test.rs"]
mod tests;

#[cfg(test)]
mod slice6_tests {
    use super::*;

    #[tokio::test]
    async fn reserve_accounts_cumulative_usage_and_release_or_drop_rolls_back() {
        let mut config = ResourcesConfig::default();
        config.quotas.max_gpu_memory_per_model = 1_000;
        config.quotas.max_concurrent_requests = 2;
        config.quotas.max_queued_tasks = 2;
        config.quotas.max_context_tokens = 100; // 10_000 system_memory_bytes
        config.quotas.max_checkpoint_size = 500;

        let manager = ResourceManager::new(&config).await.unwrap();
        let req = ResourceRequest {
            gpu_memory_bytes: 500,
            system_memory_bytes: 4_000,
            disk_bytes: 200,
            duration_estimate: Duration::from_secs(1),
        };

        let r1 = manager.reserve(req.clone()).await.unwrap();
        let r2 = manager.reserve(req.clone()).await.unwrap();
        let reserved = manager.reserved_quotas().await;
        assert_eq!(reserved.gpu_memory_bytes, 1_000);
        assert_eq!(reserved.system_memory_bytes, 8_000);
        assert_eq!(reserved.disk_bytes, 400);
        assert_eq!(reserved.concurrent_requests, 2);
        assert_eq!(reserved.queued_tasks, 2);

        // Third reservation must fail because both GPU memory and concurrency are saturated.
        assert!(manager.reserve(req.clone()).await.is_err());

        // Explicit release decrements once; dropping r2 decrements the second slot.
        r1.release();
        assert_eq!(manager.reserved_quotas().await.concurrent_requests, 1);
        assert_eq!(manager.reserved_quotas().await.gpu_memory_bytes, 500);

        drop(r2);
        assert_eq!(
            manager.reserved_quotas().await,
            quotas::ReservedQuotaUsage::default()
        );

        // Capacity is restored after release/drop.
        let r3 = manager.reserve(req).await.unwrap();
        r3.release();
        assert_eq!(
            manager.reserved_quotas().await,
            quotas::ReservedQuotaUsage::default()
        );
    }

    #[tokio::test]
    async fn cloned_reservation_stays_reserved_until_final_handle_releases_or_drops() {
        let mut config = ResourcesConfig::default();
        config.quotas.max_gpu_memory_per_model = 1_000;
        config.quotas.max_concurrent_requests = 1;
        config.quotas.max_queued_tasks = 1;
        config.quotas.max_context_tokens = 100;
        config.quotas.max_checkpoint_size = 500;

        let manager = ResourceManager::new(&config).await.unwrap();
        let req = ResourceRequest {
            gpu_memory_bytes: 800,
            system_memory_bytes: 4_000,
            disk_bytes: 200,
            duration_estimate: Duration::from_secs(1),
        };

        let r1 = manager.reserve(req.clone()).await.unwrap();
        let r2 = r1.clone();
        let r3 = r2.clone();
        assert_eq!(r1.reserved_at(), r2.reserved_at());

        // Releasing one clone must NOT free the ledger while other copies remain live.
        r1.release();
        assert_eq!(manager.reserved_quotas().await.gpu_memory_bytes, 800);
        assert_eq!(manager.reserved_quotas().await.concurrent_requests, 1);
        assert!(
            manager.reserve(req.clone()).await.is_err(),
            "capacity must remain exhausted while cloned handles exist"
        );

        // Dropping a second clone must ALSO keep the ledger reserved until r3 goes away.
        drop(r2);
        assert_eq!(manager.reserved_quotas().await.gpu_memory_bytes, 800);
        assert_eq!(manager.reserved_quotas().await.concurrent_requests, 1);
        assert!(manager.reserve(req.clone()).await.is_err());

        // Releasing the final clone frees the ledger and restores capacity.
        r3.release();
        assert_eq!(
            manager.reserved_quotas().await,
            quotas::ReservedQuotaUsage::default()
        );
        let r4 = manager.reserve(req.clone()).await.unwrap();
        drop(r4);
        assert_eq!(
            manager.reserved_quotas().await,
            quotas::ReservedQuotaUsage::default()
        );

        // Verify double release / clone release + drop NEVER decrements a sibling's ledger bytes
        // (proving single-credit release without relying on saturation at zero).
        let mut multi_cfg = ResourcesConfig::default();
        multi_cfg.quotas.max_gpu_memory_per_model = 2_000;
        multi_cfg.quotas.max_concurrent_requests = 4;
        multi_cfg.quotas.max_queued_tasks = 4;
        multi_cfg.quotas.max_context_tokens = 200;
        multi_cfg.quotas.max_checkpoint_size = 2_000;
        let multi_mgr = ResourceManager::new(&multi_cfg).await.unwrap();
        let baseline = multi_mgr
            .reserve(ResourceRequest {
                gpu_memory_bytes: 500,
                system_memory_bytes: 1_000,
                disk_bytes: 100,
                duration_estimate: Duration::from_secs(1),
            })
            .await
            .unwrap();
        let shared = multi_mgr.reserve(req).await.unwrap();
        let shared_clone = shared.clone();
        assert_eq!(multi_mgr.reserved_quotas().await.gpu_memory_bytes, 1_300);

        shared.release();
        assert_eq!(
            multi_mgr.reserved_quotas().await.gpu_memory_bytes,
            1_300,
            "releasing first clone must not credit ledger while second clone lives"
        );
        shared_clone.release();
        assert_eq!(
            multi_mgr.reserved_quotas().await.gpu_memory_bytes,
            500,
            "releasing final clone must credit ledger once and leave baseline intact"
        );
        baseline.release();
        assert_eq!(
            multi_mgr.reserved_quotas().await,
            quotas::ReservedQuotaUsage::default()
        );
    }
}
