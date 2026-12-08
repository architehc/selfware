//! Resource quotas and adaptive limits

use super::ResourceRequest;
use crate::config::ResourceQuotas;
use crate::errors::ResourceError;
use crate::resource::ResourcePressure;
use std::sync::atomic::{AtomicU64, AtomicUsize, Ordering};
use std::sync::Arc;
use tokio::sync::RwLock;

fn cas_add_u64(
    counter: &AtomicU64,
    delta: u64,
    limit: u64,
    resource: &'static str,
) -> Result<(), ResourceError> {
    let mut current = counter.load(Ordering::Acquire);
    loop {
        let Some(new_total) = current.checked_add(delta) else {
            return Err(ResourceError::QuotaExceeded {
                resource: resource.to_string(),
                used: u64::MAX,
                limit,
            });
        };
        if new_total > limit {
            return Err(ResourceError::QuotaExceeded {
                resource: resource.to_string(),
                used: new_total,
                limit,
            });
        }
        match counter.compare_exchange_weak(current, new_total, Ordering::AcqRel, Ordering::Acquire)
        {
            Ok(_) => return Ok(()),
            Err(observed) => current = observed,
        }
    }
}

fn cas_sub_saturating_u64(counter: &AtomicU64, delta: u64) {
    let mut current = counter.load(Ordering::Acquire);
    loop {
        let next = current.saturating_sub(delta);
        match counter.compare_exchange_weak(current, next, Ordering::AcqRel, Ordering::Acquire) {
            Ok(_) => return,
            Err(observed) => current = observed,
        }
    }
}

fn cas_add_usize(
    counter: &AtomicUsize,
    delta: usize,
    limit: usize,
    resource: &'static str,
) -> Result<(), ResourceError> {
    let mut current = counter.load(Ordering::Acquire);
    loop {
        let Some(new_total) = current.checked_add(delta) else {
            return Err(ResourceError::QuotaExceeded {
                resource: resource.to_string(),
                used: u64::MAX,
                limit: limit as u64,
            });
        };
        if new_total > limit {
            return Err(ResourceError::QuotaExceeded {
                resource: resource.to_string(),
                used: new_total as u64,
                limit: limit as u64,
            });
        }
        match counter.compare_exchange_weak(current, new_total, Ordering::AcqRel, Ordering::Acquire)
        {
            Ok(_) => return Ok(()),
            Err(observed) => current = observed,
        }
    }
}

fn cas_sub_saturating_usize(counter: &AtomicUsize, delta: usize) {
    let mut current = counter.load(Ordering::Acquire);
    loop {
        let next = current.saturating_sub(delta);
        match counter.compare_exchange_weak(current, next, Ordering::AcqRel, Ordering::Acquire) {
            Ok(_) => return,
            Err(observed) => current = observed,
        }
    }
}

/// Atomic reservation counters shared between [`AdaptiveQuotas`] and active
/// [`super::ResourceReservation`] handles.
#[derive(Debug, Default)]
pub(crate) struct QuotaLedger {
    gpu_memory_bytes: AtomicU64,
    system_memory_bytes: AtomicU64,
    disk_bytes: AtomicU64,
    concurrent_requests: AtomicUsize,
    queued_tasks: AtomicUsize,
}

impl QuotaLedger {
    pub(crate) fn release(&self, request: &ResourceRequest) {
        cas_sub_saturating_u64(&self.gpu_memory_bytes, request.gpu_memory_bytes);
        cas_sub_saturating_u64(&self.system_memory_bytes, request.system_memory_bytes);
        cas_sub_saturating_u64(&self.disk_bytes, request.disk_bytes);
        cas_sub_saturating_usize(&self.concurrent_requests, 1);
        cas_sub_saturating_usize(&self.queued_tasks, 1);
    }
}

/// Snapshot of currently reserved totals inside [`AdaptiveQuotas`].
#[derive(Debug, Clone, Copy, PartialEq, Eq, Default)]
pub struct ReservedQuotaUsage {
    pub gpu_memory_bytes: u64,
    pub system_memory_bytes: u64,
    pub disk_bytes: u64,
    pub concurrent_requests: usize,
    pub queued_tasks: usize,
}

