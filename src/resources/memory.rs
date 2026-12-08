//! Memory resource management

use crate::config::MemoryConfig;
use crate::errors::ResourceError;
use std::sync::atomic::{AtomicU64, Ordering};
use tokio::sync::mpsc;
use tracing::{debug, error, info, warn};

/// Memory manager for system RAM
pub struct MemoryManager {
    config: MemoryConfig,
    action_tx: mpsc::Sender<MemoryAction>,
    allocated: AtomicU64,
}

/// Memory usage statistics
#[derive(Debug, Clone, Default)]
pub struct MemoryUsage {
    pub used: u64,
    pub total: u64,
    pub available: u64,
    pub percent: f32,
}

impl MemoryUsage {
    /// True only when a non-zero total and used/available byte reading was measured.
    pub fn is_measured(&self) -> bool {
        self.total > 0 && (self.used > 0 || self.available > 0)
    }
}

fn clamp_system_memory_bytes(system: &sysinfo::System) -> (u64, u64, u64, bool) {
    let (cg_total, cg_free, cg_rss) = system
        .cgroup_limits()
        .map(|cg| (cg.total_memory, cg.free_memory, cg.rss))
        .unwrap_or((0, 0, 0));
    let (total_mb, avail_mb, measured) = crate::engine::clamp_memory_to_cgroup(
        system.total_memory(),
        system.available_memory(),
        system.used_memory(),
        cg_total,
        cg_free,
        cg_rss,
    );
    if !measured || total_mb == 0 {
        return (0, 0, 0, false);
    }
    let total_bytes = total_mb.saturating_mul(1024 * 1024);
    let avail_bytes = avail_mb.saturating_mul(1024 * 1024).min(total_bytes);
    let used_bytes = total_bytes.saturating_sub(avail_bytes);
    (used_bytes, total_bytes, avail_bytes, true)
}

/// Memory actions for handling pressure
#[derive(Debug, Clone)]
pub enum MemoryAction {
    /// Run garbage collection hints
    RunGC,
    /// Flush caches
    FlushCaches,
    /// Reduce context window
    ReduceContext { target_tokens: usize },
    /// Pause non-critical tasks
    PauseTasks { priority_threshold: u8 },
    /// Offload models to CPU
    OffloadModels,
    /// Emergency: restart component
    EmergencyRestart,
}

impl MemoryManager {
    /// Create a new memory manager
    pub async fn new(config: &MemoryConfig) -> Result<Self, ResourceError> {
        let (action_tx, mut action_rx) = mpsc::channel(10);

        // Start action handler
        tokio::spawn(async move {
            while let Some(action) = action_rx.recv().await {
                match action {
                    MemoryAction::RunGC => {
                        debug!("Running garbage collection hints");
                        // In Rust, we can't force GC, but we can drop references
                    }
                    MemoryAction::FlushCaches => {
                        info!("Flushing caches");
                        // Would flush internal caches
                    }
                    MemoryAction::ReduceContext { target_tokens } => {
                        warn!(target_tokens = target_tokens, "Reducing context window");
                        // Would trigger context compression
                    }
                    MemoryAction::PauseTasks { priority_threshold } => {
                        warn!(priority = ?priority_threshold, "Pausing tasks below priority");
                        // Would pause low-priority tasks
                    }
                    MemoryAction::OffloadModels => {
                        warn!("Offloading models to CPU");
                        // Would offload non-critical models
                    }
                    MemoryAction::EmergencyRestart => {
                        error!("Emergency restart triggered");
                        // Would trigger component restart
                    }
                }
            }
        });

        Ok(Self {
            config: config.clone(),
            action_tx,
            allocated: AtomicU64::new(0),
        })
    }

    /// Get current memory usage (clamped to active Linux cgroup limits; returns
    /// `total == 0` when host/cgroup memory is unmeasured rather than fabricating idle 0%).
    pub async fn get_usage(&self) -> Result<MemoryUsage, ResourceError> {
        use sysinfo::{MemoryRefreshKind, RefreshKind, System};

        let system = System::new_with_specifics(
            RefreshKind::nothing().with_memory(MemoryRefreshKind::everything()),
        );

        let (used, total, available, measured) = clamp_system_memory_bytes(&system);

        Ok(MemoryUsage {
            used,
            total,
            available,
            percent: if measured && total > 0 {
                used as f32 / total as f32
            } else {
                0.0
            },
        })
    }

    /// Monitor memory continuously
    pub async fn monitor(&self) {
        let mut interval = tokio::time::interval(std::time::Duration::from_secs(
            self.config.monitor_interval_seconds,
        ));

        loop {
            interval.tick().await;

            if let Ok(usage) = self.get_usage().await {
                if !usage.is_measured() {
                    continue;
                }
                // Check thresholds
                if usage.percent > self.config.emergency_threshold {
                    warn!(
                        percent = usage.percent,
                        "Memory emergency threshold reached"
                    );
                    self.trigger_emergency_cleanup().await;
                } else if usage.percent > self.config.critical_threshold {
                    warn!(percent = usage.percent, "Memory critical threshold reached");
                    self.trigger_critical_cleanup().await;
                } else if usage.percent > self.config.warning_threshold {
                    debug!(percent = usage.percent, "Memory warning threshold reached");
                    self.trigger_warning_cleanup().await;
                }
            }
        }
    }

