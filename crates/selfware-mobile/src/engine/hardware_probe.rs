//! Lean mobile-native hardware capability probe (zero `sysinfo` / `crate::boot` deps).
//!
//! Supplies [`MobileThermalLevel`], [`HardwareProfile`], [`ios_available_memory_mb`],
//! [`probe_hardware`], [`mobile_recommended_context_and_kv`], and MedGemma 2 4B
//! (E4B) capability gating ([`MedGemmaE4bResidencyTier`],
//! [`MedGemmaE4bCapability`], [`assess_medgemma_e4b_capability`],
//! [`probe_medgemma_e4b_capability`], [`medgemma_e4b_fits_budget`]) required by
//! the pure-Rust `native_gemma3`, `native_gemma4`, `native_lfm3`, `quant_kernels`,
//! and `k_quants` modules.

use serde::{Deserialize, Serialize};

use super::kv_cache::KvPrecision;
use crate::privacy::find_pinned_model;

/// Cross-platform mobile thermal pressure classification mapping Apple
/// `NSProcessInfoThermalState` and Android `PowerManager.THERMAL_STATUS_*`
/// into four uniform tiers for context-window and P-core throttling.
#[derive(Debug, Clone, Copy, PartialEq, Eq, Default, Serialize, Deserialize)]
pub enum MobileThermalLevel {
    /// Normal operating temperature.
    #[default]
    Nominal,
    /// Slightly elevated temperature; full burst remains safe.
    Fair,
    /// Elevated thermal pressure; halve context cap and throttle P-core workers.
    Serious,
    /// Critical thermal pressure; restrict to minimal context and 1 worker thread.
    Critical,
}

/// Lean hardware memory & CPU profile queried by the pure-Rust GGUF engines.
#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
pub struct HardwareProfile {
    /// Total physical RAM in MiB.
    pub ram_total_mb: u64,
    /// Available RAM headroom in MiB (iOS Jetsam / host estimate).
    pub ram_available_mb: u64,
    /// Whether `ram_available_mb` was measured directly from the OS (`true` on iOS Jetsam).
    pub ram_available_measured: bool,
    /// Logical CPU core count.
    pub cpu_cores: usize,
    /// Active mobile thermal level.
    pub thermal_level: MobileThermalLevel,
}

/// Query live iOS Jetsam per-process available memory headroom in MiB via
/// Apple's `<os/proc.h>` `os_proc_available_memory()` (iOS 13+).
///
/// Returns `None` on non-iOS targets or if the runtime reports `0` bytes.
pub fn ios_available_memory_mb() -> Option<u64> {
    #[cfg(target_os = "ios")]
    {
        extern "C" {
            fn os_proc_available_memory() -> usize;
        }
        // SAFETY: `os_proc_available_memory()` is a thread-safe libSystem C query
        // available on iOS 13+ returning remaining bytes before Jetsam termination.
        let bytes = unsafe { os_proc_available_memory() };
        if bytes == 0 {
            None
        } else {
            Some((bytes as u64) / (1024 * 1024))
        }
    }
    #[cfg(not(target_os = "ios"))]
    {
        None
    }
}

/// Probe host RAM and CPU capabilities without `sysinfo` or desktop dependencies.
pub fn probe_hardware() -> HardwareProfile {
    let cpu_cores = std::thread::available_parallelism()
        .map(usize::from)
        .unwrap_or(4);
    let ram_total_mb = detect_total_ram_mb().unwrap_or(8_192);

    if let Some(ios_avail) = ios_available_memory_mb() {
        return HardwareProfile {
            ram_total_mb,
            ram_available_mb: ios_avail,
            ram_available_measured: true,
            cpu_cores,
            thermal_level: MobileThermalLevel::Nominal,
        };
    }

    let ram_available_mb = detect_available_ram_mb().unwrap_or((ram_total_mb * 55) / 100);
    let ram_available_measured = detect_available_ram_mb().is_some();

    HardwareProfile {
        ram_total_mb,
        ram_available_mb,
        ram_available_measured,
        cpu_cores,
        thermal_level: MobileThermalLevel::Nominal,
    }
}

/// Maximum physical device RAM (MiB) at or below which MedGemma 2 4B (E4B)
/// fails closed (`<= 6 GiB` total RAM cannot host ~8B total / 4.5B effective weights).
pub const MEDGEMMA_E4B_REJECT_TOTAL_RAM_CEILING_MB: u64 = 6_144;