/// Adaptive quotas that adjust based on system pressure
pub struct AdaptiveQuotas {
    base: ResourceQuotas,
    current: RwLock<ResourceQuotas>,
    ledger: Arc<QuotaLedger>,
}

impl AdaptiveQuotas {
    /// Create new adaptive quotas
    pub fn new(base: ResourceQuotas) -> Self {
        Self {
            base: base.clone(),
            current: RwLock::new(base),
            ledger: Arc::new(QuotaLedger::default()),
        }
    }

    /// Compute quotas for `pressure` monotonically from `base`.
    ///
    /// Every level (`None -> Low -> Medium -> High -> Critical`) takes `.min(...)`
    /// with the previous level so a worse pressure level can NEVER raise any cap
    /// above a milder level, and easing pressure always recomputes cleanly from
    /// `base` without retaining stale `Critical` caps.
    fn compute_for_pressure(base: &ResourceQuotas, pressure: ResourcePressure) -> ResourceQuotas {
        let mut next = base.clone();
        if matches!(pressure, ResourcePressure::None | ResourcePressure::Unknown) {
            return next;
        }

        // Low
        next.max_concurrent_requests = next
            .max_concurrent_requests
            .min(base.max_concurrent_requests.saturating_sub(1));
        if matches!(pressure, ResourcePressure::Low) {
            return next;
        }

        // Medium
        next.max_concurrent_requests = next
            .max_concurrent_requests
            .min(base.max_concurrent_requests / 2);
        next.max_context_tokens = next.max_context_tokens.min(base.max_context_tokens / 2);
        if matches!(pressure, ResourcePressure::Medium) {
            return next;
        }

        // High
        next.max_concurrent_requests = next.max_concurrent_requests.min(1);
        next.max_context_tokens = next.max_context_tokens.min(base.max_context_tokens / 4);
        next.max_queued_tasks = next.max_queued_tasks.min(base.max_queued_tasks / 2);
        if matches!(pressure, ResourcePressure::High) {
            return next;
        }

        // Critical
        next.max_concurrent_requests = next.max_concurrent_requests.min(1);
        next.max_context_tokens = next.max_context_tokens.min(8192);
        next.max_queued_tasks = next.max_queued_tasks.min(10);
        next.max_gpu_memory_per_model = next
            .max_gpu_memory_per_model
            .min(base.max_gpu_memory_per_model / 2);
        next
    }

    /// Adjust quotas based on resource pressure.
    ///
    /// Every field is recomputed monotonically from `self.base` on every tick so
    /// tighter pressure never raises any cap above a milder level and easing
    /// pressure never retains stale `Critical` caps.
    pub async fn adjust_for_pressure(&self, pressure: ResourcePressure) {
        if matches!(pressure, ResourcePressure::Unknown) {
            return;
        }
        let mut current = self.current.write().await;
        *current = Self::compute_for_pressure(&self.base, pressure);
    }