    /// Trigger warning-level cleanup
    pub async fn trigger_warning_cleanup(&self) {
        let _ = self.action_tx.send(MemoryAction::FlushCaches).await;
    }

    /// Trigger critical-level cleanup
    pub async fn trigger_critical_cleanup(&self) {
        let _ = self.action_tx.send(MemoryAction::FlushCaches).await;
        let _ = self
            .action_tx
            .send(MemoryAction::ReduceContext {
                target_tokens: 32768,
            })
            .await;
        let _ = self
            .action_tx
            .send(MemoryAction::PauseTasks {
                priority_threshold: 1,
            })
            .await;
    }

    /// Trigger emergency-level cleanup
    pub async fn trigger_emergency_cleanup(&self) {
        let _ = self.action_tx.send(MemoryAction::FlushCaches).await;
        let _ = self
            .action_tx
            .send(MemoryAction::ReduceContext {
                target_tokens: 8192,
            })
            .await;
        let _ = self.action_tx.send(MemoryAction::OffloadModels).await;
        let _ = self
            .action_tx
            .send(MemoryAction::PauseTasks {
                priority_threshold: 2,
            })
            .await;
    }

    /// Compute the maximum allocatable RAM ceiling in bytes using `cache` and a
    /// `probe_total_bytes` callback.
    ///
    /// Caches ONLY positive (`> 0`) readings so a transient `0` measurement
    /// from `sysinfo` is never frozen for the lifetime of the process and never
    /// replaced with a fabricated fallback ceiling; when detection returns `0`,
    /// returns `0` (failing closed) and retries on the next call.
    fn allocation_ceiling_bytes_with_probe(
        &self,
        cache: &AtomicU64,
        probe_total_bytes: impl FnOnce() -> u64,
    ) -> u64 {
        let mut total = cache.load(Ordering::Acquire);
        if total == 0 {
            let detected = probe_total_bytes();
            if detected > 0 {
                match cache.compare_exchange(0, detected, Ordering::AcqRel, Ordering::Acquire) {
                    Ok(_) => total = detected,
                    Err(existing) => total = existing,
                }
            } else {
                return 0;
            }
        }
        if !self.config.emergency_threshold.is_finite() || self.config.emergency_threshold <= 0.0 {
            return 0;
        }
        let ratio = f64::from(self.config.emergency_threshold.min(1.0));
        ((total as f64) * ratio) as u64
    }

    /// Compute the maximum allocatable RAM ceiling in bytes from installed RAM
    /// and `self.config.emergency_threshold`.
    ///
    /// Caches only positive readings in an [`AtomicU64`]: if `sysinfo` reports
    /// `0`, returns `0` (failing closed rather than fabricating a ceiling) and
    /// retries on the next call.
    pub fn allocation_ceiling_bytes(&self) -> u64 {
        static INSTALLED_RAM_BYTES: AtomicU64 = AtomicU64::new(0);
        self.allocation_ceiling_bytes_with_probe(&INSTALLED_RAM_BYTES, || {
            use sysinfo::{MemoryRefreshKind, RefreshKind, System};
            let system = System::new_with_specifics(
                RefreshKind::nothing().with_memory(MemoryRefreshKind::everything()),
            );
            let (_, total_bytes, _, measured) = clamp_system_memory_bytes(&system);
            if measured {
                total_bytes
            } else {
                0
            }
        })
    }

    /// Allocate memory against `ceiling_bytes` using an overflow-checked CAS loop.
    pub fn allocate_with_ceiling(
        &self,
        bytes: u64,
        ceiling_bytes: u64,
    ) -> Result<(), ResourceError> {
        let mut current = self.allocated.load(Ordering::Acquire);
        loop {
            let Some(new_total) = current.checked_add(bytes) else {
                return Err(ResourceError::QuotaExceeded {
                    resource: "system_memory".to_string(),
                    used: u64::MAX,
                    limit: ceiling_bytes,
                });
            };
            if new_total > ceiling_bytes {
                return Err(ResourceError::QuotaExceeded {
                    resource: "system_memory".to_string(),
                    used: new_total,
                    limit: ceiling_bytes,
                });
            }
            match self.allocated.compare_exchange_weak(
                current,
                new_total,
                Ordering::AcqRel,
                Ordering::Acquire,
            ) {
                Ok(_) => {
                    debug!(
                        allocated_bytes = bytes,
                        total_allocated = new_total,
                        "Memory allocated"
                    );
                    return Ok(());
                }
                Err(observed) => current = observed,
            }
        }
    }