/// Minimum total device RAM (MiB) required to host MedGemma 2 4B (E4B) in
/// `SingleResidentSwap` mode (`8 GB` device class, e.g. `7.48 GiB = 7_660 MiB`).
pub const MEDGEMMA_E4B_MIN_TOTAL_RAM_MB: u64 = 7_168;

/// Minimum live available RAM headroom (MiB) required to load MedGemma 2 4B (E4B)
/// (`3.5 GiB = 3_584 MiB`).
pub const MEDGEMMA_E4B_MIN_AVAILABLE_RAM_MB: u64 = 3_584;

/// Minimum total device RAM (MiB) required for `FullResident` MedGemma 2 4B (E4B)
/// execution (`12 GB+` device class, above `10 GiB`).
pub const MEDGEMMA_E4B_FULL_MIN_TOTAL_RAM_MB: u64 = 10_240;

/// Minimum live available RAM headroom (MiB) required for `FullResident`
/// MedGemma 2 4B (E4B) residency with multimodal encoders (`5.5 GiB = 5_632 MiB`).
pub const MEDGEMMA_E4B_FULL_MIN_AVAILABLE_RAM_MB: u64 = 5_632;

/// Safety reserve (bytes) kept free for iOS Jetsam / Android LMKD and UI host
/// surfaces when checking [`medgemma_e4b_fits_budget`] (`384 MiB`).
pub const MEDGEMMA_E4B_SAFETY_RESERVE_BYTES: u64 = 384 * 1024 * 1024;

/// Residency & capability tier for MedGemma 2 4B (E4B) on a mobile device.
#[derive(Debug, Clone, Copy, PartialEq, Eq, Serialize, Deserialize)]
#[serde(rename_all = "snake_case")]
pub enum MedGemmaE4bResidencyTier {
    /// Device has `<= 6 GB` total RAM or `< 3.5 GiB` available RAM headroom; fails closed.
    UnsupportedInsufficientRam,
    /// Device is at critical thermal pressure; fails closed to protect stability.
    UnsupportedThermalCritical,
    /// `8 GB` class device (or `12 GB+` under transient RAM pressure): runs
    /// MedGemma 2 E4B in single-resident swap mode (evicting other resident models).
    SingleResidentSwap,
    /// `12 GB+` device with `>= 5.5 GiB` free headroom: full resident execution.
    FullResident,
}

/// Measured capability assessment for hosting MedGemma 2 4B (E4B) locally.
#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
pub struct MedGemmaE4bCapability {
    /// `true` only when the device meets RAM, headroom, and thermal thresholds.
    pub supported: bool,
    /// Selected residency tier (or fail-closed rejection reason tier).
    pub tier: MedGemmaE4bResidencyTier,
    /// Total physical RAM in MiB.
    pub total_ram_mb: u64,
    /// Available RAM headroom in MiB.
    pub available_ram_mb: u64,
    /// Whether `available_ram_mb` came from direct OS measurement (`true` on iOS Jetsam / `/proc/meminfo`).
    pub ram_available_measured: bool,
    /// Recommended maximum context window (`0` when unsupported).
    pub recommended_context: usize,
    /// Recommended KV-cache quantization precision (`RotatedQ4_0` on mobile).
    pub kv_precision: KvPrecision,
    /// Whether optional vision/audio multimodal encoders fit comfortably in RAM.
    pub allow_multimodal_encoders: bool,
    /// Whether sibling resident engines must be evicted via `advise_release_weight_pages()` first.
    pub requires_single_resident_swap: bool,
    /// Human-readable explanation of the capability decision.
    pub reason: String,
}