    /// Check if a resource request fits within current quotas (accounting for
    /// already-reserved resources).
    pub async fn check(&self, request: &ResourceRequest) -> Result<(), ResourceError> {
        let quotas = self.current.read().await;
        let in_use = self.reserved_usage();

        let used_gpu = in_use
            .gpu_memory_bytes
            .checked_add(request.gpu_memory_bytes)
            .ok_or_else(|| ResourceError::QuotaExceeded {
                resource: "gpu_memory_per_model".to_string(),
                used: u64::MAX,
                limit: quotas.max_gpu_memory_per_model,
            })?;
        if used_gpu > quotas.max_gpu_memory_per_model {
            return Err(ResourceError::QuotaExceeded {
                resource: "gpu_memory_per_model".to_string(),
                used: used_gpu,
                limit: quotas.max_gpu_memory_per_model,
            });
        }

        let sys_limit = (quotas.max_context_tokens as u64).saturating_mul(100);
        let used_sys = in_use
            .system_memory_bytes
            .checked_add(request.system_memory_bytes)
            .ok_or_else(|| ResourceError::QuotaExceeded {
                resource: "system_memory".to_string(),
                used: u64::MAX,
                limit: sys_limit,
            })?;
        if used_sys > sys_limit {
            return Err(ResourceError::QuotaExceeded {
                resource: "system_memory".to_string(),
                used: used_sys,
                limit: sys_limit,
            });
        }

        let used_disk = in_use
            .disk_bytes
            .checked_add(request.disk_bytes)
            .ok_or_else(|| ResourceError::QuotaExceeded {
                resource: "disk_bytes".to_string(),
                used: u64::MAX,
                limit: quotas.max_checkpoint_size,
            })?;
        if used_disk > quotas.max_checkpoint_size {
            return Err(ResourceError::QuotaExceeded {
                resource: "disk_bytes".to_string(),
                used: used_disk,
                limit: quotas.max_checkpoint_size,
            });
        }

        let used_conc = in_use.concurrent_requests.saturating_add(1);
        if used_conc > quotas.max_concurrent_requests {
            return Err(ResourceError::QuotaExceeded {
                resource: "concurrent_requests".to_string(),
                used: used_conc as u64,
                limit: quotas.max_concurrent_requests as u64,
            });
        }

        let used_queued = in_use.queued_tasks.saturating_add(1);
        if used_queued > quotas.max_queued_tasks {
            return Err(ResourceError::QuotaExceeded {
                resource: "queued_tasks".to_string(),
                used: used_queued as u64,
                limit: quotas.max_queued_tasks as u64,
            });
        }

        Ok(())
    }

    /// Atomically admit and record a reservation against current quotas.
    pub(crate) async fn try_acquire(
        &self,
        request: &ResourceRequest,
    ) -> Result<Arc<QuotaLedger>, ResourceError> {
        let quotas = self.current.read().await;
        let sys_limit = (quotas.max_context_tokens as u64).saturating_mul(100);

        cas_add_u64(
            &self.ledger.gpu_memory_bytes,
            request.gpu_memory_bytes,
            quotas.max_gpu_memory_per_model,
            "gpu_memory_per_model",
        )?;
        if let Err(err) = cas_add_u64(
            &self.ledger.system_memory_bytes,
            request.system_memory_bytes,
            sys_limit,
            "system_memory",
        ) {
            cas_sub_saturating_u64(&self.ledger.gpu_memory_bytes, request.gpu_memory_bytes);
            return Err(err);
        }
        if let Err(err) = cas_add_u64(
            &self.ledger.disk_bytes,
            request.disk_bytes,
            quotas.max_checkpoint_size,
            "disk_bytes",
        ) {
            cas_sub_saturating_u64(
                &self.ledger.system_memory_bytes,
                request.system_memory_bytes,
            );
            cas_sub_saturating_u64(&self.ledger.gpu_memory_bytes, request.gpu_memory_bytes);
            return Err(err);
        }
        if let Err(err) = cas_add_usize(
            &self.ledger.concurrent_requests,
            1,
            quotas.max_concurrent_requests,
            "concurrent_requests",
        ) {
            cas_sub_saturating_u64(&self.ledger.disk_bytes, request.disk_bytes);
            cas_sub_saturating_u64(
                &self.ledger.system_memory_bytes,
                request.system_memory_bytes,
            );
            cas_sub_saturating_u64(&self.ledger.gpu_memory_bytes, request.gpu_memory_bytes);
            return Err(err);
        }
        if let Err(err) = cas_add_usize(
            &self.ledger.queued_tasks,
            1,
            quotas.max_queued_tasks,
            "queued_tasks",
        ) {
            cas_sub_saturating_usize(&self.ledger.concurrent_requests, 1);
            cas_sub_saturating_u64(&self.ledger.disk_bytes, request.disk_bytes);
            cas_sub_saturating_u64(
                &self.ledger.system_memory_bytes,
                request.system_memory_bytes,
            );
            cas_sub_saturating_u64(&self.ledger.gpu_memory_bytes, request.gpu_memory_bytes);
            return Err(err);
        }

        Ok(Arc::clone(&self.ledger))
    }