    /// Allocate memory up to the configured RAM ceiling.
    ///
    /// Fails closed with [`ResourceError::QuotaExceeded`] when no positive RAM
    /// ceiling is available (e.g. `sysinfo` returned `0` or threshold is `<= 0`).
    pub fn allocate(&self, bytes: u64) -> Result<(), ResourceError> {
        let ceiling = self.allocation_ceiling_bytes();
        if ceiling == 0 {
            return Err(ResourceError::QuotaExceeded {
                resource: "system_memory".to_string(),
                used: self.allocated.load(Ordering::Acquire).saturating_add(bytes),
                limit: 0,
            });
        }
        self.allocate_with_ceiling(bytes, ceiling)
    }

    /// Free allocated memory using saturating CAS subtraction so the counter
    /// never wraps below zero.
    pub fn free(&self, bytes: u64) {
        let mut current = self.allocated.load(Ordering::Acquire);
        loop {
            let next = current.saturating_sub(bytes);
            match self.allocated.compare_exchange_weak(
                current,
                next,
                Ordering::AcqRel,
                Ordering::Acquire,
            ) {
                Ok(_) => break,
                Err(observed) => current = observed,
            }
        }
        debug!(freed_bytes = bytes, "Memory freed");
    }

    /// Get allocated memory
    pub fn get_allocated(&self) -> u64 {
        self.allocated.load(Ordering::Acquire)
    }

    /// Estimate memory for operation
    pub fn estimate_for_tokens(&self, tokens: usize, bytes_per_token: usize) -> u64 {
        (tokens as u64).saturating_mul(bytes_per_token as u64)
    }
}

#[cfg(test)]
#[path = "../../tests/unit/resource/memory/memory_test.rs"]
mod tests;

#[cfg(test)]
mod slice6_tests {
    use super::*;

    #[test]
    fn allocate_enforces_ceiling_rejects_overflow_and_free_saturates() {
        let (action_tx, _action_rx) = mpsc::channel(8);
        let mm = MemoryManager {
            config: MemoryConfig::default(),
            action_tx,
            allocated: AtomicU64::new(0),
        };

        mm.allocate_with_ceiling(600, 1_000).unwrap();
        assert_eq!(mm.get_allocated(), 600);

        let over = mm
            .allocate_with_ceiling(401, 1_000)
            .expect_err("exceeding configured ceiling must return QuotaExceeded");
        assert!(matches!(over, ResourceError::QuotaExceeded { .. }));
        assert_eq!(mm.get_allocated(), 600);

        let overflow = mm
            .allocate(u64::MAX)
            .expect_err("u64::MAX allocation must reject overflow instead of wrapping");
        assert!(matches!(overflow, ResourceError::QuotaExceeded { .. }));
        assert_eq!(mm.get_allocated(), 600);

        // Over-freeing must saturate at zero instead of wrapping around u64::MAX.
        mm.free(999_999);
        assert_eq!(mm.get_allocated(), 0);
    }

    #[test]
    fn allocation_ceiling_never_caches_zero_reading_or_fabricates_8gib() {
        let (action_tx, _action_rx) = mpsc::channel(8);
        let mm = MemoryManager {
            config: MemoryConfig::default(),
            action_tx,
            allocated: AtomicU64::new(0),
        };
        let cache = AtomicU64::new(0);

        // Zero sysinfo reading must fail closed (0 ceiling) and NOT populate cache.
        let ceiling_zero = mm.allocation_ceiling_bytes_with_probe(&cache, || 0);
        assert_eq!(
            ceiling_zero, 0,
            "zero sysinfo reading must fail closed instead of fabricating an 8 GiB ceiling"
        );
        assert_eq!(
            cache.load(Ordering::Acquire),
            0,
            "zero reading must not be cached"
        );
        let err = mm
            .allocate_with_ceiling(1, ceiling_zero)
            .expect_err("non-zero allocation against zero ceiling must return QuotaExceeded");
        assert!(matches!(err, ResourceError::QuotaExceeded { limit: 0, .. }));

        // Subsequent call retries detection and caches the first positive reading.
        let total = 16 * 1024 * 1024 * 1024u64;
        let ceiling_positive = mm.allocation_ceiling_bytes_with_probe(&cache, || total);
        let expected = ((total as f64) * f64::from(mm.config.emergency_threshold.min(1.0))) as u64;
        assert_eq!(ceiling_positive, expected);
        assert_eq!(cache.load(Ordering::Acquire), total);

        // Once a positive reading is cached, subsequent calls reuse it without re-probing.
        let ceiling_cached = mm.allocation_ceiling_bytes_with_probe(&cache, || {
            panic!("positive cached RAM reading should be reused without re-probing")
        });
        assert_eq!(ceiling_cached, expected);
    }
}