/// Assess MedGemma 2 4B (E4B) capability from explicit device RAM, available
/// headroom, measurement provenance, and thermal pressure.
pub fn assess_medgemma_e4b_capability(
    total_ram_mb: u64,
    available_ram_mb: u64,
    ram_available_measured: bool,
    thermal: MobileThermalLevel,
) -> MedGemmaE4bCapability {
    if thermal == MobileThermalLevel::Critical {
        return MedGemmaE4bCapability {
            supported: false,
            tier: MedGemmaE4bResidencyTier::UnsupportedThermalCritical,
            total_ram_mb,
            available_ram_mb,
            ram_available_measured,
            recommended_context: 0,
            kv_precision: KvPrecision::RotatedQ4_0,
            allow_multimodal_encoders: false,
            requires_single_resident_swap: false,
            reason: format!(
                "MedGemma 2 E4B paused: device thermal state is Critical (total={} MiB, avail={} MiB)",
                total_ram_mb, available_ram_mb
            ),
        };
    }

    if total_ram_mb <= MEDGEMMA_E4B_REJECT_TOTAL_RAM_CEILING_MB
        || total_ram_mb < MEDGEMMA_E4B_MIN_TOTAL_RAM_MB
        || available_ram_mb < MEDGEMMA_E4B_MIN_AVAILABLE_RAM_MB
    {
        return MedGemmaE4bCapability {
            supported: false,
            tier: MedGemmaE4bResidencyTier::UnsupportedInsufficientRam,
            total_ram_mb,
            available_ram_mb,
            ram_available_measured,
            recommended_context: 0,
            kv_precision: KvPrecision::RotatedQ4_0,
            allow_multimodal_encoders: false,
            requires_single_resident_swap: false,
            reason: format!(
                "MedGemma 2 E4B requires >{MEDGEMMA_E4B_REJECT_TOTAL_RAM_CEILING_MB} MiB total RAM (min {MEDGEMMA_E4B_MIN_TOTAL_RAM_MB} MiB) and >={MEDGEMMA_E4B_MIN_AVAILABLE_RAM_MB} MiB available headroom; got total={total_ram_mb} MiB, avail={available_ram_mb} MiB"
            ),
        };
    }

    if total_ram_mb > MEDGEMMA_E4B_FULL_MIN_TOTAL_RAM_MB
        && available_ram_mb >= MEDGEMMA_E4B_FULL_MIN_AVAILABLE_RAM_MB
    {
        let base_ctx = if total_ram_mb >= 15_360 {
            32_768
        } else {
            16_384
        };
        let recommended_context = if thermal == MobileThermalLevel::Serious {
            (base_ctx / 2).max(8_192)
        } else {
            base_ctx
        };
        return MedGemmaE4bCapability {
            supported: true,
            tier: MedGemmaE4bResidencyTier::FullResident,
            total_ram_mb,
            available_ram_mb,
            ram_available_measured,
            recommended_context,
            kv_precision: KvPrecision::RotatedQ4_0,
            allow_multimodal_encoders: thermal != MobileThermalLevel::Serious,
            requires_single_resident_swap: false,
            reason: format!(
                "MedGemma 2 E4B FullResident ready (total={total_ram_mb} MiB, avail={available_ram_mb} MiB, ctx={recommended_context})"
            ),
        };
    }

    let base_ctx = if available_ram_mb >= 4_096 {
        8_192
    } else {
        4_096
    };
    let recommended_context = if thermal == MobileThermalLevel::Serious {
        4_096
    } else {
        base_ctx
    };
    MedGemmaE4bCapability {
        supported: true,
        tier: MedGemmaE4bResidencyTier::SingleResidentSwap,
        total_ram_mb,
        available_ram_mb,
        ram_available_measured,
        recommended_context,
        kv_precision: KvPrecision::RotatedQ4_0,
        allow_multimodal_encoders: false,
        requires_single_resident_swap: true,
        reason: format!(
            "MedGemma 2 E4B SingleResidentSwap ready (total={total_ram_mb} MiB, avail={available_ram_mb} MiB, ctx={recommended_context}; evicts sibling resident engines)"
        ),
    }
}

/// Probe MedGemma 2 4B (E4B) capability from a live [`HardwareProfile`].
pub fn probe_medgemma_e4b_capability(profile: &HardwareProfile) -> MedGemmaE4bCapability {
    assess_medgemma_e4b_capability(
        profile.ram_total_mb,
        profile.ram_available_mb,
        profile.ram_available_measured,
        profile.thermal_level,
    )
}

/// Check whether a measured GGUF preflight budget `budget_total_bytes` fits
/// comfortably inside `profile.ram_available_mb` after reserving
/// [`MEDGEMMA_E4B_SAFETY_RESERVE_BYTES`] and satisfying [`probe_medgemma_e4b_capability`].
pub fn medgemma_e4b_fits_budget(budget_total_bytes: u64, profile: &HardwareProfile) -> bool {
    let cap = probe_medgemma_e4b_capability(profile);
    if !cap.supported {
        return false;
    }
    let Some(avail_bytes) = profile.ram_available_mb.checked_mul(1024 * 1024) else {
        return false;
    };
    let Some(required_bytes) = budget_total_bytes.checked_add(MEDGEMMA_E4B_SAFETY_RESERVE_BYTES)
    else {
        return false;
    };
    required_bytes <= avail_bytes
}