    /// Snapshot of currently reserved resources.
    pub fn reserved_usage(&self) -> ReservedQuotaUsage {
        ReservedQuotaUsage {
            gpu_memory_bytes: self.ledger.gpu_memory_bytes.load(Ordering::Acquire),
            system_memory_bytes: self.ledger.system_memory_bytes.load(Ordering::Acquire),
            disk_bytes: self.ledger.disk_bytes.load(Ordering::Acquire),
            concurrent_requests: self.ledger.concurrent_requests.load(Ordering::Acquire),
            queued_tasks: self.ledger.queued_tasks.load(Ordering::Acquire),
        }
    }

    /// Get current quotas
    pub async fn current(&self) -> ResourceQuotas {
        self.current.read().await.clone()
    }

    /// Get base quotas
    pub fn base(&self) -> &ResourceQuotas {
        &self.base
    }
}

/// Resource limit tracker
pub struct ResourceLimitTracker {
    quotas: ResourceQuotas,
    current_gpu_memory: AtomicU64,
    current_concurrent_requests: AtomicUsize,
    current_queued_tasks: AtomicUsize,
}

impl ResourceLimitTracker {
    /// Create a new resource limit tracker
    pub fn new(quotas: ResourceQuotas) -> Self {
        Self {
            quotas,
            current_gpu_memory: AtomicU64::new(0),
            current_concurrent_requests: AtomicUsize::new(0),
            current_queued_tasks: AtomicUsize::new(0),
        }
    }

    /// Try to allocate GPU memory
    pub fn allocate_gpu_memory(&self, bytes: u64) -> Result<GPUAllocationGuard<'_>, ResourceError> {
        cas_add_u64(
            &self.current_gpu_memory,
            bytes,
            self.quotas.max_gpu_memory_per_model,
            "gpu_memory",
        )?;

        Ok(GPUAllocationGuard {
            tracker: self,
            bytes,
        })
    }

    /// Try to start a concurrent request
    pub fn start_request(&self) -> Result<RequestGuard<'_>, ResourceError> {
        cas_add_usize(
            &self.current_concurrent_requests,
            1,
            self.quotas.max_concurrent_requests,
            "concurrent_requests",
        )?;

        Ok(RequestGuard { tracker: self })
    }

    /// Try to queue a task
    pub fn queue_task(&self) -> Result<TaskGuard<'_>, ResourceError> {
        cas_add_usize(
            &self.current_queued_tasks,
            1,
            self.quotas.max_queued_tasks,
            "queued_tasks",
        )?;

        Ok(TaskGuard { tracker: self })
    }

    /// Release GPU memory
    fn release_gpu_memory(&self, bytes: u64) {
        cas_sub_saturating_u64(&self.current_gpu_memory, bytes);
    }

    /// Release request slot
    fn release_request(&self) {
        cas_sub_saturating_usize(&self.current_concurrent_requests, 1);
    }

    /// Release task slot
    fn release_task(&self) {
        cas_sub_saturating_usize(&self.current_queued_tasks, 1);
    }

    /// Get current usage
    pub fn usage(&self) -> ResourceUsage {
        ResourceUsage {
            gpu_memory: self.current_gpu_memory.load(Ordering::SeqCst),
            concurrent_requests: self.current_concurrent_requests.load(Ordering::SeqCst),
            queued_tasks: self.current_queued_tasks.load(Ordering::SeqCst),
        }
    }
}

/// Current resource usage
#[derive(Debug, Clone)]
pub struct ResourceUsage {
    pub gpu_memory: u64,
    pub concurrent_requests: usize,
    pub queued_tasks: usize,
}

/// RAII guard for GPU memory allocation
pub struct GPUAllocationGuard<'a> {
    tracker: &'a ResourceLimitTracker,
    bytes: u64,
}

impl<'a> Drop for GPUAllocationGuard<'a> {
    fn drop(&mut self) {
        self.tracker.release_gpu_memory(self.bytes);
    }
}

/// RAII guard for concurrent request
pub struct RequestGuard<'a> {
    tracker: &'a ResourceLimitTracker,
}

impl<'a> Drop for RequestGuard<'a> {
    fn drop(&mut self) {
        self.tracker.release_request();
    }
}

/// RAII guard for queued task
pub struct TaskGuard<'a> {
    tracker: &'a ResourceLimitTracker,
}

impl<'a> Drop for TaskGuard<'a> {
    fn drop(&mut self) {
        self.tracker.release_task();
    }
}

#[cfg(test)]
#[path = "../../tests/unit/resource/quotas/quotas_test.rs"]
mod tests;

#[cfg(test)]
mod slice6_tests {
    use super::*;
    use std::time::Duration;

    #[tokio::test]
    async fn adjust_for_pressure_is_strictly_monotonic_and_restores_from_critical() {
        let levels = [
            ResourcePressure::None,
            ResourcePressure::Low,
            ResourcePressure::Medium,
            ResourcePressure::High,
            ResourcePressure::Critical,
        ];

        // Check strict non-increasing monotonicity across every quota dimension for
        // tight bases (context < 32768, queue < 20, concurrency == 0/1/2/3) and default.
        let bases = [
            ResourceQuotas {
                max_gpu_memory_per_model: 1_000,
                max_concurrent_requests: 0,
                max_context_tokens: 4_096,
                max_queued_tasks: 5,
                max_checkpoint_size: 256_000,
            },
            ResourceQuotas {
                max_gpu_memory_per_model: 8_000,
                max_concurrent_requests: 1,
                max_context_tokens: 16_384,
                max_queued_tasks: 15,
                max_checkpoint_size: 256_000,
            },
            ResourceQuotas {
                max_gpu_memory_per_model: 8_000,
                max_concurrent_requests: 2,
                max_context_tokens: 32_767,
                max_queued_tasks: 19,
                max_checkpoint_size: 256_000,
            },
            ResourceQuotas::default(),
        ];

        for base in &bases {
            let aq = AdaptiveQuotas::new(base.clone());
            let mut prev: Option<ResourceQuotas> = None;
            for level in levels {
                aq.adjust_for_pressure(level).await;
                let cur = aq.current().await;
                if let Some(p) = prev {
                    assert!(
                        cur.max_concurrent_requests <= p.max_concurrent_requests,
                        "concurrency rose at {level:?} for base {base:?}: {} > {}",
                        cur.max_concurrent_requests,
                        p.max_concurrent_requests
                    );
                    assert!(
                        cur.max_context_tokens <= p.max_context_tokens,
                        "context rose at {level:?} for base {base:?}: {} > {}",
                        cur.max_context_tokens,
                        p.max_context_tokens
                    );
                    assert!(
                        cur.max_queued_tasks <= p.max_queued_tasks,
                        "queue rose at {level:?} for base {base:?}: {} > {}",
                        cur.max_queued_tasks,
                        p.max_queued_tasks
                    );
                    assert!(
                        cur.max_gpu_memory_per_model <= p.max_gpu_memory_per_model,
                        "gpu memory rose at {level:?} for base {base:?}: {} > {}",
                        cur.max_gpu_memory_per_model,
                        p.max_gpu_memory_per_model
                    );
                    assert!(
                        cur.max_checkpoint_size <= p.max_checkpoint_size,
                        "checkpoint size rose at {level:?} for base {base:?}: {} > {}",
                        cur.max_checkpoint_size,
                        p.max_checkpoint_size
                    );
                }
                prev = Some(cur);
            }
        }

        // Exact tight-base values: Critical must NOT bounce back above High.
        let aq = AdaptiveQuotas::new(bases[0].clone());
        aq.adjust_for_pressure(ResourcePressure::High).await;
        let high = aq.current().await;
        assert_eq!(high.max_concurrent_requests, 0);
        assert_eq!(high.max_context_tokens, 1_024);
        assert_eq!(high.max_queued_tasks, 2);

        aq.adjust_for_pressure(ResourcePressure::Critical).await;
        let crit = aq.current().await;
        assert_eq!(crit.max_concurrent_requests, 0);
        assert_eq!(crit.max_context_tokens, 1_024);
        assert_eq!(crit.max_queued_tasks, 2);
        assert_eq!(crit.max_gpu_memory_per_model, 500);

        // Concurrency == 1: Low closes the slot to 0; High/Critical must NEVER re-open it.
        let aq_one = AdaptiveQuotas::new(bases[1].clone());
        aq_one.adjust_for_pressure(ResourcePressure::Low).await;
        assert_eq!(aq_one.current().await.max_concurrent_requests, 0);
        aq_one.adjust_for_pressure(ResourcePressure::High).await;
        assert_eq!(aq_one.current().await.max_concurrent_requests, 0);
        aq_one.adjust_for_pressure(ResourcePressure::Critical).await;
        assert_eq!(aq_one.current().await.max_concurrent_requests, 0);
        assert!(aq_one
            .try_acquire(&ResourceRequest {
                gpu_memory_bytes: 0,
                system_memory_bytes: 0,
                disk_bytes: 0,
                duration_estimate: Duration::from_secs(1),
            })
            .await
            .is_err());

        // Moving from Critical -> Low / Medium must recompute all fields from base
        // rather than leaving Critical's clamped context/queue/gpu caps stuck.
        let standard = AdaptiveQuotas::new(ResourceQuotas::default());
        standard
            .adjust_for_pressure(ResourcePressure::Critical)
            .await;
        assert_eq!(standard.current().await.max_context_tokens, 8192);
        assert_eq!(standard.current().await.max_queued_tasks, 10);

        standard.adjust_for_pressure(ResourcePressure::Low).await;
        let low = standard.current().await;
        assert_eq!(low.max_concurrent_requests, 3);
        assert_eq!(low.max_context_tokens, 1_000_000);
        assert_eq!(low.max_queued_tasks, 1000);
        assert_eq!(low.max_gpu_memory_per_model, 20_000_000_000);

        standard
            .adjust_for_pressure(ResourcePressure::Critical)
            .await;
        standard.adjust_for_pressure(ResourcePressure::Medium).await;
        let med = standard.current().await;
        assert_eq!(med.max_concurrent_requests, 2);
        assert_eq!(med.max_context_tokens, 500_000);
        assert_eq!(med.max_queued_tasks, 1000);
        assert_eq!(med.max_gpu_memory_per_model, 20_000_000_000);
    }