/// Recommend a safe mobile `(context_length, KvPrecision)` pair given measured
/// available memory in MiB, target `model_id`, and live [`MobileThermalLevel`].
pub fn mobile_recommended_context_and_kv(
    available_ram_mb: u64,
    model_id: &str,
    thermal: MobileThermalLevel,
) -> (usize, KvPrecision) {
    let spec_weight_mb = find_pinned_model(model_id)
        .map(|s| s.size_bytes.div_ceil(1024 * 1024))
        .unwrap_or(0);

    let mut base_ctx = if available_ram_mb <= 2_048 {
        4_096
    } else if available_ram_mb <= 4_096 {
        8_192
    } else if available_ram_mb <= 8_192 {
        16_384
    } else {
        32_768
    };

    if spec_weight_mb > 0 && spec_weight_mb >= available_ram_mb {
        base_ctx = base_ctx.min(4_096);
    }

    let ctx = match thermal {
        MobileThermalLevel::Nominal | MobileThermalLevel::Fair => base_ctx,
        MobileThermalLevel::Serious | MobileThermalLevel::Critical => (base_ctx / 2).max(2_048),
    };

    let kv = if available_ram_mb <= 16_384
        || matches!(
            thermal,
            MobileThermalLevel::Serious | MobileThermalLevel::Critical
        ) {
        KvPrecision::RotatedQ4_0
    } else {
        let headroom_mb = available_ram_mb.saturating_sub(spec_weight_mb);
        if available_ram_mb >= 24_576 && headroom_mb >= 8_192 {
            KvPrecision::F16
        } else if headroom_mb >= 2_048 {
            KvPrecision::Q8_0
        } else {
            KvPrecision::RotatedQ4_0
        }
    };

    (ctx, kv)
}

#[cfg(any(target_os = "macos", target_os = "ios"))]
fn detect_total_ram_mb() -> Option<u64> {
    let mut mem_bytes: u64 = 0;
    let mut size = std::mem::size_of::<u64>();
    let mut mib = [libc::CTL_HW, libc::HW_MEMSIZE];
    // SAFETY: `mib` has 2 valid `c_int` entries and `mem_bytes` matches `size`.
    let rc = unsafe {
        libc::sysctl(
            mib.as_mut_ptr(),
            2,
            (&mut mem_bytes as *mut u64).cast::<libc::c_void>(),
            &mut size,
            std::ptr::null_mut(),
            0,
        )
    };
    if rc == 0 && mem_bytes > 0 {
        Some(mem_bytes / (1024 * 1024))
    } else {
        None
    }
}

#[cfg(all(unix, not(any(target_os = "macos", target_os = "ios"))))]
fn detect_total_ram_mb() -> Option<u64> {
    // SAFETY: `sysconf` is thread-safe for `_SC_PHYS_PAGES` and `_SC_PAGESIZE`.
    let pages = unsafe { libc::sysconf(libc::_SC_PHYS_PAGES) };
    let page_size = unsafe { libc::sysconf(libc::_SC_PAGESIZE) };
    if pages > 0 && page_size > 0 {
        let bytes = (pages as u64).saturating_mul(page_size as u64);
        Some(bytes / (1024 * 1024))
    } else {
        None
    }
}

#[cfg(not(unix))]
fn detect_total_ram_mb() -> Option<u64> {
    None
}

#[cfg(any(target_os = "linux", target_os = "android"))]
fn detect_available_ram_mb() -> Option<u64> {
    let content = std::fs::read_to_string("/proc/meminfo").ok()?;
    for line in content.lines() {
        if let Some(rest) = line.strip_prefix("MemAvailable:") {
            let kb: u64 = rest.split_whitespace().next()?.parse().ok()?;
            return Some(kb / 1024);
        }
    }
    None
}

#[cfg(not(any(target_os = "linux", target_os = "android")))]
fn detect_available_ram_mb() -> Option<u64> {
    None
}

#[cfg(test)]
mod tests {
    use super::*;

    fn profile(total_mb: u64, avail_mb: u64, thermal: MobileThermalLevel) -> HardwareProfile {
        HardwareProfile {
            ram_total_mb: total_mb,
            ram_available_mb: avail_mb,
            ram_available_measured: true,
            cpu_cores: 8,
            thermal_level: thermal,
        }
    }

    #[test]
    fn medgemma_e4b_fails_closed_on_low_ram_and_critical_thermal() {
        for (total, avail) in [
            (2_540, 1_500), // 2.48 GB Android emulator
            (4_096, 2_800), // 4 GB device
            (6_144, 4_200), // 6 GB device
            (8_192, 3_400), // 8 GB device under heavy memory pressure (< 3.5 GiB)
        ] {
            let cap =
                assess_medgemma_e4b_capability(total, avail, true, MobileThermalLevel::Nominal);
            assert!(
                !cap.supported,
                "expected fail-closed for ({total}, {avail})"
            );
            assert_eq!(
                cap.tier,
                MedGemmaE4bResidencyTier::UnsupportedInsufficientRam
            );
            assert_eq!(cap.recommended_context, 0);
            assert!(!medgemma_e4b_fits_budget(
                2_000_000_000,
                &profile(total, avail, MobileThermalLevel::Nominal),
            ));
        }

        let critical =
            assess_medgemma_e4b_capability(16_384, 10_000, true, MobileThermalLevel::Critical);
        assert!(!critical.supported);
        assert_eq!(
            critical.tier,
            MedGemmaE4bResidencyTier::UnsupportedThermalCritical
        );
        assert_eq!(critical.recommended_context, 0);
    }

    #[test]
    fn medgemma_e4b_tiers_8gb_swap_and_12gb_16gb_full_resident() {
        // 8 GB phone (7.48 GiB physical, 4.2 GiB available) -> SingleResidentSwap
        let cap_8g =
            probe_medgemma_e4b_capability(&profile(7_660, 4_300, MobileThermalLevel::Nominal));
        assert!(cap_8g.supported);
        assert_eq!(cap_8g.tier, MedGemmaE4bResidencyTier::SingleResidentSwap);
        assert!(cap_8g.requires_single_resident_swap);
        assert!(!cap_8g.allow_multimodal_encoders);
        assert_eq!(cap_8g.recommended_context, 8_192);
        assert_eq!(cap_8g.kv_precision, KvPrecision::RotatedQ4_0);

        // 12 GB phone with >= 5.5 GiB headroom -> FullResident
        let cap_12g =
            probe_medgemma_e4b_capability(&profile(11_724, 6_400, MobileThermalLevel::Nominal));
        assert!(cap_12g.supported);
        assert_eq!(cap_12g.tier, MedGemmaE4bResidencyTier::FullResident);
        assert!(!cap_12g.requires_single_resident_swap);
        assert!(cap_12g.allow_multimodal_encoders);
        assert_eq!(cap_12g.recommended_context, 16_384);

        // 16 GB phone -> FullResident 32K, halved to 16K under Serious thermal
        let cap_16g =
            probe_medgemma_e4b_capability(&profile(16_384, 9_000, MobileThermalLevel::Nominal));
        assert_eq!(cap_16g.recommended_context, 32_768);
        let cap_16g_serious =
            probe_medgemma_e4b_capability(&profile(16_384, 9_000, MobileThermalLevel::Serious));
        assert!(cap_16g_serious.supported);
        assert_eq!(cap_16g_serious.recommended_context, 16_384);
        assert!(!cap_16g_serious.allow_multimodal_encoders);

        // 12 GB phone under transient memory pressure steps down to SingleResidentSwap
        let cap_12g_pressure =
            probe_medgemma_e4b_capability(&profile(12_288, 3_800, MobileThermalLevel::Nominal));
        assert!(cap_12g_pressure.supported);
        assert_eq!(
            cap_12g_pressure.tier,
            MedGemmaE4bResidencyTier::SingleResidentSwap
        );
        assert!(cap_12g_pressure.requires_single_resident_swap);
        assert_eq!(cap_12g_pressure.recommended_context, 4_096);

        // Budget check enforces safety reserve
        let p = profile(8_192, 4_096, MobileThermalLevel::Nominal);
        assert!(medgemma_e4b_fits_budget(3_500 * 1024 * 1024, &p));
        assert!(!medgemma_e4b_fits_budget(3_900 * 1024 * 1024, &p));
    }

    #[test]
    fn medgemma_e4b_fits_budget_overflow_fails_closed() {
        let max_ram = profile(u64::MAX, u64::MAX, MobileThermalLevel::Nominal);
        assert!(!medgemma_e4b_fits_budget(u64::MAX, &max_ram));
        assert!(!medgemma_e4b_fits_budget(1_024, &max_ram));

        let real_ram = profile(16_384, 12_000, MobileThermalLevel::Nominal);
        assert!(!medgemma_e4b_fits_budget(u64::MAX, &real_ram));
        assert!(!medgemma_e4b_fits_budget(
            u64::MAX - MEDGEMMA_E4B_SAFETY_RESERVE_BYTES + 1,
            &real_ram
        ));
    }
}