    #[tokio::test]
    async fn adaptive_quotas_check_enforces_disk_concurrency_queue_and_overflow() {
        let aq = AdaptiveQuotas::new(ResourceQuotas {
            max_gpu_memory_per_model: 1_000,
            max_concurrent_requests: 1,
            max_context_tokens: 100,
            max_queued_tasks: 1,
            max_checkpoint_size: 500,
        });

        let disk_over = ResourceRequest {
            gpu_memory_bytes: 0,
            system_memory_bytes: 0,
            disk_bytes: 501,
            duration_estimate: Duration::from_secs(1),
        };
        assert!(matches!(
            aq.check(&disk_over).await,
            Err(ResourceError::QuotaExceeded { ref resource, .. }) if resource == "disk_bytes"
        ));

        let ledger = aq
            .try_acquire(&ResourceRequest {
                gpu_memory_bytes: 600,
                system_memory_bytes: 5_000,
                disk_bytes: 300,
                duration_estimate: Duration::from_secs(1),
            })
            .await
            .unwrap();

        // In-use gpu=600 -> requesting another 500 exceeds 1_000.
        assert!(aq
            .check(&ResourceRequest {
                gpu_memory_bytes: 500,
                system_memory_bytes: 0,
                disk_bytes: 0,
                duration_estimate: Duration::from_secs(1),
            })
            .await
            .is_err());

        // Concurrency is already at 1/1 -> even a zero-byte request must be rejected.
        assert!(matches!(
            aq.check(&ResourceRequest {
                gpu_memory_bytes: 0,
                system_memory_bytes: 0,
                disk_bytes: 0,
                duration_estimate: Duration::from_secs(1),
            })
            .await,
            Err(ResourceError::QuotaExceeded { ref resource, .. }) if resource == "concurrent_requests"
        ));

        ledger.release(&ResourceRequest {
            gpu_memory_bytes: 600,
            system_memory_bytes: 5_000,
            disk_bytes: 300,
            duration_estimate: Duration::from_secs(1),
        });
        assert_eq!(aq.reserved_usage(), ReservedQuotaUsage::default());
    }
}
