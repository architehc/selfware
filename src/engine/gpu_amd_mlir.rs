//! Pure-Rust, zero-build-SDK AMD MLIR / AMDGCN LLVM / ROCm HIP acceleration
//! backend inspired by Strata (`ink_hip_*`) and the MLIR ROCDL lowering stack.
//!
//! Compiles cleanly on macOS, Linux, and Windows (`x86_64-pc-windows-msvc`)
//! with ZERO ROCm SDK headers, ZERO MLIR/LLVM C++ headers at build time, and
//! ZERO new Cargo dependencies (`libloading`, `anyhow`, `serde`, `tracing`).
//!
//! # Compilation & Runtime Execution Architecture
//! - **Path A — Offline MLIR Dialect Toolchain ([`mlir_emitter`])**: emits
//!   structured MLIR (`gpu`, `arith`, `scf`, `memref`, `vector`, `math`,
//!   `amdgpu`, `rocdl`) with memref ABI (`@matvec_*`) and lowers offline via
//!   `mlir-opt` -> `mlir-translate --mlir-to-llvmir` -> `llc -march=amdgcn` ->
//!   `lld -flavor gnu -shared` into an HSACO ELF (not used for raw-pointer
//!   runtime dispatch).
//! - **Path B — Direct AMDGCN LLVM IR ([`amdgcn_llvm_emitter`])**: runtime
//!   execution path emitting `target triple = "amdgcn-amd-amdhsa"` LLVM IR
//!   (`selfware_*` raw-pointer ABI) using `llvm.amdgcn.sdot4` (`v_dot4_i32_i8`)
//!   and `llvm.amdgcn.ds.swizzle` / `llvm.amdgcn.readlane` wavefront reductions,
//!   lowered directly via `llc -march=amdgcn` + `lld`.
//! - **Path C — Zero-LLVM-Tools HIPRTC Runtime JIT ([`HiprtcApi`])**: primary
//!   runtime execution path dynamically loading `libhiprtc` / `hiprtc060*.dll`
//!   and compiling the embedded Wave32 / Wave64 quantized
//!   [`AMD_HIP_QUANT_KERNELS`] suite (`selfware_*` raw-pointer ABI, covering all
//!   21+ GGML formats + Strix Halo UMA zero-copy host-mapped memory).
//!
//! # Honest Status (`AGENTS.md` Rule 3)
//! [`AmdMlirComputeBackend::probe`] distinguishes [`AmdMlirProbeStatus::Available`]
//! (real ROCm HIP GPU present AND trial HSACO compilation + load + required
//! `selfware_*` kernel lookup succeeded via a runtime-executable path),
//! [`AmdMlirProbeStatus::CompilerOnly`] (offline LLVM/MLIR cross-compilation
//! tools present, zero usable GPU), and [`AmdMlirProbeStatus::Unavailable`] —
//! never claiming live GPU execution without verified hardware + kernels.

use std::collections::HashMap;
use std::ffi::{c_char, c_int, c_uint, c_void, CStr, CString};
use std::io::Write;
use std::path::PathBuf;
use std::process::{Command, Stdio};
use std::ptr;
use std::sync::{Arc, Mutex};

use anyhow::{anyhow, bail, ensure, Context, Result};
use serde::{Deserialize, Serialize};
use tracing::{debug, info, warn};

use super::gguf_preflight::GgmlType;

// ============================================================================
// AMD GPU Architecture Model (CDNA2/3 + RDNA2/3/3.5 Strix Halo/RDNA4)
// ============================================================================

/// Supported AMD CDNA and RDNA GPU instruction-set architectures.
#[derive(Debug, Clone, Copy, PartialEq, Eq, Hash, Serialize, Deserialize)]
pub enum AmdGpuArch {
    /// CDNA2 (`gfx90a`, Wave64, MFMA + sdot4 — Instinct MI210 / MI250 / MI250X).
    Gfx90a,
    /// CDNA3 (`gfx942`, Wave64, MFMA + FP8 + sdot4 — Instinct MI300X / MI300A).
    Gfx942,
    /// RDNA2 (`gfx1030`, Wave32, sdot4 — Radeon RX 6800 / 6900 XT / W6800).
    Gfx1030,
    /// RDNA3 (`gfx1100`, Wave32, WMMA + sdot4 — Radeon RX 7900 XTX / W7900).
    Gfx1100,
    /// RDNA3.5 (`gfx1151`, Wave32, WMMA + sdot4 + Unified Memory APU — Strix Halo).
    Gfx1151,
    /// RDNA4 (`gfx1200`, Wave32, WMMA + FP8 + sdot4 — RX 9070 / AI PRO R9700).
    Gfx1200,
}

impl AmdGpuArch {
    /// All six modeled AMD GPU architectures.
    pub const ALL: [Self; 6] = [
        Self::Gfx90a,
        Self::Gfx942,
        Self::Gfx1030,
        Self::Gfx1100,
        Self::Gfx1151,
        Self::Gfx1200,
    ];

    /// Canonical LLVM/ROCm `-mcpu` / `gcnArchName` target identifier.
    pub fn gcn_arch_name(self) -> &'static str {
        match self {
            Self::Gfx90a => "gfx90a",
            Self::Gfx942 => "gfx942",
            Self::Gfx1030 => "gfx1030",
            Self::Gfx1100 => "gfx1100",
            Self::Gfx1151 => "gfx1151",
            Self::Gfx1200 => "gfx1200",
        }
    }

    /// Parse a ROCm `gcnArchName` string (including target feature suffixes such
    /// as `"gfx90a:sramecc+:xnack-"` or `"gfx1151:xnack-"`).
    pub fn from_gcn_arch_name(raw: &str) -> Option<Self> {
        let base = raw
            .trim()
            .split(':')
            .next()
            .unwrap_or("")
            .to_ascii_lowercase();
        match base.as_str() {
            "gfx90a" => Some(Self::Gfx90a),
            "gfx942" | "gfx940" | "gfx941" => Some(Self::Gfx942),
            "gfx1030" | "gfx1031" | "gfx1032" | "gfx1034" | "gfx1035" => Some(Self::Gfx1030),
            "gfx1100" | "gfx1101" | "gfx1102" | "gfx1103" => Some(Self::Gfx1100),
            "gfx1150" | "gfx1151" => Some(Self::Gfx1151),
            "gfx1200" | "gfx1201" => Some(Self::Gfx1200),
            _ => None,
        }
    }

    /// Microarchitecture family label.
    pub fn family_name(self) -> &'static str {
        match self {
            Self::Gfx90a => "CDNA2",
            Self::Gfx942 => "CDNA3",
            Self::Gfx1030 => "RDNA2",
            Self::Gfx1100 => "RDNA3",
            Self::Gfx1151 => "RDNA3.5 (Strix Halo UMA)",
            Self::Gfx1200 => "RDNA4",
        }
    }

    /// Hardware wavefront lane width (`64` on CDNA, `32` on RDNA).
    pub fn wavefront_size(self) -> u32 {
        match self {
            Self::Gfx90a | Self::Gfx942 => 64,
            Self::Gfx1030 | Self::Gfx1100 | Self::Gfx1151 | Self::Gfx1200 => 32,
        }
    }

    /// Whether Matrix Fused Multiply-Add (`amdgpu.mfma` / `v_mfma_*`) is supported.
    pub fn supports_mfma(self) -> bool {
        matches!(self, Self::Gfx90a | Self::Gfx942)
    }

    /// Whether Wave Matrix Multiply-Accumulate (`amdgpu.wmma` / `v_wmma_*`) is supported.
    pub fn supports_wmma(self) -> bool {
        matches!(self, Self::Gfx1100 | Self::Gfx1151 | Self::Gfx1200)
    }

    /// Whether native 4-way int8 dot product (`v_dot4_i32_i8` / `rocdl.sdot4`) is supported.
    pub fn supports_sdot4(self) -> bool {
        matches!(
            self,
            Self::Gfx90a
                | Self::Gfx942
                | Self::Gfx1030
                | Self::Gfx1100
                | Self::Gfx1151
                | Self::Gfx1200
        )
    }

    /// Whether this device is a Unified Memory APU capable of zero-copy
    /// `hipHostRegister` weight mapping over host DRAM (e.g. Strix Halo `gfx1151`).
    pub fn is_unified_memory_apu(self) -> bool {
        matches!(self, Self::Gfx1151)
    }

    /// Target feature string used by MLIR `rocdl.target` and LLVM codegen.
    pub fn llvm_target_features(self) -> &'static str {
        match self {
            Self::Gfx90a | Self::Gfx942 => "+wavefrontsize64,+dot1-insts,+dot2-insts",
            Self::Gfx1030 | Self::Gfx1100 | Self::Gfx1151 | Self::Gfx1200 => {
                "+wavefrontsize32,+dot7-insts"
            }
        }
    }

    /// Compute Wave32/Wave64-aware workgroup dispatch geometry for an `out_rows`
    /// matvec launch.
    pub fn dispatch_geometry(self, out_rows: usize) -> AmdDispatchGeometry {
        let wave = self.wavefront_size();
        // One wavefront reduces one output row cleanly; 1 wave per workgroup
        // avoids inter-wave LDS barriers while saturating CUs across rows.
        let threads_per_block = wave;
        let waves_per_block = 1;
        let grid_x = out_rows.max(1).min(u32::MAX as usize) as u32;
        AmdDispatchGeometry {
            arch: self,
            wavefront_size: wave,
            grid_dim: [grid_x, 1, 1],
            block_dim: [threads_per_block, 1, 1],
            waves_per_block,
            lds_bytes: 0,
        }
    }

    /// Checked Wave32/Wave64 workgroup dispatch geometry validating that
    /// `out_rows` is non-zero, fits in `u32`, and does not exceed the device's
    /// `max_grid_dim_x`.
    pub fn try_dispatch_geometry(
        self,
        out_rows: usize,
        max_grid_dim_x: u32,
    ) -> Result<AmdDispatchGeometry> {
        ensure!(
            out_rows > 0,
            "AMD matvec dispatch requires out_rows > 0 (got 0)"
        );
        let grid_x = u32::try_from(out_rows)
            .map_err(|_| anyhow!("out_rows={out_rows} exceeds u32::MAX for HIP grid_dim.x"))?;
        ensure!(
            max_grid_dim_x > 0 && grid_x <= max_grid_dim_x,
            "out_rows={grid_x} exceeds AMD device max_grid_dim_x={max_grid_dim_x}"
        );
        let wave = self.wavefront_size();
        Ok(AmdDispatchGeometry {
            arch: self,
            wavefront_size: wave,
            grid_dim: [grid_x, 1, 1],
            block_dim: [wave, 1, 1],
            waves_per_block: 1,
            lds_bytes: 0,
        })
    }
}

/// Measured workgroup dispatch geometry for an AMD Wave32 or Wave64 kernel.
#[derive(Debug, Clone, Copy, PartialEq, Eq, Serialize, Deserialize)]
pub struct AmdDispatchGeometry {
    /// Target AMD architecture.
    pub arch: AmdGpuArch,
    /// Active wavefront size (`32` or `64`).
    pub wavefront_size: u32,
    /// Grid dimensions `[x, y, z]` in workgroups.
    pub grid_dim: [u32; 3],
    /// Workgroup dimensions `[x, y, z]` in work-items.
    pub block_dim: [u32; 3],
    /// Wavefronts launched per workgroup.
    pub waves_per_block: u32,
    /// Dynamic Local Data Share (LDS) bytes per workgroup.
    pub lds_bytes: u32,
}

/// Memory residency strategy planned for discrete ROCm GPUs vs Strix Halo UMA APUs.
#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
pub struct StrixHaloUmaPlan {
    /// Target architecture.
    pub arch: AmdGpuArch,
    /// Whether zero-copy `hipHostRegister` + `hipHostGetDevicePointer` is selected.
    pub use_zero_copy_host_mapping: bool,
    /// Total model weight bytes requested.
    pub model_bytes: u64,
    /// Bytes mapped zero-copy from host RAM (`0` on discrete dGPUs).
    pub zero_copy_mapped_bytes: u64,
    /// Bytes allocated in discrete VRAM via `hipMalloc` (`0` when fully UMA-mapped).
    pub discrete_vram_bytes: u64,
    /// Remaining safety headroom in bytes.
    pub headroom_bytes: u64,
    /// Honest diagnostic summary of the residency choice.
    pub rationale: String,
}

/// Plan discrete VRAM copy vs Strix Halo UMA zero-copy host-mapped memory for
/// a model weight payload (`AGENTS.md` Rule 4: measured bytes, not heuristics).
pub fn plan_uma_residency(
    arch: AmdGpuArch,
    model_bytes: u64,
    host_ram_bytes: u64,
    vram_bytes: u64,
) -> StrixHaloUmaPlan {
    // Keep 4 GiB OS/runtime reserve on UMA systems (or 15% on smaller hosts).
    let os_reserve = (host_ram_bytes / 6).min(4 * 1024 * 1024 * 1024);
    let usable_host_uma = host_ram_bytes.saturating_sub(os_reserve);

    if arch.is_unified_memory_apu() && model_bytes <= usable_host_uma {
        let headroom = usable_host_uma.saturating_sub(model_bytes);
        StrixHaloUmaPlan {
            arch,
            use_zero_copy_host_mapping: true,
            model_bytes,
            zero_copy_mapped_bytes: model_bytes,
            discrete_vram_bytes: 0,
            headroom_bytes: headroom,
            rationale: format!(
                "{} unified-memory APU: zero-copy hipHostRegister maps {} MiB directly over host DRAM ({} MiB headroom)",
                arch.gcn_arch_name(),
                model_bytes / (1024 * 1024),
                headroom / (1024 * 1024),
            ),
        }
    } else if model_bytes <= vram_bytes {
        let headroom = vram_bytes.saturating_sub(model_bytes);
        StrixHaloUmaPlan {
            arch,
            use_zero_copy_host_mapping: false,
            model_bytes,
            zero_copy_mapped_bytes: 0,
            discrete_vram_bytes: model_bytes,
            headroom_bytes: headroom,
            rationale: format!(
                "{} discrete VRAM residency via hipMalloc+hipMemcpy ({} MiB / {} MiB VRAM)",
                arch.gcn_arch_name(),
                model_bytes / (1024 * 1024),
                vram_bytes / (1024 * 1024),
            ),
        }
    } else {
        let placed_vram = vram_bytes.saturating_sub(vram_bytes / 10);
        StrixHaloUmaPlan {
            arch,
            use_zero_copy_host_mapping: false,
            model_bytes,
            zero_copy_mapped_bytes: 0,
            discrete_vram_bytes: placed_vram,
            headroom_bytes: 0,
            rationale: format!(
                "{} partial offload: {} MiB exceeds {} MiB VRAM (host streaming required for remainder)",
                arch.gcn_arch_name(),
                model_bytes / (1024 * 1024),
                vram_bytes / (1024 * 1024),
            ),
        }
    }
}

// ============================================================================
// Pure-Rust Structured MLIR Dialect Emitter (`gpu`/`arith`/`scf`/`memref`/`vector`/`amdgpu`/`rocdl`)
// ============================================================================

/// Pure-Rust structured MLIR emitter producing `gpu.container_module` IR using
/// `gpu`, `arith`, `scf`, `memref`, `vector`, `math`, `amdgpu`, and `rocdl`
/// dialects tailored to CDNA2/3 (`gfx90a`/`gfx942`) and RDNA2/3/3.5/4
/// (`gfx1030`/`gfx1100`/`gfx1151`/`gfx1200`).
pub mod mlir_emitter {
    use super::AmdGpuArch;
    use anyhow::{bail, ensure, Result};
    use serde::{Deserialize, Serialize};
    use std::fmt::Write as _;

    /// Structural validation summary produced by [`validate_mlir`].
    #[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
    pub struct MlirValidationReport {
        /// Target chip found in `#rocdl.target<chip = "...">`.
        pub target_chip: String,
        /// Ordered list of `gpu.func` kernel names found in the module.
        pub kernel_names: Vec<String>,
        /// Count of `gpu.subgroup_reduce add` wavefront reductions.
        pub subgroup_reduce_count: usize,
        /// Count of `rocdl.sdot4` (`v_dot4_i32_i8`) integer dot ops.
        pub sdot4_count: usize,
        /// Count of `amdgpu.mfma` CDNA matrix ops (`0` on RDNA).
        pub mfma_count: usize,
        /// Count of `scf.for` structured loops.
        pub scf_for_count: usize,
    }

    /// Emit a complete, structured MLIR GPU module for `arch` covering:
    /// `matvec_f32`, `matvec_q8_0`, `matvec_q4_0`, `matvec_q4_k`,
    /// `matvec_q6_k`, `matvec_ptq1_0`, `rmsnorm_f32`, `silu_mul_f32`,
    /// `geglu_mul_f32` (plus `matvec_mfma_f16_tile` on CDNA2/CDNA3).
    pub fn emit_mlir_module(arch: AmdGpuArch) -> String {
        let chip = arch.gcn_arch_name();
        let wave = arch.wavefront_size();
        let features = arch.llvm_target_features();
        let mut out = String::with_capacity(28 * 1024);

        let _ = writeln!(
            out,
            "// Selfware pure-Rust MLIR GPU/AMDGPU/ROCDL module for {} ({}, Wave{})",
            chip,
            arch.family_name(),
            wave
        );
        out.push_str("module attributes {gpu.container_module} {\n");
        let _ = writeln!(
            out,
            "  gpu.module @selfware_amd_kernels [#rocdl.target<chip = \"{chip}\", features = \"{features}\">] {{"
        );

        emit_mlir_matvec_f32(&mut out, wave);
        emit_mlir_matvec_q8_0(&mut out, wave);
        emit_mlir_matvec_q4_0(&mut out, wave);
        emit_mlir_matvec_q4_k(&mut out, wave);
        emit_mlir_matvec_q6_k(&mut out, wave);
        emit_mlir_matvec_ptq1_0(&mut out, wave);
        emit_mlir_rmsnorm_f32(&mut out, wave);
        emit_mlir_silu_mul_f32(&mut out);
        emit_mlir_geglu_mul_f32(&mut out);
        if arch.supports_mfma() {
            emit_mlir_cdna_mfma_tile(&mut out, chip);
        }

        out.push_str("  }\n");
        out.push_str("}\n");
        out
    }

    fn emit_mlir_matvec_f32(out: &mut String, wave: u32) {
        let _ = write!(
            out,
            r#"
    gpu.func @matvec_f32(
        %weights: memref<?x?xf32>,
        %x: memref<?xf32>,
        %out: memref<?xf32>,
        %out_rows: index,
        %in_cols: index
    ) kernel {{
      %row = gpu.block_id x
      %lane = gpu.thread_id x
      %in_bounds = arith.cmpi ult, %row, %out_rows : index
      scf.if %in_bounds {{
        %c0_f32 = arith.constant 0.0 : f32
        %step = arith.constant {wave} : index
        %sum = scf.for %col = %lane to %in_cols step %step iter_args(%acc = %c0_f32) -> (f32) {{
          %wv = memref.load %weights[%row, %col] : memref<?x?xf32>
          %xv = memref.load %x[%col] : memref<?xf32>
          %next = math.fma %wv, %xv, %acc : f32
          scf.yield %next : f32
        }}
        %reduced = gpu.subgroup_reduce add %sum : (f32) -> (f32)
        %c0 = arith.constant 0 : index
        %is_lane0 = arith.cmpi eq, %lane, %c0 : index
        scf.if %is_lane0 {{
          memref.store %reduced, %out[%row] : memref<?xf32>
        }}
      }}
      gpu.return
    }}
"#
        );
    }

    fn emit_mlir_matvec_q8_0(out: &mut String, wave: u32) {
        let _ = write!(
            out,
            r#"
    // Q8_0 (34B / 32W) using rocdl.sdot4 (v_dot4_i32_i8) + gpu.subgroup_reduce
    gpu.func @matvec_q8_0(
        %w_scales: memref<?x?xf16>,
        %w_quants: memref<?x?x8xi32>,
        %x_scales: memref<?xf16>,
        %x_quants: memref<?x8xi32>,
        %out: memref<?xf32>,
        %out_rows: index,
        %n_blocks: index
    ) kernel {{
      %row = gpu.block_id x
      %lane = gpu.thread_id x
      %in_bounds = arith.cmpi ult, %row, %out_rows : index
      scf.if %in_bounds {{
        %c0_f32 = arith.constant 0.0 : f32
        %c0_i32 = arith.constant 0 : i32
        %c0 = arith.constant 0 : index
        %c1 = arith.constant 1 : index
        %c8 = arith.constant 8 : index
        %step = arith.constant {wave} : index
        %sum = scf.for %b = %lane to %n_blocks step %step iter_args(%acc = %c0_f32) -> (f32) {{
          %dw_h = memref.load %w_scales[%row, %b] : memref<?x?xf16>
          %dx_h = memref.load %x_scales[%b] : memref<?xf16>
          %dw = arith.extf %dw_h : f16 to f32
          %dx = arith.extf %dx_h : f16 to f32
          %scale = arith.mulf %dw, %dx : f32
          %idot = scf.for %g = %c0 to %c8 step %c1 iter_args(%iacc = %c0_i32) -> (i32) {{
            %wq = memref.load %w_quants[%row, %b, %g] : memref<?x?x8xi32>
            %xq = memref.load %x_quants[%b, %g] : memref<?x8xi32>
            %d4 = rocdl.sdot4 %wq, %xq, %iacc, false : i32
            scf.yield %d4 : i32
          }}
          %fdot = arith.sitofp %idot : i32 to f32
          %next = math.fma %fdot, %scale, %acc : f32
          scf.yield %next : f32
        }}
        %reduced = gpu.subgroup_reduce add %sum : (f32) -> (f32)
        %is_lane0 = arith.cmpi eq, %lane, %c0 : index
        scf.if %is_lane0 {{
          memref.store %reduced, %out[%row] : memref<?xf32>
        }}
      }}
      gpu.return
    }}
"#
        );
    }

    fn emit_mlir_matvec_q4_0(out: &mut String, wave: u32) {
        let _ = write!(
            out,
            r#"
    // Q4_0 (18B / 32W) nibble unpack + rocdl.sdot4 (v_dot4_i32_i8)
    gpu.func @matvec_q4_0(
        %w_scales: memref<?x?xf16>,
        %w_nibbles: memref<?x?x4xi32>,
        %x_scales: memref<?xf16>,
        %x_quants: memref<?x8xi32>,
        %out: memref<?xf32>,
        %out_rows: index,
        %n_blocks: index
    ) kernel {{
      %row = gpu.block_id x
      %lane = gpu.thread_id x
      %in_bounds = arith.cmpi ult, %row, %out_rows : index
      scf.if %in_bounds {{
        %c0_f32 = arith.constant 0.0 : f32
        %c0_i32 = arith.constant 0 : i32
        %c3_i32 = arith.constant 3 : i32
        %c4_i32 = arith.constant 4 : i32
        %mask_lo = arith.constant 252645135 : i32   // 0x0f0f0f0f
        %ones_i8 = arith.constant 16843009 : i32    // 0x01010101
        %c0 = arith.constant 0 : index
        %c1 = arith.constant 1 : index
        %c4 = arith.constant 4 : index
        %step = arith.constant {wave} : index
        %sum = scf.for %b = %lane to %n_blocks step %step iter_args(%acc = %c0_f32) -> (f32) {{
          %dw_h = memref.load %w_scales[%row, %b] : memref<?x?xf16>
          %dx_h = memref.load %x_scales[%b] : memref<?xf16>
          %scale = arith.mulf %dw_h, %dx_h : f16
          %scale_f32 = arith.extf %scale : f16 to f32
          %dot, %sumx = scf.for %g = %c0 to %c4 step %c1 iter_args(%dacc = %c0_i32, %sacc = %c0_i32) -> (i32, i32) {{
            %packed = memref.load %w_nibbles[%row, %b, %g] : memref<?x?x4xi32>
            %lo = arith.andi %packed, %mask_lo : i32
            %hi_shr = arith.shrui %packed, %c4_i32 : i32
            %hi = arith.andi %hi_shr, %mask_lo : i32
            %g_hi = arith.addi %g, %c4 : index
            %xlo = memref.load %x_quants[%b, %g] : memref<?x8xi32>
            %xhi = memref.load %x_quants[%b, %g_hi] : memref<?x8xi32>
            %d1 = rocdl.sdot4 %lo, %xlo, %dacc, false : i32
            %d2 = rocdl.sdot4 %hi, %xhi, %d1, false : i32
            %s1 = rocdl.sdot4 %ones_i8, %xlo, %sacc, false : i32
            %s2 = rocdl.sdot4 %ones_i8, %xhi, %s1, false : i32
            scf.yield %d2, %s2 : i32, i32
          }}
          %zp_corr = arith.shli %sumx, %c3_i32 : i32
          %centered = arith.subi %dot, %zp_corr : i32
          %fdot = arith.sitofp %centered : i32 to f32
          %next = math.fma %fdot, %scale_f32, %acc : f32
          scf.yield %next : f32
        }}
        %reduced = gpu.subgroup_reduce add %sum : (f32) -> (f32)
        %is_lane0 = arith.cmpi eq, %lane, %c0 : index
        scf.if %is_lane0 {{
          memref.store %reduced, %out[%row] : memref<?xf32>
        }}
      }}
      gpu.return
    }}
"#
        );
    }

    fn emit_mlir_matvec_q4_k(out: &mut String, wave: u32) {
        let _ = write!(
            out,
            r#"
    // Q4_K (144B / 256W superblock: 2B f16 d, 2B f16 dmin, 12B packed 6-bit scales/mins, 128B qs)
    // Matches host `dequantize_q4_k_block`: 4 x 64-element groups where low nibbles map to
    // elements `64*j..64*j+32` with `(d0, dm0)` and high nibbles map to `64*j+32..64*j+64`
    // with `(d1, dm1)`.
    gpu.func @matvec_q4_k(
        %w_bytes: memref<?x?x144xi8>,
        %x: memref<?xf32>,
        %out: memref<?xf32>,
        %out_rows: index,
        %n_blocks: index
    ) kernel {{
      %row = gpu.block_id x
      %lane = gpu.thread_id x
      %in_bounds = arith.cmpi ult, %row, %out_rows : index
      scf.if %in_bounds {{
        %c0_f32 = arith.constant 0.0 : f32
        %c0 = arith.constant 0 : index
        %c1 = arith.constant 1 : index
        %c2 = arith.constant 2 : index
        %c3 = arith.constant 3 : index
        %c4 = arith.constant 4 : index
        %c16 = arith.constant 16 : index
        %c32 = arith.constant 32 : index
        %c64 = arith.constant 64 : index
        %c256 = arith.constant 256 : index
        %c8_i16 = arith.constant 8 : i16
        %mask15 = arith.constant 15 : i32
        %mask63 = arith.constant 63 : i32
        %c4_i32 = arith.constant 4 : i32
        %c6_i32 = arith.constant 6 : i32
        %step = arith.constant {wave} : index
        %sum = scf.for %b = %lane to %n_blocks step %step iter_args(%acc = %c0_f32) -> (f32) {{
          // Decode little-endian f16 superblock scale `d` (bytes 0..2) and `dmin` (bytes 2..4)
          %d_lo_i8 = memref.load %w_bytes[%row, %b, %c0] : memref<?x?x144xi8>
          %d_hi_i8 = memref.load %w_bytes[%row, %b, %c1] : memref<?x?x144xi8>
          %d_lo = arith.extui %d_lo_i8 : i8 to i16
          %d_hi = arith.extui %d_hi_i8 : i8 to i16
          %d_hi_sh = arith.shli %d_hi, %c8_i16 : i16
          %d_bits = arith.ori %d_lo, %d_hi_sh : i16
          %d_f16 = arith.bitcast %d_bits : i16 to f16
          %d = arith.extf %d_f16 : f16 to f32

          %dm_lo_i8 = memref.load %w_bytes[%row, %b, %c2] : memref<?x?x144xi8>
          %dm_hi_i8 = memref.load %w_bytes[%row, %b, %c3] : memref<?x?x144xi8>
          %dm_lo = arith.extui %dm_lo_i8 : i8 to i16
          %dm_hi = arith.extui %dm_hi_i8 : i8 to i16
          %dm_hi_sh = arith.shli %dm_hi, %c8_i16 : i16
          %dm_bits = arith.ori %dm_lo, %dm_hi_sh : i16
          %dm_f16 = arith.bitcast %dm_bits : i16 to f16
          %dmin = arith.extf %dm_f16 : f16 to f32

          %base_x = arith.muli %b, %c256 : index
          // 4 x 64-element groups (256 weights total)
          %bsum = scf.for %j = %c0 to %c4 step %c1 iter_args(%jacc = %c0_f32) -> (f32) {{
            %is0 = arith.muli %j, %c2 : index
            %is1 = arith.addi %is0, %c1 : index
            %is_lo_half = arith.cmpi ult, %j, %c2 : index
            %s0_i, %m0_i, %s1_i, %m1_i = scf.if %is_lo_half -> (i32, i32, i32, i32) {{
              // j < 2 -> subblocks 0..3: sc[is] & 63, sc[is + 4] & 63 (offset +4 in block)
              %sc0_off = arith.addi %is0, %c4 : index
              %sc1_off = arith.addi %is1, %c4 : index
              %mn0_off = arith.addi %sc0_off, %c4 : index
              %mn1_off = arith.addi %sc1_off, %c4 : index
              %b_s0 = memref.load %w_bytes[%row, %b, %sc0_off] : memref<?x?x144xi8>
              %b_m0 = memref.load %w_bytes[%row, %b, %mn0_off] : memref<?x?x144xi8>
              %b_s1 = memref.load %w_bytes[%row, %b, %sc1_off] : memref<?x?x144xi8>
              %b_m1 = memref.load %w_bytes[%row, %b, %mn1_off] : memref<?x?x144xi8>
              %e_s0 = arith.extui %b_s0 : i8 to i32
              %e_m0 = arith.extui %b_m0 : i8 to i32
              %e_s1 = arith.extui %b_s1 : i8 to i32
              %e_m1 = arith.extui %b_m1 : i8 to i32
              %r_s0 = arith.andi %e_s0, %mask63 : i32
              %r_m0 = arith.andi %e_m0, %mask63 : i32
              %r_s1 = arith.andi %e_s1, %mask63 : i32
              %r_m1 = arith.andi %e_m1, %mask63 : i32
              scf.yield %r_s0, %r_m0, %r_s1, %r_m1 : i32, i32, i32, i32
            }} else {{
              // j >= 2 -> subblocks 4..7: 4 low bits from sc[is+4] | 2 high bits from sc[is-4]/sc[is]
              // Note: sc[0..12] starts at byte offset 4, so sc[is-4] is at offset `is`,
              // sc[is] is at offset `is+4`, and sc[is+4] is at offset `is+8`.
              %hi_m0_off = arith.addi %is0, %c4 : index
              %hi_m1_off = arith.addi %is1, %c4 : index
              %lo_0_off = arith.addi %hi_m0_off, %c4 : index
              %lo_1_off = arith.addi %hi_m1_off, %c4 : index

              %b_hs0 = memref.load %w_bytes[%row, %b, %is0] : memref<?x?x144xi8>
              %b_hs1 = memref.load %w_bytes[%row, %b, %is1] : memref<?x?x144xi8>
              %b_hm0 = memref.load %w_bytes[%row, %b, %hi_m0_off] : memref<?x?x144xi8>
              %b_hm1 = memref.load %w_bytes[%row, %b, %hi_m1_off] : memref<?x?x144xi8>
              %b_lo0 = memref.load %w_bytes[%row, %b, %lo_0_off] : memref<?x?x144xi8>
              %b_lo1 = memref.load %w_bytes[%row, %b, %lo_1_off] : memref<?x?x144xi8>

              %hs0 = arith.extui %b_hs0 : i8 to i32
              %hs1 = arith.extui %b_hs1 : i8 to i32
              %hm0 = arith.extui %b_hm0 : i8 to i32
              %hm1 = arith.extui %b_hm1 : i8 to i32
              %lo0 = arith.extui %b_lo0 : i8 to i32
              %lo1 = arith.extui %b_lo1 : i8 to i32

              %s0_lo = arith.andi %lo0, %mask15 : i32
              %s0_hi_shift = arith.shrui %hs0, %c6_i32 : i32
              %s0_hi_pos = arith.shli %s0_hi_shift, %c4_i32 : i32
              %r_s0 = arith.ori %s0_lo, %s0_hi_pos : i32

              %m0_lo = arith.shrui %lo0, %c4_i32 : i32
              %m0_hi_shift = arith.shrui %hm0, %c6_i32 : i32
              %m0_hi_pos = arith.shli %m0_hi_shift, %c4_i32 : i32
              %r_m0 = arith.ori %m0_lo, %m0_hi_pos : i32

              %s1_lo = arith.andi %lo1, %mask15 : i32
              %s1_hi_shift = arith.shrui %hs1, %c6_i32 : i32
              %s1_hi_pos = arith.shli %s1_hi_shift, %c4_i32 : i32
              %r_s1 = arith.ori %s1_lo, %s1_hi_pos : i32

              %m1_lo = arith.shrui %lo1, %c4_i32 : i32
              %m1_hi_shift = arith.shrui %hm1, %c6_i32 : i32
              %m1_hi_pos = arith.shli %m1_hi_shift, %c4_i32 : i32
              %r_m1 = arith.ori %m1_lo, %m1_hi_pos : i32
              scf.yield %r_s0, %r_m0, %r_s1, %r_m1 : i32, i32, i32, i32
            }}

            %s0_f = arith.uitofp %s0_i : i32 to f32
            %m0_f = arith.uitofp %m0_i : i32 to f32
            %s1_f = arith.uitofp %s1_i : i32 to f32
            %m1_f = arith.uitofp %m1_i : i32 to f32
            %d0 = arith.mulf %d, %s0_f : f32
            %dm0 = arith.mulf %dmin, %m0_f : f32
            %d1 = arith.mulf %d, %s1_f : f32
            %dm1 = arith.mulf %dmin, %m1_f : f32

            %q_grp = arith.muli %j, %c32 : index
            %q_base = arith.addi %c16, %q_grp : index
            %x_grp_off = arith.muli %j, %c64 : index
            %x_grp = arith.addi %base_x, %x_grp_off : index

            %gsum = scf.for %l = %c0 to %c32 step %c1 iter_args(%lacc = %jacc) -> (f32) {{
              %q_off = arith.addi %q_base, %l : index
              %qb_i8 = memref.load %w_bytes[%row, %b, %q_off] : memref<?x?x144xi8>
              %qb = arith.extui %qb_i8 : i8 to i32
              %qlo = arith.andi %qb, %mask15 : i32
              %qhi = arith.shrui %qb, %c4_i32 : i32
              %flo = arith.uitofp %qlo : i32 to f32
              %fhi = arith.uitofp %qhi : i32 to f32
              %p0 = arith.mulf %d0, %flo : f32
              %w0 = arith.subf %p0, %dm0 : f32
              %p1 = arith.mulf %d1, %fhi : f32
              %w1 = arith.subf %p1, %dm1 : f32
              %xi0 = arith.addi %x_grp, %l : index
              %xi1 = arith.addi %xi0, %c32 : index
              %x0 = memref.load %x[%xi0] : memref<?xf32>
              %x1 = memref.load %x[%xi1] : memref<?xf32>
              %t0 = math.fma %w0, %x0, %lacc : f32
              %t1 = math.fma %w1, %x1, %t0 : f32
              scf.yield %t1 : f32
            }}
            scf.yield %gsum : f32
          }}
          %next = arith.addf %acc, %bsum : f32
          scf.yield %next : f32
        }}
        %reduced = gpu.subgroup_reduce add %sum : (f32) -> (f32)
        %is_lane0 = arith.cmpi eq, %lane, %c0 : index
        scf.if %is_lane0 {{
          memref.store %reduced, %out[%row] : memref<?xf32>
        }}
      }}
      gpu.return
    }}
"#
        );
    }

    fn emit_mlir_matvec_q6_k(out: &mut String, wave: u32) {
        let _ = write!(
            out,
            r#"
    // Q6_K (210B / 256W superblock: 128B ql + 64B qh + 16B i8 scales + 2B f16 d)
    // Matches host `dequantize_q6_k_block`: 2 halves x 32 lanes x 4-way ql/qh split
    // (`q1..q4` from `ql[l]`, `ql[l+32]`, and 2-bit pairs of `qh[l]`) scaled by `d * scales[]`.
    gpu.func @matvec_q6_k(
        %w_bytes: memref<?x?x210xi8>,
        %x: memref<?xf32>,
        %out: memref<?xf32>,
        %out_rows: index,
        %n_blocks: index
    ) kernel {{
      %row = gpu.block_id x
      %lane = gpu.thread_id x
      %in_bounds = arith.cmpi ult, %row, %out_rows : index
      scf.if %in_bounds {{
        %c0_f32 = arith.constant 0.0 : f32
        %c0 = arith.constant 0 : index
        %c1 = arith.constant 1 : index
        %c2 = arith.constant 2 : index
        %c4 = arith.constant 4 : index
        %c6 = arith.constant 6 : index
        %c8 = arith.constant 8 : index
        %c16 = arith.constant 16 : index
        %c32 = arith.constant 32 : index
        %c64 = arith.constant 64 : index
        %c96 = arith.constant 96 : index
        %c128 = arith.constant 128 : index
        %c192 = arith.constant 192 : index
        %c208 = arith.constant 208 : index
        %c209 = arith.constant 209 : index
        %c256 = arith.constant 256 : index
        %c8_i16 = arith.constant 8 : i16
        %c32_i32 = arith.constant 32 : i32
        %mask15 = arith.constant 15 : i32
        %mask3 = arith.constant 3 : i32
        %c2_i32 = arith.constant 2 : i32
        %c4_i32 = arith.constant 4 : i32
        %c6_i32 = arith.constant 6 : i32
        %step = arith.constant {wave} : index
        %sum = scf.for %b = %lane to %n_blocks step %step iter_args(%acc = %c0_f32) -> (f32) {{
          // Decode little-endian f16 superblock scale `d` at bytes 208..210
          %d_lo_i8 = memref.load %w_bytes[%row, %b, %c208] : memref<?x?x210xi8>
          %d_hi_i8 = memref.load %w_bytes[%row, %b, %c209] : memref<?x?x210xi8>
          %d_lo = arith.extui %d_lo_i8 : i8 to i16
          %d_hi = arith.extui %d_hi_i8 : i8 to i16
          %d_hi_sh = arith.shli %d_hi, %c8_i16 : i16
          %d_bits = arith.ori %d_lo, %d_hi_sh : i16
          %d_f16 = arith.bitcast %d_bits : i16 to f16
          %d = arith.extf %d_f16 : f16 to f32

          %base_x = arith.muli %b, %c256 : index
          // 2 halves x 128 weights = 256 weights total
          %bsum = scf.for %half = %c0 to %c2 step %c1 iter_args(%hacc = %c0_f32) -> (f32) {{
            %ql_base = arith.muli %half, %c64 : index
            %qh_off_h = arith.muli %half, %c32 : index
            %qh_base = arith.addi %c128, %qh_off_h : index
            %sc_off_h = arith.muli %half, %c8 : index
            %sc_base = arith.addi %c192, %sc_off_h : index
            %x_off_h = arith.muli %half, %c128 : index
            %x_half = arith.addi %base_x, %x_off_h : index

            %lsum = scf.for %l = %c0 to %c32 step %c1 iter_args(%lacc = %hacc) -> (f32) {{
              %is = arith.divui %l, %c16 : index
              %ql0_off = arith.addi %ql_base, %l : index
              %ql1_off = arith.addi %ql0_off, %c32 : index
              %qh_off = arith.addi %qh_base, %l : index

              %ql0_i8 = memref.load %w_bytes[%row, %b, %ql0_off] : memref<?x?x210xi8>
              %ql1_i8 = memref.load %w_bytes[%row, %b, %ql1_off] : memref<?x?x210xi8>
              %qh_i8 = memref.load %w_bytes[%row, %b, %qh_off] : memref<?x?x210xi8>
              %ql0 = arith.extui %ql0_i8 : i8 to i32
              %ql1 = arith.extui %ql1_i8 : i8 to i32
              %qh = arith.extui %qh_i8 : i8 to i32

              // 4-way 6-bit reconstruction (`q1..q4` in [-32, 31])
              %lo1 = arith.andi %ql0, %mask15 : i32
              %hi1_m = arith.andi %qh, %mask3 : i32
              %hi1_sh = arith.shli %hi1_m, %c4_i32 : i32
              %q1_u = arith.ori %lo1, %hi1_sh : i32
              %q1_s = arith.subi %q1_u, %c32_i32 : i32

              %lo2 = arith.andi %ql1, %mask15 : i32
              %qh_s2 = arith.shrui %qh, %c2_i32 : i32
              %hi2_m = arith.andi %qh_s2, %mask3 : i32
              %hi2_sh = arith.shli %hi2_m, %c4_i32 : i32
              %q2_u = arith.ori %lo2, %hi2_sh : i32
              %q2_s = arith.subi %q2_u, %c32_i32 : i32

              %lo3 = arith.shrui %ql0, %c4_i32 : i32
              %qh_s4 = arith.shrui %qh, %c4_i32 : i32
              %hi3_m = arith.andi %qh_s4, %mask3 : i32
              %hi3_sh = arith.shli %hi3_m, %c4_i32 : i32
              %q3_u = arith.ori %lo3, %hi3_sh : i32
              %q3_s = arith.subi %q3_u, %c32_i32 : i32

              %lo4 = arith.shrui %ql1, %c4_i32 : i32
              %qh_s6 = arith.shrui %qh, %c6_i32 : i32
              %hi4_m = arith.andi %qh_s6, %mask3 : i32
              %hi4_sh = arith.shli %hi4_m, %c4_i32 : i32
              %q4_u = arith.ori %lo4, %hi4_sh : i32
              %q4_s = arith.subi %q4_u, %c32_i32 : i32

              %sc0_off = arith.addi %sc_base, %is : index
              %sc2_off = arith.addi %sc0_off, %c2 : index
              %sc4_off = arith.addi %sc0_off, %c4 : index
              %sc6_off = arith.addi %sc0_off, %c6 : index
              %sc0_i8 = memref.load %w_bytes[%row, %b, %sc0_off] : memref<?x?x210xi8>
              %sc2_i8 = memref.load %w_bytes[%row, %b, %sc2_off] : memref<?x?x210xi8>
              %sc4_i8 = memref.load %w_bytes[%row, %b, %sc4_off] : memref<?x?x210xi8>
              %sc6_i8 = memref.load %w_bytes[%row, %b, %sc6_off] : memref<?x?x210xi8>
              %sc0_f = arith.sitofp %sc0_i8 : i8 to f32
              %sc2_f = arith.sitofp %sc2_i8 : i8 to f32
              %sc4_f = arith.sitofp %sc4_i8 : i8 to f32
              %sc6_f = arith.sitofp %sc6_i8 : i8 to f32

              %q1_f = arith.sitofp %q1_s : i32 to f32
              %q2_f = arith.sitofp %q2_s : i32 to f32
              %q3_f = arith.sitofp %q3_s : i32 to f32
              %q4_f = arith.sitofp %q4_s : i32 to f32

              %ds0 = arith.mulf %d, %sc0_f : f32
              %ds2 = arith.mulf %d, %sc2_f : f32
              %ds4 = arith.mulf %d, %sc4_f : f32
              %ds6 = arith.mulf %d, %sc6_f : f32
              %w1 = arith.mulf %ds0, %q1_f : f32
              %w2 = arith.mulf %ds2, %q2_f : f32
              %w3 = arith.mulf %ds4, %q3_f : f32
              %w4 = arith.mulf %ds6, %q4_f : f32

              %xi1 = arith.addi %x_half, %l : index
              %xi2 = arith.addi %xi1, %c32 : index
              %xi3 = arith.addi %xi1, %c64 : index
              %xi4 = arith.addi %xi1, %c96 : index
              %x1 = memref.load %x[%xi1] : memref<?xf32>
              %x2 = memref.load %x[%xi2] : memref<?xf32>
              %x3 = memref.load %x[%xi3] : memref<?xf32>
              %x4 = memref.load %x[%xi4] : memref<?xf32>

              %t1 = math.fma %w1, %x1, %lacc : f32
              %t2 = math.fma %w2, %x2, %t1 : f32
              %t3 = math.fma %w3, %x3, %t2 : f32
              %t4 = math.fma %w4, %x4, %t3 : f32
              scf.yield %t4 : f32
            }}
            scf.yield %lsum : f32
          }}
          %next = arith.addf %acc, %bsum : f32
          scf.yield %next : f32
        }}
        %reduced = gpu.subgroup_reduce add %sum : (f32) -> (f32)
        %is_lane0 = arith.cmpi eq, %lane, %c0 : index
        scf.if %is_lane0 {{
          memref.store %reduced, %out[%row] : memref<?xf32>
        }}
      }}
      gpu.return
    }}
"#
        );
    }

    fn emit_mlir_matvec_ptq1_0(out: &mut String, wave: u32) {
        let _ = write!(
            out,
            r#"
    // PTQ1_0 (GGUF ID 143, 28B / 128W): Ternary-Bonsai-2.5-27B branchless trit unpack
    // Covers all 3 staged digit-major planes: qs[0..16] (80W), qs[16..24] (40W), qh[0..2] (8W).
    gpu.func @matvec_ptq1_0(
        %w_bytes: memref<?x?x28xi8>,
        %w_scales: memref<?x?xf16>,
        %x: memref<?xf32>,
        %out: memref<?xf32>,
        %out_rows: index,
        %n_blocks: index
    ) kernel {{
      %row = gpu.block_id x
      %lane = gpu.thread_id x
      %in_bounds = arith.cmpi ult, %row, %out_rows : index
      scf.if %in_bounds {{
        %c0_f32 = arith.constant 0.0 : f32
        %c0 = arith.constant 0 : index
        %c1 = arith.constant 1 : index
        %c2 = arith.constant 2 : index
        %c4 = arith.constant 4 : index
        %c5 = arith.constant 5 : index
        %c8 = arith.constant 8 : index
        %c16 = arith.constant 16 : index
        %c24 = arith.constant 24 : index
        %c80 = arith.constant 80 : index
        %c120 = arith.constant 120 : index
        %c128 = arith.constant 128 : index
        %c3_i32 = arith.constant 3 : i32
        %c8_i32 = arith.constant 8 : i32
        %c1_i32 = arith.constant 1 : i32
        %c255_i32 = arith.constant 255 : i32
        %step = arith.constant {wave} : index
        %sum = scf.for %b = %lane to %n_blocks step %step iter_args(%acc = %c0_f32) -> (f32) {{
          %d_h = memref.load %w_scales[%row, %b] : memref<?x?xf16>
          %d = arith.extf %d_h : f16 to f32
          %xbase = arith.muli %b, %c128 : index
          // Stage 1: qs[0..16], 5 trits/byte, stride 16 -> elements 0..80
          %s1 = scf.for %i = %c0 to %c16 step %c1 iter_args(%bacc = %c0_f32) -> (f32) {{
            %b_i8 = memref.load %w_bytes[%row, %b, %i] : memref<?x?x28xi8>
            %b0 = arith.extui %b_i8 : i8 to i32
            %res_acc, %_rem = scf.for %m = %c0 to %c5 step %c1 iter_args(%macc = %bacc, %cur = %b0) -> (f32, i32) {{
              %prod = arith.muli %cur, %c3_i32 : i32
              %dig = arith.shrui %prod, %c8_i32 : i32
              %trit_i = arith.subi %dig, %c1_i32 : i32
              %next_cur = arith.andi %prod, %c255_i32 : i32
              %trit_f = arith.sitofp %trit_i : i32 to f32
              %m16 = arith.muli %m, %c16 : index
              %idx_off = arith.addi %m16, %i : index
              %xi = arith.addi %xbase, %idx_off : index
              %xv = memref.load %x[%xi] : memref<?xf32>
              %next_macc = math.fma %trit_f, %xv, %macc : f32
              scf.yield %next_macc, %next_cur : f32, i32
            }}
            scf.yield %res_acc : f32
          }}
          // Stage 2: qs[16..24], 5 trits/byte, stride 8 -> elements 80..120
          %s2 = scf.for %i = %c0 to %c8 step %c1 iter_args(%bacc = %s1) -> (f32) {{
            %boff2 = arith.addi %c16, %i : index
            %b_i8 = memref.load %w_bytes[%row, %b, %boff2] : memref<?x?x28xi8>
            %b0 = arith.extui %b_i8 : i8 to i32
            %res_acc, %_rem = scf.for %m = %c0 to %c5 step %c1 iter_args(%macc = %bacc, %cur = %b0) -> (f32, i32) {{
              %prod = arith.muli %cur, %c3_i32 : i32
              %dig = arith.shrui %prod, %c8_i32 : i32
              %trit_i = arith.subi %dig, %c1_i32 : i32
              %next_cur = arith.andi %prod, %c255_i32 : i32
              %trit_f = arith.sitofp %trit_i : i32 to f32
              %m8 = arith.muli %m, %c8 : index
              %tmp_off = arith.addi %m8, %i : index
              %idx_off = arith.addi %c80, %tmp_off : index
              %xi = arith.addi %xbase, %idx_off : index
              %xv = memref.load %x[%xi] : memref<?xf32>
              %next_macc = math.fma %trit_f, %xv, %macc : f32
              scf.yield %next_macc, %next_cur : f32, i32
            }}
            scf.yield %res_acc : f32
          }}
          // Stage 3: qh[0..2] (bytes 24..26), 4 trits/byte, stride 2 -> elements 120..128
          %s3 = scf.for %i = %c0 to %c2 step %c1 iter_args(%bacc = %s2) -> (f32) {{
            %boff3 = arith.addi %c24, %i : index
            %b_i8 = memref.load %w_bytes[%row, %b, %boff3] : memref<?x?x28xi8>
            %b0 = arith.extui %b_i8 : i8 to i32
            %res_acc, %_rem = scf.for %m = %c0 to %c4 step %c1 iter_args(%macc = %bacc, %cur = %b0) -> (f32, i32) {{
              %prod = arith.muli %cur, %c3_i32 : i32
              %dig = arith.shrui %prod, %c8_i32 : i32
              %trit_i = arith.subi %dig, %c1_i32 : i32
              %next_cur = arith.andi %prod, %c255_i32 : i32
              %trit_f = arith.sitofp %trit_i : i32 to f32
              %m2 = arith.muli %m, %c2 : index
              %tmp_off = arith.addi %m2, %i : index
              %idx_off = arith.addi %c120, %tmp_off : index
              %xi = arith.addi %xbase, %idx_off : index
              %xv = memref.load %x[%xi] : memref<?xf32>
              %next_macc = math.fma %trit_f, %xv, %macc : f32
              scf.yield %next_macc, %next_cur : f32, i32
            }}
            scf.yield %res_acc : f32
          }}
          %next = math.fma %s3, %d, %acc : f32
          scf.yield %next : f32
        }}
        %reduced = gpu.subgroup_reduce add %sum : (f32) -> (f32)
        %is_lane0 = arith.cmpi eq, %lane, %c0 : index
        scf.if %is_lane0 {{
          memref.store %reduced, %out[%row] : memref<?xf32>
        }}
      }}
      gpu.return
    }}
"#
        );
    }

    fn emit_mlir_rmsnorm_f32(out: &mut String, wave: u32) {
        let _ = write!(
            out,
            r#"
    gpu.func @rmsnorm_f32(
        %x: memref<?xf32>,
        %weight: memref<?xf32>,
        %out: memref<?xf32>,
        %dim: index,
        %eps: f32
    ) kernel {{
      %lane = gpu.thread_id x
      %c0_f32 = arith.constant 0.0 : f32
      %step = arith.constant {wave} : index
      %ss_lane = scf.for %i = %lane to %dim step %step iter_args(%acc = %c0_f32) -> (f32) {{
        %v = memref.load %x[%i] : memref<?xf32>
        %next = math.fma %v, %v, %acc : f32
        scf.yield %next : f32
      }}
      %ss = gpu.subgroup_reduce add %ss_lane : (f32) -> (f32)
      %dim_i64 = arith.index_cast %dim : index to i64
      %dim_f32 = arith.uitofp %dim_i64 : i64 to f32
      %mean = arith.divf %ss, %dim_f32 : f32
      %var = arith.addf %mean, %eps : f32
      %inv_rms = math.rsqrt %var : f32
      scf.for %i = %lane to %dim step %step {{
        %xv = memref.load %x[%i] : memref<?xf32>
        %wv = memref.load %weight[%i] : memref<?xf32>
        %scaled = arith.mulf %xv, %inv_rms : f32
        %res = arith.mulf %scaled, %wv : f32
        memref.store %res, %out[%i] : memref<?xf32>
      }}
      gpu.return
    }}
"#
        );
    }

    fn emit_mlir_silu_mul_f32(out: &mut String) {
        out.push_str(
            r#"
    gpu.func @silu_mul_f32(
        %gate: memref<?xf32>,
        %up: memref<?xf32>,
        %out: memref<?xf32>,
        %dim: index
    ) kernel {
      %bid = gpu.block_id x
      %bdim = gpu.block_dim x
      %tid = gpu.thread_id x
      %base = arith.muli %bid, %bdim : index
      %i = arith.addi %base, %tid : index
      %ok = arith.cmpi ult, %i, %dim : index
      scf.if %ok {
        %c1 = arith.constant 1.0 : f32
        %g = memref.load %gate[%i] : memref<?xf32>
        %u = memref.load %up[%i] : memref<?xf32>
        %neg_g = arith.negf %g : f32
        %exp_ng = math.exp %neg_g : f32
        %denom = arith.addf %c1, %exp_ng : f32
        %silu = arith.divf %g, %denom : f32
        %res = arith.mulf %silu, %u : f32
        memref.store %res, %out[%i] : memref<?xf32>
      }
      gpu.return
    }
"#,
        );
    }

    fn emit_mlir_geglu_mul_f32(out: &mut String) {
        out.push_str(
            r#"
    gpu.func @geglu_mul_f32(
        %gate: memref<?xf32>,
        %up: memref<?xf32>,
        %out: memref<?xf32>,
        %dim: index
    ) kernel {
      %bid = gpu.block_id x
      %bdim = gpu.block_dim x
      %tid = gpu.thread_id x
      %base = arith.muli %bid, %bdim : index
      %i = arith.addi %base, %tid : index
      %ok = arith.cmpi ult, %i, %dim : index
      scf.if %ok {
        %c_half = arith.constant 0.5 : f32
        %c1 = arith.constant 1.0 : f32
        %c_coeff = arith.constant 0.044715 : f32
        %c_s2pi = arith.constant 0.7978845608 : f32
        %g = memref.load %gate[%i] : memref<?xf32>
        %u = memref.load %up[%i] : memref<?xf32>
        %g2 = arith.mulf %g, %g : f32
        %g3 = arith.mulf %g2, %g : f32
        %inner = math.fma %g3, %c_coeff, %g : f32
        %z = arith.mulf %inner, %c_s2pi : f32
        %th = math.tanh %z : f32
        %one_p = arith.addf %c1, %th : f32
        %hg = arith.mulf %c_half, %g : f32
        %gelu = arith.mulf %hg, %one_p : f32
        %res = arith.mulf %gelu, %u : f32
        memref.store %res, %out[%i] : memref<?xf32>
      }
      gpu.return
    }
"#,
        );
    }

    fn emit_mlir_cdna_mfma_tile(out: &mut String, chip: &str) {
        let _ = write!(
            out,
            r#"
    // CDNA ({chip}) 16x16x16 FP16 matrix-core tile lowered via amdgpu.mfma
    gpu.func @matvec_mfma_f16_tile(
        %a_tile: memref<16x16xf16>,
        %b_tile: memref<16x16xf16>,
        %c_out: memref<16x16xf32>
    ) kernel {{
      %lane = gpu.thread_id x
      %c0 = arith.constant 0 : index
      %va = vector.load %a_tile[%c0, %c0] : memref<16x16xf16>, vector<4xf16>
      %vb = vector.load %b_tile[%c0, %c0] : memref<16x16xf16>, vector<4xf16>
      %vc = arith.constant dense<0.0> : vector<4xf32>
      %res = amdgpu.mfma %va * %vb + %vc {{m = 16 : i32, n = 16 : i32, k = 16 : i32, blocks = 1 : i32}} : vector<4xf16>, vector<4xf16>, vector<4xf32>
      %c16 = arith.constant 16 : index
      %r = arith.remui %lane, %c16 : index
      vector.store %res, %c_out[%r, %c0] : memref<16x16xf32>, vector<4xf32>
      gpu.return
    }}
"#
        );
    }

    /// Pure-Rust structural validator for emitted MLIR GPU modules.
    pub fn validate_mlir(mlir: &str) -> Result<MlirValidationReport> {
        ensure!(
            mlir.contains("module attributes {gpu.container_module}"),
            "MLIR module missing `gpu.container_module` container attribute"
        );
        ensure!(
            mlir.contains("gpu.module @selfware_amd_kernels"),
            "MLIR module missing `gpu.module @selfware_amd_kernels`"
        );

        let mut brace_depth = 0i32;
        let mut target_chip = None;
        let mut kernel_names = Vec::new();
        let mut subgroup_reduce_count = 0usize;
        let mut sdot4_count = 0usize;
        let mut mfma_count = 0usize;
        let mut scf_for_count = 0usize;
        let mut gpu_return_count = 0usize;

        for (idx, line) in mlir.lines().enumerate() {
            let line_no = idx + 1;
            let trimmed = line.split("//").next().unwrap_or("").trim();
            if trimmed.is_empty() {
                continue;
            }
            for ch in trimmed.chars() {
                match ch {
                    '{' => brace_depth += 1,
                    '}' => {
                        brace_depth -= 1;
                        ensure!(
                            brace_depth >= 0,
                            "MLIR line {line_no}: unmatched closing brace"
                        );
                    }
                    _ => {}
                }
            }
            if let Some(pos) = trimmed.find("chip = \"") {
                let rest = &trimmed[pos + 8..];
                if let Some(end) = rest.find('"') {
                    target_chip = Some(rest[..end].to_string());
                }
            }
            if let Some(rest) = trimmed.strip_prefix("gpu.func @") {
                if let Some(name) = rest.split('(').next() {
                    kernel_names.push(name.trim().to_string());
                }
            }
            if trimmed.contains("gpu.subgroup_reduce add") {
                subgroup_reduce_count += 1;
            }
            if trimmed.contains("rocdl.sdot4") {
                sdot4_count += 1;
            }
            if trimmed.contains("amdgpu.mfma") {
                mfma_count += 1;
            }
            if trimmed.contains("scf.for ") {
                scf_for_count += 1;
            }
            if trimmed == "gpu.return" {
                gpu_return_count += 1;
            }
        }

        ensure!(
            brace_depth == 0,
            "unbalanced braces in MLIR module (final depth {brace_depth})"
        );
        let target_chip =
            target_chip.ok_or_else(|| anyhow::anyhow!("MLIR module missing #rocdl.target chip"))?;
        if kernel_names.is_empty() {
            bail!("MLIR module defines zero gpu.func kernels");
        }
        ensure!(
            gpu_return_count == kernel_names.len(),
            "MLIR kernel count ({}) does not match gpu.return count ({gpu_return_count})",
            kernel_names.len()
        );

        Ok(MlirValidationReport {
            target_chip,
            kernel_names,
            subgroup_reduce_count,
            sdot4_count,
            mfma_count,
            scf_for_count,
        })
    }
}

// ============================================================================
// Pure-Rust AMDGCN LLVM IR Emitter (`target triple = "amdgcn-amd-amdhsa"`)
// ============================================================================

/// Pure-Rust AMDGCN LLVM IR emitter generating directly-compilable
/// `amdgcn-amd-amdhsa` bitcode text for `llc -march=amdgcn -mcpu=gfxXXXX`.
///
/// Uses native AMDGCN hardware intrinsics:
/// - `@llvm.amdgcn.sdot4` (`v_dot4_i32_i8` / `v_dot4c_i32_i8`)
/// - `@llvm.amdgcn.ds.swizzle` (butterfly XOR wavefront reductions)
/// - `@llvm.amdgcn.readlane` (Wave64 cross-half combine + scalar broadcast)
/// - `@llvm.fma.f32` (`v_fma_f32`)
pub mod amdgcn_llvm_emitter {
    use super::AmdGpuArch;
    use std::fmt::Write as _;

    /// Canonical AMDGPU HSA 64-bit LLVM data layout.
    pub const AMDGCN_DATA_LAYOUT: &str = "e-p:64:64-p1:64:64-p2:32:32-p3:32:32-p4:64:64-p5:32:32-p6:32:32-i64:64-v16:16-v24:32-v32:32-v48:64-v96:128-v192:256-v256:256-v512:512-v1024:1024-v2048:2048-n32:64-S32-A5-G1-ni:7";

    /// Emit a complete `amdgcn-amd-amdhsa` LLVM IR module (opaque pointers,
    /// compatible with LLVM 14 `--opaque-pointers` and LLVM 15–20 natively)
    /// containing all core Selfware inference kernels for `arch`.
    pub fn emit_amdgcn_llvm_ir(arch: AmdGpuArch) -> String {
        let wave = arch.wavefront_size();
        let mut out = String::with_capacity(28 * 1024);

        let _ = writeln!(
            out,
            "; Selfware pure-Rust AMDGCN LLVM IR module for {} ({}, Wave{})",
            arch.gcn_arch_name(),
            arch.family_name(),
            wave
        );
        let _ = writeln!(out, "target datalayout = \"{AMDGCN_DATA_LAYOUT}\"");
        out.push_str("target triple = \"amdgcn-amd-amdhsa\"\n\n");

        out.push_str(
            r#"declare i32 @llvm.amdgcn.workgroup.id.x()
declare i32 @llvm.amdgcn.workitem.id.x()
declare i32 @llvm.amdgcn.ds.swizzle(i32, i32)
declare i32 @llvm.amdgcn.readlane(i32, i32)
declare i32 @llvm.amdgcn.sdot4(i32, i32, i32, i1)
declare float @llvm.fma.f32(float, float, float)
declare float @llvm.sqrt.f32(float)
declare float @llvm.exp2.f32(float)

"#,
        );

        emit_wave_reduce_helper(&mut out, wave);
        emit_llvm_matvec_f32(&mut out, wave);
        emit_llvm_matvec_q8_0(&mut out, wave);
        emit_llvm_matvec_q4_0(&mut out, wave);
        emit_llvm_matvec_ptq1_0(&mut out, wave);
        emit_llvm_rmsnorm_f32(&mut out, wave);
        emit_llvm_silu_mul_f32(&mut out);
        emit_llvm_geglu_mul_f32(&mut out);

        out
    }

    fn emit_wave_reduce_helper(out: &mut String, wave: u32) {
        // ds.swizzle bitmode masks: (xor_mask << 10) | 0x1f
        // xor 16 = 16415, xor 8 = 8223, xor 4 = 4127, xor 2 = 2079, xor 1 = 1055
        out.push_str(
            r#"define internal fastcc float @selfware_wave_reduce_sum(float %val) alwaysinline {
entry:
  %b0 = bitcast float %val to i32
  %s16 = call i32 @llvm.amdgcn.ds.swizzle(i32 %b0, i32 16415)
  %p16 = bitcast i32 %s16 to float
  %v1 = fadd float %val, %p16

  %b1 = bitcast float %v1 to i32
  %s8 = call i32 @llvm.amdgcn.ds.swizzle(i32 %b1, i32 8223)
  %p8 = bitcast i32 %s8 to float
  %v2 = fadd float %v1, %p8

  %b2 = bitcast float %v2 to i32
  %s4 = call i32 @llvm.amdgcn.ds.swizzle(i32 %b2, i32 4127)
  %p4 = bitcast i32 %s4 to float
  %v3 = fadd float %v2, %p4

  %b3 = bitcast float %v3 to i32
  %s2 = call i32 @llvm.amdgcn.ds.swizzle(i32 %b3, i32 2079)
  %p2 = bitcast i32 %s2 to float
  %v4 = fadd float %v3, %p2

  %b4 = bitcast float %v4 to i32
  %s1 = call i32 @llvm.amdgcn.ds.swizzle(i32 %b4, i32 1055)
  %p1 = bitcast i32 %s1 to float
  %v5 = fadd float %v4, %p1
"#,
        );
        if wave == 64 {
            // Combine lower-half (lane 0) and upper-half (lane 32) sums via v_readlane_b32.
            out.push_str(
                r#"  %b5 = bitcast float %v5 to i32
  %lo_bits = call i32 @llvm.amdgcn.readlane(i32 %b5, i32 0)
  %hi_bits = call i32 @llvm.amdgcn.readlane(i32 %b5, i32 32)
  %lo_f = bitcast i32 %lo_bits to float
  %hi_f = bitcast i32 %hi_bits to float
  %total = fadd float %lo_f, %hi_f
  ret float %total
}

"#,
            );
        } else {
            out.push_str("  ret float %v5\n}\n\n");
        }
    }

    fn emit_llvm_matvec_f32(out: &mut String, wave: u32) {
        let _ = write!(
            out,
            r#"define amdgpu_kernel void @selfware_matvec_f32(
    ptr addrspace(1) noalias readonly %w,
    ptr addrspace(1) noalias readonly %x,
    ptr addrspace(1) noalias writeonly %out,
    i32 %out_rows,
    i32 %in_cols
) {{
entry:
  %row = call i32 @llvm.amdgcn.workgroup.id.x()
  %lane = call i32 @llvm.amdgcn.workitem.id.x()
  %oob = icmp uge i32 %row, %out_rows
  br i1 %oob, label %exit, label %row_init

row_init:
  %row64 = zext i32 %row to i64
  %cols64 = zext i32 %in_cols to i64
  %row_off = mul i64 %row64, %cols64
  %w_row = getelementptr inbounds float, ptr addrspace(1) %w, i64 %row_off
  br label %loop.cond

loop.cond:
  %col = phi i32 [ %lane, %row_init ], [ %col.next, %loop.body ]
  %acc = phi float [ 0.0, %row_init ], [ %acc.next, %loop.body ]
  %done = icmp uge i32 %col, %in_cols
  br i1 %done, label %reduce, label %loop.body

loop.body:
  %col64 = zext i32 %col to i64
  %wp = getelementptr inbounds float, ptr addrspace(1) %w_row, i64 %col64
  %xp = getelementptr inbounds float, ptr addrspace(1) %x, i64 %col64
  %wv = load float, ptr addrspace(1) %wp, align 4
  %xv = load float, ptr addrspace(1) %xp, align 4
  %acc.next = call float @llvm.fma.f32(float %wv, float %xv, float %acc)
  %col.next = add i32 %col, {wave}
  br label %loop.cond

reduce:
  %sum = call fastcc float @selfware_wave_reduce_sum(float %acc)
  %is0 = icmp eq i32 %lane, 0
  br i1 %is0, label %store, label %exit

store:
  %outp = getelementptr inbounds float, ptr addrspace(1) %out, i64 %row64
  store float %sum, ptr addrspace(1) %outp, align 4
  br label %exit

exit:
  ret void
}}

"#
        );
    }

    fn emit_llvm_matvec_q8_0(out: &mut String, wave: u32) {
        let _ = write!(
            out,
            r#"define amdgpu_kernel void @selfware_matvec_q8_0(
    ptr addrspace(1) noalias readonly %w,
    ptr addrspace(1) noalias readonly %x_q8,
    ptr addrspace(1) noalias writeonly %out,
    i32 %out_rows,
    i32 %n_blocks
) {{
entry:
  %row = call i32 @llvm.amdgcn.workgroup.id.x()
  %lane = call i32 @llvm.amdgcn.workitem.id.x()
  %oob = icmp uge i32 %row, %out_rows
  br i1 %oob, label %exit, label %row_init

row_init:
  %row64 = zext i32 %row to i64
  %nb64 = zext i32 %n_blocks to i64
  %row_blks = mul i64 %row64, %nb64
  %row_bytes = mul i64 %row_blks, 34
  %w_row = getelementptr inbounds i8, ptr addrspace(1) %w, i64 %row_bytes
  br label %blk.cond

blk.cond:
  %b = phi i32 [ %lane, %row_init ], [ %b.next, %blk.done ]
  %acc = phi float [ 0.0, %row_init ], [ %acc.next, %blk.done ]
  %done = icmp uge i32 %b, %n_blocks
  br i1 %done, label %reduce, label %blk.body

blk.body:
  %b64 = zext i32 %b to i64
  %boff = mul i64 %b64, 34
  %wb = getelementptr inbounds i8, ptr addrspace(1) %w_row, i64 %boff
  %xb = getelementptr inbounds i8, ptr addrspace(1) %x_q8, i64 %boff
  %dw_h = load half, ptr addrspace(1) %wb, align 1
  %dx_h = load half, ptr addrspace(1) %xb, align 1
  %dw = fpext half %dw_h to float
  %dx = fpext half %dx_h to float
  %scale = fmul float %dw, %dx
  br label %grp.cond

grp.cond:
  %g = phi i32 [ 0, %blk.body ], [ %g.next, %grp.body ]
  %idot = phi i32 [ 0, %blk.body ], [ %idot.next, %grp.body ]
  %gdone = icmp uge i32 %g, 8
  br i1 %gdone, label %blk.done, label %grp.body

grp.body:
  %g4 = shl i32 %g, 2
  %goff32 = add i32 %g4, 2
  %goff = zext i32 %goff32 to i64
  %wp = getelementptr inbounds i8, ptr addrspace(1) %wb, i64 %goff
  %xp = getelementptr inbounds i8, ptr addrspace(1) %xb, i64 %goff
  %wa = load i32, ptr addrspace(1) %wp, align 1
  %xa = load i32, ptr addrspace(1) %xp, align 1
  %idot.next = call i32 @llvm.amdgcn.sdot4(i32 %wa, i32 %xa, i32 %idot, i1 false)
  %g.next = add i32 %g, 1
  br label %grp.cond

blk.done:
  %fdot = sitofp i32 %idot to float
  %acc.next = call float @llvm.fma.f32(float %fdot, float %scale, float %acc)
  %b.next = add i32 %b, {wave}
  br label %blk.cond

reduce:
  %sum = call fastcc float @selfware_wave_reduce_sum(float %acc)
  %is0 = icmp eq i32 %lane, 0
  br i1 %is0, label %store, label %exit

store:
  %outp = getelementptr inbounds float, ptr addrspace(1) %out, i64 %row64
  store float %sum, ptr addrspace(1) %outp, align 4
  br label %exit

exit:
  ret void
}}

"#
        );
    }

    fn emit_llvm_matvec_q4_0(out: &mut String, wave: u32) {
        let _ = write!(
            out,
            r#"define amdgpu_kernel void @selfware_matvec_q4_0(
    ptr addrspace(1) noalias readonly %w,
    ptr addrspace(1) noalias readonly %x_q8,
    ptr addrspace(1) noalias writeonly %out,
    i32 %out_rows,
    i32 %n_blocks
) {{
entry:
  %row = call i32 @llvm.amdgcn.workgroup.id.x()
  %lane = call i32 @llvm.amdgcn.workitem.id.x()
  %oob = icmp uge i32 %row, %out_rows
  br i1 %oob, label %exit, label %row_init

row_init:
  %row64 = zext i32 %row to i64
  %nb64 = zext i32 %n_blocks to i64
  %row_blks = mul i64 %row64, %nb64
  %row_bytes = mul i64 %row_blks, 18
  %w_row = getelementptr inbounds i8, ptr addrspace(1) %w, i64 %row_bytes
  br label %blk.cond

blk.cond:
  %b = phi i32 [ %lane, %row_init ], [ %b.next, %blk.done ]
  %acc = phi float [ 0.0, %row_init ], [ %acc.next, %blk.done ]
  %done = icmp uge i32 %b, %n_blocks
  br i1 %done, label %reduce, label %blk.body

blk.body:
  %b64 = zext i32 %b to i64
  %woff = mul i64 %b64, 18
  %xoff = mul i64 %b64, 34
  %wb = getelementptr inbounds i8, ptr addrspace(1) %w_row, i64 %woff
  %xb = getelementptr inbounds i8, ptr addrspace(1) %x_q8, i64 %xoff
  %dw_h = load half, ptr addrspace(1) %wb, align 1
  %dx_h = load half, ptr addrspace(1) %xb, align 1
  %dw = fpext half %dw_h to float
  %dx = fpext half %dx_h to float
  %scale = fmul float %dw, %dx
  br label %grp.cond

grp.cond:
  %g = phi i32 [ 0, %blk.body ], [ %g.next, %grp.body ]
  %dot = phi i32 [ 0, %blk.body ], [ %dot2, %grp.body ]
  %sumx = phi i32 [ 0, %blk.body ], [ %sumx2, %grp.body ]
  %gdone = icmp uge i32 %g, 4
  br i1 %gdone, label %blk.done, label %grp.body

grp.body:
  %g4 = shl i32 %g, 2
  %off_lo32 = add i32 %g4, 2
  %off_hi32 = add i32 %g4, 18
  %off_lo = zext i32 %off_lo32 to i64
  %off_hi = zext i32 %off_hi32 to i64
  %wp = getelementptr inbounds i8, ptr addrspace(1) %wb, i64 %off_lo
  %xlp = getelementptr inbounds i8, ptr addrspace(1) %xb, i64 %off_lo
  %xhp = getelementptr inbounds i8, ptr addrspace(1) %xb, i64 %off_hi
  %packed = load i32, ptr addrspace(1) %wp, align 1
  %lo = and i32 %packed, 252645135
  %hi_sh = lshr i32 %packed, 4
  %hi = and i32 %hi_sh, 252645135
  %xlo = load i32, ptr addrspace(1) %xlp, align 1
  %xhi = load i32, ptr addrspace(1) %xhp, align 1
  %dot1 = call i32 @llvm.amdgcn.sdot4(i32 %lo, i32 %xlo, i32 %dot, i1 false)
  %dot2 = call i32 @llvm.amdgcn.sdot4(i32 %hi, i32 %xhi, i32 %dot1, i1 false)
  %sumx1 = call i32 @llvm.amdgcn.sdot4(i32 16843009, i32 %xlo, i32 %sumx, i1 false)
  %sumx2 = call i32 @llvm.amdgcn.sdot4(i32 16843009, i32 %xhi, i32 %sumx1, i1 false)
  %g.next = add i32 %g, 1
  br label %grp.cond

blk.done:
  %zp = shl i32 %sumx, 3
  %centered = sub i32 %dot, %zp
  %fdot = sitofp i32 %centered to float
  %acc.next = call float @llvm.fma.f32(float %fdot, float %scale, float %acc)
  %b.next = add i32 %b, {wave}
  br label %blk.cond

reduce:
  %sum = call fastcc float @selfware_wave_reduce_sum(float %acc)
  %is0 = icmp eq i32 %lane, 0
  br i1 %is0, label %store, label %exit

store:
  %outp = getelementptr inbounds float, ptr addrspace(1) %out, i64 %row64
  store float %sum, ptr addrspace(1) %outp, align 4
  br label %exit

exit:
  ret void
}}

"#
        );
    }

    fn emit_llvm_matvec_ptq1_0(out: &mut String, wave: u32) {
        let _ = write!(
            out,
            r#"define amdgpu_kernel void @selfware_matvec_ptq1_0(
    ptr addrspace(1) noalias readonly %w,
    ptr addrspace(1) noalias readonly %x,
    ptr addrspace(1) noalias writeonly %out,
    i32 %out_rows,
    i32 %n_blocks
) {{
entry:
  %row = call i32 @llvm.amdgcn.workgroup.id.x()
  %lane = call i32 @llvm.amdgcn.workitem.id.x()
  %oob = icmp uge i32 %row, %out_rows
  br i1 %oob, label %exit, label %row_init

row_init:
  %row64 = zext i32 %row to i64
  %nb64 = zext i32 %n_blocks to i64
  %row_blks = mul i64 %row64, %nb64
  %row_bytes = mul i64 %row_blks, 28
  %w_row = getelementptr inbounds i8, ptr addrspace(1) %w, i64 %row_bytes
  br label %blk.cond

blk.cond:
  %b = phi i32 [ %lane, %row_init ], [ %b.next, %blk.done ]
  %acc = phi float [ 0.0, %row_init ], [ %acc.next, %blk.done ]
  %done = icmp uge i32 %b, %n_blocks
  br i1 %done, label %reduce, label %blk.body

blk.body:
  %b64 = zext i32 %b to i64
  %boff = mul i64 %b64, 28
  %wb = getelementptr inbounds i8, ptr addrspace(1) %w_row, i64 %boff
  %xoff = mul i64 %b64, 128
  %xb = getelementptr inbounds float, ptr addrspace(1) %x, i64 %xoff
  %dp = getelementptr inbounds i8, ptr addrspace(1) %wb, i64 26
  %dh = load half, ptr addrspace(1) %dp, align 1
  %d = fpext half %dh to float
  br label %s1.i.cond

s1.i.cond:
  %i1 = phi i32 [ 0, %blk.body ], [ %i1.next, %s1.i.next ]
  %bs1 = phi float [ 0.0, %blk.body ], [ %m1.acc, %s1.i.next ]
  %i1.done = icmp uge i32 %i1, 16
  br i1 %i1.done, label %s2.i.cond, label %s1.i.load

s1.i.load:
  %i1_64 = zext i32 %i1 to i64
  %p1 = getelementptr inbounds i8, ptr addrspace(1) %wb, i64 %i1_64
  %b1_raw = load i8, ptr addrspace(1) %p1, align 1
  %b1_init = zext i8 %b1_raw to i32
  br label %s1.m.cond

s1.m.cond:
  %m1 = phi i32 [ 0, %s1.i.load ], [ %m1.next, %s1.m.body ]
  %cur1 = phi i32 [ %b1_init, %s1.i.load ], [ %cur1.next, %s1.m.body ]
  %m1.acc = phi float [ %bs1, %s1.i.load ], [ %m1.acc.next, %s1.m.body ]
  %m1.done = icmp uge i32 %m1, 5
  br i1 %m1.done, label %s1.i.next, label %s1.m.body

s1.m.body:
  %prod1 = mul i32 %cur1, 3
  %dig1 = lshr i32 %prod1, 8
  %trit1 = sub i32 %dig1, 1
  %cur1.next = and i32 %prod1, 255
  %tf1 = sitofp i32 %trit1 to float
  %m1_16 = shl i32 %m1, 4
  %xidx1 = add i32 %m1_16, %i1
  %xidx1_64 = zext i32 %xidx1 to i64
  %xp1 = getelementptr inbounds float, ptr addrspace(1) %xb, i64 %xidx1_64
  %xv1 = load float, ptr addrspace(1) %xp1, align 4
  %m1.acc.next = call float @llvm.fma.f32(float %tf1, float %xv1, float %m1.acc)
  %m1.next = add i32 %m1, 1
  br label %s1.m.cond

s1.i.next:
  %i1.next = add i32 %i1, 1
  br label %s1.i.cond

s2.i.cond:
  %i2 = phi i32 [ 0, %s1.i.cond ], [ %i2.next, %s2.i.next ]
  %bs2 = phi float [ %bs1, %s1.i.cond ], [ %m2.acc, %s2.i.next ]
  %i2.done = icmp uge i32 %i2, 8
  br i1 %i2.done, label %s3.i.cond, label %s2.i.load

s2.i.load:
  %off2 = add i32 %i2, 16
  %off2_64 = zext i32 %off2 to i64
  %p2 = getelementptr inbounds i8, ptr addrspace(1) %wb, i64 %off2_64
  %b2_raw = load i8, ptr addrspace(1) %p2, align 1
  %b2_init = zext i8 %b2_raw to i32
  br label %s2.m.cond

s2.m.cond:
  %m2 = phi i32 [ 0, %s2.i.load ], [ %m2.next, %s2.m.body ]
  %cur2 = phi i32 [ %b2_init, %s2.i.load ], [ %cur2.next, %s2.m.body ]
  %m2.acc = phi float [ %bs2, %s2.i.load ], [ %m2.acc.next, %s2.m.body ]
  %m2.done = icmp uge i32 %m2, 5
  br i1 %m2.done, label %s2.i.next, label %s2.m.body

s2.m.body:
  %prod2 = mul i32 %cur2, 3
  %dig2 = lshr i32 %prod2, 8
  %trit2 = sub i32 %dig2, 1
  %cur2.next = and i32 %prod2, 255
  %tf2 = sitofp i32 %trit2 to float
  %m2_8 = shl i32 %m2, 3
  %tmp2 = add i32 %m2_8, %i2
  %xidx2 = add i32 %tmp2, 80
  %xidx2_64 = zext i32 %xidx2 to i64
  %xp2 = getelementptr inbounds float, ptr addrspace(1) %xb, i64 %xidx2_64
  %xv2 = load float, ptr addrspace(1) %xp2, align 4
  %m2.acc.next = call float @llvm.fma.f32(float %tf2, float %xv2, float %m2.acc)
  %m2.next = add i32 %m2, 1
  br label %s2.m.cond

s2.i.next:
  %i2.next = add i32 %i2, 1
  br label %s2.i.cond

s3.i.cond:
  %i3 = phi i32 [ 0, %s2.i.cond ], [ %i3.next, %s3.i.next ]
  %bs3 = phi float [ %bs2, %s2.i.cond ], [ %m3.acc, %s3.i.next ]
  %i3.done = icmp uge i32 %i3, 2
  br i1 %i3.done, label %blk.done, label %s3.i.load

s3.i.load:
  %off3 = add i32 %i3, 24
  %off3_64 = zext i32 %off3 to i64
  %p3 = getelementptr inbounds i8, ptr addrspace(1) %wb, i64 %off3_64
  %b3_raw = load i8, ptr addrspace(1) %p3, align 1
  %b3_init = zext i8 %b3_raw to i32
  br label %s3.m.cond

s3.m.cond:
  %m3 = phi i32 [ 0, %s3.i.load ], [ %m3.next, %s3.m.body ]
  %cur3 = phi i32 [ %b3_init, %s3.i.load ], [ %cur3.next, %s3.m.body ]
  %m3.acc = phi float [ %bs3, %s3.i.load ], [ %m3.acc.next, %s3.m.body ]
  %m3.done = icmp uge i32 %m3, 4
  br i1 %m3.done, label %s3.i.next, label %s3.m.body

s3.m.body:
  %prod3 = mul i32 %cur3, 3
  %dig3 = lshr i32 %prod3, 8
  %trit3 = sub i32 %dig3, 1
  %cur3.next = and i32 %prod3, 255
  %tf3 = sitofp i32 %trit3 to float
  %m3_2 = shl i32 %m3, 1
  %tmp3 = add i32 %m3_2, %i3
  %xidx3 = add i32 %tmp3, 120
  %xidx3_64 = zext i32 %xidx3 to i64
  %xp3 = getelementptr inbounds float, ptr addrspace(1) %xb, i64 %xidx3_64
  %xv3 = load float, ptr addrspace(1) %xp3, align 4
  %m3.acc.next = call float @llvm.fma.f32(float %tf3, float %xv3, float %m3.acc)
  %m3.next = add i32 %m3, 1
  br label %s3.m.cond

s3.i.next:
  %i3.next = add i32 %i3, 1
  br label %s3.i.cond

blk.done:
  %acc.next = call float @llvm.fma.f32(float %bs3, float %d, float %acc)
  %b.next = add i32 %b, {wave}
  br label %blk.cond

reduce:
  %sum = call fastcc float @selfware_wave_reduce_sum(float %acc)
  %is0 = icmp eq i32 %lane, 0
  br i1 %is0, label %store, label %exit

store:
  %outp = getelementptr inbounds float, ptr addrspace(1) %out, i64 %row64
  store float %sum, ptr addrspace(1) %outp, align 4
  br label %exit

exit:
  ret void
}}

"#
        );
    }

    fn emit_llvm_rmsnorm_f32(out: &mut String, wave: u32) {
        let _ = write!(
            out,
            r#"define amdgpu_kernel void @selfware_rmsnorm_f32(
    ptr addrspace(1) noalias readonly %x,
    ptr addrspace(1) noalias readonly %weight,
    ptr addrspace(1) noalias writeonly %out,
    i32 %dim,
    float %eps
) {{
entry:
  %lane = call i32 @llvm.amdgcn.workitem.id.x()
  br label %sum.cond

sum.cond:
  %i = phi i32 [ %lane, %entry ], [ %i.next, %sum.body ]
  %ss = phi float [ 0.0, %entry ], [ %ss.next, %sum.body ]
  %done = icmp uge i32 %i, %dim
  br i1 %done, label %calc_rms, label %sum.body

sum.body:
  %i64 = zext i32 %i to i64
  %xp = getelementptr inbounds float, ptr addrspace(1) %x, i64 %i64
  %xv = load float, ptr addrspace(1) %xp, align 4
  %ss.next = call float @llvm.fma.f32(float %xv, float %xv, float %ss)
  %i.next = add i32 %i, {wave}
  br label %sum.cond

calc_rms:
  %total = call fastcc float @selfware_wave_reduce_sum(float %ss)
  %dim_f = uitofp i32 %dim to float
  %mean = fdiv float %total, %dim_f
  %var = fadd float %mean, %eps
  %rms = call float @llvm.sqrt.f32(float %var)
  %inv_raw = fdiv float 1.0, %rms
  %inv_bits = bitcast float %inv_raw to i32
  %inv_bcast = call i32 @llvm.amdgcn.readlane(i32 %inv_bits, i32 0)
  %inv_rms = bitcast i32 %inv_bcast to float
  br label %scale.cond

scale.cond:
  %j = phi i32 [ %lane, %calc_rms ], [ %j.next, %scale.body ]
  %sdone = icmp uge i32 %j, %dim
  br i1 %sdone, label %exit, label %scale.body

scale.body:
  %j64 = zext i32 %j to i64
  %xjp = getelementptr inbounds float, ptr addrspace(1) %x, i64 %j64
  %wjp = getelementptr inbounds float, ptr addrspace(1) %weight, i64 %j64
  %ojp = getelementptr inbounds float, ptr addrspace(1) %out, i64 %j64
  %xjv = load float, ptr addrspace(1) %xjp, align 4
  %wjv = load float, ptr addrspace(1) %wjp, align 4
  %scaled = fmul float %xjv, %inv_rms
  %res = fmul float %scaled, %wjv
  store float %res, ptr addrspace(1) %ojp, align 4
  %j.next = add i32 %j, {wave}
  br label %scale.cond

exit:
  ret void
}}

"#
        );
    }

    fn emit_llvm_silu_mul_f32(out: &mut String) {
        out.push_str(
            r#"define amdgpu_kernel void @selfware_silu_mul_f32(
    ptr addrspace(1) noalias readonly %gate,
    ptr addrspace(1) noalias readonly %up,
    ptr addrspace(1) noalias writeonly %out,
    i32 %dim,
    i32 %block_size
) {
entry:
  %wg = call i32 @llvm.amdgcn.workgroup.id.x()
  %wi = call i32 @llvm.amdgcn.workitem.id.x()
  %base = mul i32 %wg, %block_size
  %idx = add i32 %base, %wi
  %oob = icmp uge i32 %idx, %dim
  br i1 %oob, label %exit, label %body

body:
  %idx64 = zext i32 %idx to i64
  %gp = getelementptr inbounds float, ptr addrspace(1) %gate, i64 %idx64
  %up_p = getelementptr inbounds float, ptr addrspace(1) %up, i64 %idx64
  %op = getelementptr inbounds float, ptr addrspace(1) %out, i64 %idx64
  %g = load float, ptr addrspace(1) %gp, align 4
  %u = load float, ptr addrspace(1) %up_p, align 4
  ; exp(-g) = 2^(-g * log2(e))
  %neg_log2e = fmul float %g, 0xBFF7154760000000
  %exp_ng = call float @llvm.exp2.f32(float %neg_log2e)
  %denom = fadd float %exp_ng, 1.0
  %silu = fdiv float %g, %denom
  %res = fmul float %silu, %u
  store float %res, ptr addrspace(1) %op, align 4
  br label %exit

exit:
  ret void
}

"#,
        );
    }

    fn emit_llvm_geglu_mul_f32(out: &mut String) {
        out.push_str(
            r#"define amdgpu_kernel void @selfware_geglu_mul_f32(
    ptr addrspace(1) noalias readonly %gate,
    ptr addrspace(1) noalias readonly %up,
    ptr addrspace(1) noalias writeonly %out,
    i32 %dim,
    i32 %block_size
) {
entry:
  %wg = call i32 @llvm.amdgcn.workgroup.id.x()
  %wi = call i32 @llvm.amdgcn.workitem.id.x()
  %base = mul i32 %wg, %block_size
  %idx = add i32 %base, %wi
  %oob = icmp uge i32 %idx, %dim
  br i1 %oob, label %exit, label %body

body:
  %idx64 = zext i32 %idx to i64
  %gp = getelementptr inbounds float, ptr addrspace(1) %gate, i64 %idx64
  %up_p = getelementptr inbounds float, ptr addrspace(1) %up, i64 %idx64
  %op = getelementptr inbounds float, ptr addrspace(1) %out, i64 %idx64
  %g = load float, ptr addrspace(1) %gp, align 4
  %u = load float, ptr addrspace(1) %up_p, align 4
  %g2 = fmul float %g, %g
  %g3 = fmul float %g2, %g
  ; 0.044715 in double hex = 0x3FA6E4E260000000, sqrt(2/pi) = 0x3FE9884540000000
  %inner = call float @llvm.fma.f32(float %g3, float 0x3FA6E4E260000000, float %g)
  %z = fmul float %inner, 0x3FE9884540000000
  ; 0.5 * (1 + tanh(z)) = 1 / (1 + exp(-2z)), -2*log2(e) = 0xC007154760000000
  %neg_2z = fmul float %z, 0xC007154760000000
  %exp_term = call float @llvm.exp2.f32(float %neg_2z)
  %denom = fadd float %exp_term, 1.0
  %gelu = fdiv float %g, %denom
  %res = fmul float %gelu, %u
  store float %res, ptr addrspace(1) %op, align 4
  br label %exit

exit:
  ret void
}
"#,
        );
    }
}

// ============================================================================
// Embedded Wave32/Wave64 Quantized HIP Kernel Suite (21+ GGML formats + UMA)
// ============================================================================

/// Self-contained Wave32/Wave64 HIP C++17 kernel suite runtime-compiled by
/// `libhiprtc` (zero ROCm headers required on disk).
///
/// Covers all 21+ GGML quantization formats (`F32`, `F16`, `BF16`, `Q4_0`,
/// `Q4_1`, `Q5_0`, `Q5_1`, `Q8_0`, `Q2_K`, `Q3_K`, `Q4_K`, `Q5_K`, `Q6_K`,
/// `IQ4_NL`, `IQ4_XS`, `IQ3_S`, `IQ2_XXS`, `IQ2_XS`, `IQ2_S`, `IQ3_XXS`,
/// `IQ1_S`, `IQ1_M`, `Q2_0`, `PTQ1_0`) plus `rmsnorm`, `silu_mul`, `geglu_mul`,
/// `rope_neox`, and `prism_hadamard_128`. Operates seamlessly on both discrete
/// VRAM pointers and Strix Halo UMA zero-copy `hipHostGetDevicePointer` memory.
pub const AMD_HIP_QUANT_KERNELS: &str = r#"
// Selfware Zero-SDK Wave32/Wave64 AMD HIP Quantized Inference Suite

typedef unsigned char      u8;
typedef signed char        i8;
typedef unsigned short     u16;
typedef unsigned int       u32;
typedef int                i32;
typedef unsigned long long u64;

__device__ __forceinline__ float selfware_f16_to_f32(u16 h) {
    u32 sign = (u32)(h >> 15) << 31;
    u32 exp  = (u32)((h >> 10) & 0x1Fu);
    u32 frac = (u32)(h & 0x03FFu);
    u32 bits;
    if (exp == 0u) {
        if (frac == 0u) {
            bits = sign;
        } else {
            u32 e = 113u;
            while ((frac & 0x0400u) == 0u) {
                frac <<= 1;
                --e;
            }
            frac &= 0x03FFu;
            bits = sign | (e << 23) | (frac << 13);
        }
    } else if (exp == 31u) {
        bits = sign | (0xFFu << 23) | (frac << 13);
    } else {
        bits = sign | ((exp + 112u) << 23) | (frac << 13);
    }
    return __uint_as_float(bits);
}

__device__ __forceinline__ u16 selfware_f32_to_f16(float val) {
    u32 bits = __float_as_uint(val);
    u16 sign = (u16)((bits >> 16) & 0x8000u);
    i32 exp  = (i32)((bits >> 23) & 0xFFu);
    u32 frac = bits & 0x007FFFFFu;
    if (exp == 255) {
        if (frac == 0u) return (u16)(sign | 0x7C00u);
        u16 payload = (u16)((frac >> 13) & 0x03FFu);
        return (u16)(sign | 0x7C00u | (payload != 0u ? (payload | 0x0200u) : 0x0200u));
    }
    i32 new_exp = exp - 127 + 15;
    if (new_exp >= 31) return (u16)(sign | 0x7C00u);
    if (new_exp <= 0) {
        if (new_exp < -10) return sign;
        u32 shift = (u32)(14 - new_exp);
        u32 mant24 = frac | 0x00800000u;
        u32 q = (shift == 24u) ? 0u : (mant24 >> shift);
        u32 half = 1u << (shift - 1u);
        u32 mask = (half << 1) - 1u;
        u32 round_bits = mant24 & mask;
        u32 round_up = (round_bits > half || (round_bits == half && (q & 1u) != 0u)) ? 1u : 0u;
        return (u16)(sign | (u16)(q + round_up));
    }
    u32 q = frac >> 13;
    u32 round_bits = frac & 0x1FFFu;
    u32 round_up = (round_bits > 0x1000u || (round_bits == 0x1000u && (q & 1u) != 0u)) ? 1u : 0u;
    u32 rounded_frac = q + round_up;
    if (rounded_frac >= 0x0400u) {
        return (u16)(sign | ((u16)(new_exp + 1) << 10));
    }
    return (u16)(sign | ((u16)new_exp << 10) | (u16)rounded_frac);
}

__device__ __forceinline__ void selfware_smem_fwht_inplace(
    float* smem,
    u32 padded_dim,
    u32 rot_block_size,
    u32 tid,
    u32 bdim
) {
    u32 half_total = padded_dim >> 1;
    u32 half_blk = rot_block_size >> 1;
    for (u32 h = 1u; h < rot_block_size; h <<= 1) {
        for (u32 pair = tid; pair < half_total; pair += bdim) {
            u32 local_pair = pair & (half_blk - 1u);
            u32 blk_base = (pair - local_pair) << 1;
            u32 j = local_pair & (h - 1u);
            u32 idx0 = blk_base + (((local_pair ^ j) << 1) + j);
            u32 idx1 = idx0 + h;
            float u = smem[idx0];
            float v = smem[idx1];
            smem[idx0] = u + v;
            smem[idx1] = u - v;
        }
        __syncthreads();
    }
    float scale = rsqrtf((float)rot_block_size);
    for (u32 i = tid; i < padded_dim; i += bdim) {
        smem[i] *= scale;
    }
    __syncthreads();
}

__device__ __forceinline__ float selfware_bf16_to_f32(u16 b) {
    return __uint_as_float((u32)b << 16);
}

__device__ __forceinline__ u16 selfware_load_u16_le(const u8* p) {
    return (u16)((u16)p[0] | ((u16)p[1] << 8));
}

__device__ __forceinline__ u32 selfware_load_u32_le(const u8* p) {
    return (u32)p[0] | ((u32)p[1] << 8) | ((u32)p[2] << 16) | ((u32)p[3] << 24);
}

__device__ __forceinline__ float selfware_dequant_q4_0_elem(const u8* blk18, u32 in_blk) {
    float d = selfware_f16_to_f32(selfware_load_u16_le(blk18));
    u32 byte_idx = 2u + (in_blk & 15u);
    u32 shift = (in_blk >> 4) << 2;
    i32 q = (i32)((blk18[byte_idx] >> shift) & 0x0Fu) - 8;
    return (float)q * d;
}

// Wavefront-agnostic reduction supporting both RDNA Wave32 and CDNA Wave64.
__device__ __forceinline__ float selfware_wave_sum(float v) {
    for (int offset = warpSize >> 1; offset > 0; offset >>= 1) {
        v += __shfl_down(v, offset);
    }
    return v;
}

__device__ __forceinline__ i32 selfware_sdot4(i32 a, i32 b, i32 acc) {
#if defined(__GFX9__) || defined(__GFX10__) || defined(__GFX11__) || defined(__GFX12__)
    return __builtin_amdgcn_sdot4(a, b, acc, false);
#else
    i32 s = acc;
    for (int k = 0; k < 4; ++k) {
        i8 av = (i8)((a >> (k * 8)) & 0xFF);
        i8 bv = (i8)((b >> (k * 8)) & 0xFF);
        s += (i32)av * (i32)bv;
    }
    return s;
#endif
}

__device__ __constant__ i8 SELFWARE_KVALUES_IQ4NL[16] = {
    -127, -104, -83, -65, -49, -35, -22, -10, 1, 13, 25, 38, 53, 69, 89, 113
};

__device__ __forceinline__ u8 selfware_ksign_iq2xs(u32 idx7) {
    u32 b = idx7 & 0x7Fu;
    u32 parity = (u32)__popc(b) & 1u;
    return (u8)(b | (parity << 7));
}

__device__ __forceinline__ void selfware_q4k_scale_min(
    u32 j,
    const u8* sc,
    u32* out_s,
    u32* out_m
) {
    if (j < 4u) {
        *out_s = (u32)(sc[j] & 63u);
        *out_m = (u32)(sc[j + 4u] & 63u);
    } else {
        *out_s = (u32)((sc[j + 4u] & 0x0Fu) | ((sc[j - 4u] >> 6) << 4));
        *out_m = (u32)((sc[j + 4u] >> 4) | ((sc[j] >> 6) << 4));
    }
}

extern "C" {

// 1-3. Dense F32 / F16 / BF16

__global__ void selfware_matvec_f32(
    const float* __restrict__ w,
    const float* __restrict__ x,
    float* __restrict__ out,
    u32 out_rows,
    u32 in_cols
) {
    u32 row = hipBlockIdx_x;
    u32 lane = hipThreadIdx_x;
    u32 stride = (u32)warpSize;
    if (row >= out_rows) return;
    const float* wr = w + (u64)row * in_cols;
    float acc = 0.0f;
    for (u32 c = lane; c < in_cols; c += stride) {
        acc = fmaf(wr[c], x[c], acc);
    }
    acc = selfware_wave_sum(acc);
    if (lane == 0u) out[row] = acc;
}

__global__ void selfware_matvec_f16(
    const u16* __restrict__ w,
    const float* __restrict__ x,
    float* __restrict__ out,
    u32 out_rows,
    u32 in_cols
) {
    u32 row = hipBlockIdx_x;
    u32 lane = hipThreadIdx_x;
    u32 stride = (u32)warpSize;
    if (row >= out_rows) return;
    const u16* wr = w + (u64)row * in_cols;
    float acc = 0.0f;
    for (u32 c = lane; c < in_cols; c += stride) {
        acc = fmaf(selfware_f16_to_f32(wr[c]), x[c], acc);
    }
    acc = selfware_wave_sum(acc);
    if (lane == 0u) out[row] = acc;
}

__global__ void selfware_matvec_bf16(
    const u16* __restrict__ w,
    const float* __restrict__ x,
    float* __restrict__ out,
    u32 out_rows,
    u32 in_cols
) {
    u32 row = hipBlockIdx_x;
    u32 lane = hipThreadIdx_x;
    u32 stride = (u32)warpSize;
    if (row >= out_rows) return;
    const u16* wr = w + (u64)row * in_cols;
    float acc = 0.0f;
    for (u32 c = lane; c < in_cols; c += stride) {
        acc = fmaf(selfware_bf16_to_f32(wr[c]), x[c], acc);
    }
    acc = selfware_wave_sum(acc);
    if (lane == 0u) out[row] = acc;
}

// 4-8. Legacy GGML blocks: Q4_0, Q4_1, Q5_0, Q5_1, Q8_0 (sdot4 accelerated)

__global__ void selfware_matvec_q8_0(
    const u8* __restrict__ w,
    const u8* __restrict__ x_q8,
    float* __restrict__ out,
    u32 out_rows,
    u32 n_blocks
) {
    u32 row = hipBlockIdx_x;
    u32 lane = hipThreadIdx_x;
    u32 stride = (u32)warpSize;
    if (row >= out_rows) return;
    const u8* wr = w + (u64)row * n_blocks * 34u;
    float acc = 0.0f;
    for (u32 b = lane; b < n_blocks; b += stride) {
        const u8* bw = wr + (u64)b * 34u;
        const u8* bx = x_q8 + (u64)b * 34u;
        float scale = selfware_f16_to_f32(selfware_load_u16_le(bw))
                    * selfware_f16_to_f32(selfware_load_u16_le(bx));
        i32 isum = 0;
        for (u32 g = 0u; g < 8u; ++g) {
            isum = selfware_sdot4(
                (i32)selfware_load_u32_le(bw + 2u + g * 4u),
                (i32)selfware_load_u32_le(bx + 2u + g * 4u),
                isum
            );
        }
        acc = fmaf((float)isum, scale, acc);
    }
    acc = selfware_wave_sum(acc);
    if (lane == 0u) out[row] = acc;
}

__global__ void selfware_matvec_q4_0(
    const u8* __restrict__ w,
    const u8* __restrict__ x_q8,
    float* __restrict__ out,
    u32 out_rows,
    u32 n_blocks
) {
    u32 row = hipBlockIdx_x;
    u32 lane = hipThreadIdx_x;
    u32 stride = (u32)warpSize;
    if (row >= out_rows) return;
    const u8* wr = w + (u64)row * n_blocks * 18u;
    float acc = 0.0f;
    for (u32 b = lane; b < n_blocks; b += stride) {
        const u8* bw = wr + (u64)b * 18u;
        const u8* bx = x_q8 + (u64)b * 34u;
        float scale = selfware_f16_to_f32(selfware_load_u16_le(bw))
                    * selfware_f16_to_f32(selfware_load_u16_le(bx));
        i32 dot = 0;
        i32 sumx = 0;
        for (u32 g = 0u; g < 4u; ++g) {
            u32 packed = selfware_load_u32_le(bw + 2u + g * 4u);
            i32 lo = (i32)(packed & 0x0F0F0F0Fu);
            i32 hi = (i32)((packed >> 4) & 0x0F0F0F0Fu);
            i32 xlo = (i32)selfware_load_u32_le(bx + 2u + g * 4u);
            i32 xhi = (i32)selfware_load_u32_le(bx + 18u + g * 4u);
            dot  = selfware_sdot4(lo, xlo, dot);
            dot  = selfware_sdot4(hi, xhi, dot);
            sumx = selfware_sdot4(0x01010101, xlo, sumx);
            sumx = selfware_sdot4(0x01010101, xhi, sumx);
        }
        acc = fmaf((float)(dot - (sumx << 3)), scale, acc);
    }
    acc = selfware_wave_sum(acc);
    if (lane == 0u) out[row] = acc;
}

__global__ void selfware_matvec_q4_1(
    const u8* __restrict__ w,
    const float* __restrict__ x,
    float* __restrict__ out,
    u32 out_rows,
    u32 n_blocks
) {
    u32 row = hipBlockIdx_x;
    u32 lane = hipThreadIdx_x;
    u32 stride = (u32)warpSize;
    if (row >= out_rows) return;
    const u8* wr = w + (u64)row * n_blocks * 20u;
    float acc = 0.0f;
    for (u32 b = lane; b < n_blocks; b += stride) {
        const u8* blk = wr + (u64)b * 20u;
        float d = selfware_f16_to_f32(selfware_load_u16_le(blk));
        float m = selfware_f16_to_f32(selfware_load_u16_le(blk + 2u));
        const u8* qs = blk + 4u;
        const float* xb = x + (u64)b * 32u;
        for (u32 i = 0u; i < 16u; ++i) {
            acc = fmaf(d * (float)(qs[i] & 0x0Fu) + m, xb[i], acc);
            acc = fmaf(d * (float)(qs[i] >> 4) + m, xb[i + 16u], acc);
        }
    }
    acc = selfware_wave_sum(acc);
    if (lane == 0u) out[row] = acc;
}

__global__ void selfware_matvec_q5_0(
    const u8* __restrict__ w,
    const float* __restrict__ x,
    float* __restrict__ out,
    u32 out_rows,
    u32 n_blocks
) {
    u32 row = hipBlockIdx_x;
    u32 lane = hipThreadIdx_x;
    u32 stride = (u32)warpSize;
    if (row >= out_rows) return;
    const u8* wr = w + (u64)row * n_blocks * 22u;
    float acc = 0.0f;
    for (u32 b = lane; b < n_blocks; b += stride) {
        const u8* blk = wr + (u64)b * 22u;
        float d = selfware_f16_to_f32(selfware_load_u16_le(blk));
        u32 qh = selfware_load_u32_le(blk + 2u);
        const u8* qs = blk + 6u;
        const float* xb = x + (u64)b * 32u;
        float bsum = 0.0f;
        for (u32 i = 0u; i < 16u; ++i) {
            i32 v0 = (i32)((qs[i] & 0x0Fu) | (((qh >> i) & 1u) << 4)) - 16;
            i32 v1 = (i32)((qs[i] >> 4) | (((qh >> (i + 16u)) & 1u) << 4)) - 16;
            bsum = fmaf((float)v0, xb[i], bsum);
            bsum = fmaf((float)v1, xb[i + 16u], bsum);
        }
        acc = fmaf(bsum, d, acc);
    }
    acc = selfware_wave_sum(acc);
    if (lane == 0u) out[row] = acc;
}

__global__ void selfware_matvec_q5_1(
    const u8* __restrict__ w,
    const float* __restrict__ x,
    float* __restrict__ out,
    u32 out_rows,
    u32 n_blocks
) {
    u32 row = hipBlockIdx_x;
    u32 lane = hipThreadIdx_x;
    u32 stride = (u32)warpSize;
    if (row >= out_rows) return;
    const u8* wr = w + (u64)row * n_blocks * 24u;
    float acc = 0.0f;
    for (u32 b = lane; b < n_blocks; b += stride) {
        const u8* blk = wr + (u64)b * 24u;
        float d = selfware_f16_to_f32(selfware_load_u16_le(blk));
        float m = selfware_f16_to_f32(selfware_load_u16_le(blk + 2u));
        u32 qh = selfware_load_u32_le(blk + 4u);
        const u8* qs = blk + 8u;
        const float* xb = x + (u64)b * 32u;
        for (u32 i = 0u; i < 16u; ++i) {
            u32 v0 = (u32)(qs[i] & 0x0Fu) | (((qh >> i) & 1u) << 4);
            u32 v1 = (u32)(qs[i] >> 4) | (((qh >> (i + 16u)) & 1u) << 4);
            acc = fmaf(d * (float)v0 + m, xb[i], acc);
            acc = fmaf(d * (float)v1 + m, xb[i + 16u], acc);
        }
    }
    acc = selfware_wave_sum(acc);
    if (lane == 0u) out[row] = acc;
}

// 9-13. K-quants: Q2_K, Q3_K, Q4_K, Q5_K, Q6_K

__global__ void selfware_matvec_q2_k(
    const u8* __restrict__ w,
    const float* __restrict__ x,
    float* __restrict__ out,
    u32 out_rows,
    u32 n_blocks
) {
    u32 row = hipBlockIdx_x;
    u32 lane = hipThreadIdx_x;
    u32 stride = (u32)warpSize;
    if (row >= out_rows) return;
    const u8* wr = w + (u64)row * n_blocks * 84u;
    float acc = 0.0f;
    for (u32 b = lane; b < n_blocks; b += stride) {
        const u8* blk = wr + (u64)b * 84u;
        const u8* scales = blk;
        const u8* qs = blk + 16u;
        float d = selfware_f16_to_f32(selfware_load_u16_le(blk + 80u));
        float dmin = selfware_f16_to_f32(selfware_load_u16_le(blk + 82u));
        const float* xb = x + (u64)b * 256u;
        u32 is = 0u;
        u32 xi = 0u;
        for (u32 n = 0u; n < 256u; n += 128u) {
            const u8* q = qs + (n >> 2);
            for (u32 shift = 0u; shift < 8u; shift += 2u) {
                for (u32 half_i = 0u; half_i < 2u; ++half_i) {
                    u8 sc = scales[is++];
                    float dl = d * (float)(sc & 0x0Fu);
                    float ml = dmin * (float)(sc >> 4);
                    for (u32 l = 0u; l < 16u; ++l) {
                        u32 qv = (u32)((q[half_i * 16u + l] >> shift) & 3u);
                        acc = fmaf(dl * (float)qv - ml, xb[xi++], acc);
                    }
                }
            }
        }
    }
    acc = selfware_wave_sum(acc);
    if (lane == 0u) out[row] = acc;
}

__global__ void selfware_matvec_q3_k(
    const u8* __restrict__ w,
    const float* __restrict__ x,
    float* __restrict__ out,
    u32 out_rows,
    u32 n_blocks
) {
    u32 row = hipBlockIdx_x;
    u32 lane = hipThreadIdx_x;
    u32 stride = (u32)warpSize;
    if (row >= out_rows) return;
    const u8* wr = w + (u64)row * n_blocks * 110u;
    float acc = 0.0f;
    for (u32 b = lane; b < n_blocks; b += stride) {
        const u8* blk = wr + (u64)b * 110u;
        const u8* hmask = blk;
        const u8* qs = blk + 32u;
        const u8* sc_raw = blk + 96u;
        float d_all = selfware_f16_to_f32(selfware_load_u16_le(blk + 108u));
        const float* xb = x + (u64)b * 256u;
        u32 a0 = selfware_load_u32_le(sc_raw);
        u32 a1 = selfware_load_u32_le(sc_raw + 4u);
        u32 a2 = selfware_load_u32_le(sc_raw + 8u);
        u32 km1 = 0x03030303u;
        u32 km2 = 0x0F0F0F0Fu;
        u32 u[4];
        u[0] = (a0 & km2) | (((a2 >> 0) & km1) << 4);
        u[1] = (a1 & km2) | (((a2 >> 2) & km1) << 4);
        u[2] = ((a0 >> 4) & km2) | (((a2 >> 4) & km1) << 4);
        u[3] = ((a1 >> 4) & km2) | (((a2 >> 6) & km1) << 4);
        u32 is = 0u;
        u32 xi = 0u;
        u8 m_bit = 1u;
        for (u32 n = 0u; n < 256u; n += 128u) {
            const u8* q = qs + (n >> 2);
            for (u32 shift = 0u; shift < 8u; shift += 2u) {
                for (u32 half_i = 0u; half_i < 2u; ++half_i) {
                    i32 sc = (i32)((u[is >> 2] >> ((is & 3u) * 8u)) & 0xFFu) - 32;
                    ++is;
                    float dl = d_all * (float)sc;
                    for (u32 l = 0u; l < 16u; ++l) {
                        u32 idx = half_i * 16u + l;
                        i32 q2 = (i32)((q[idx] >> shift) & 3u);
                        i32 hsub = (hmask[idx] & m_bit) ? 0 : 4;
                        acc = fmaf(dl * (float)(q2 - hsub), xb[xi++], acc);
                    }
                }
                m_bit <<= 1;
            }
        }
    }
    acc = selfware_wave_sum(acc);
    if (lane == 0u) out[row] = acc;
}

__global__ void selfware_matvec_q4_k(
    const u8* __restrict__ w,
    const float* __restrict__ x,
    float* __restrict__ out,
    u32 out_rows,
    u32 n_blocks
) {
    u32 row = hipBlockIdx_x;
    u32 lane = hipThreadIdx_x;
    u32 stride = (u32)warpSize;
    if (row >= out_rows) return;
    const u8* wr = w + (u64)row * n_blocks * 144u;
    float acc = 0.0f;
    for (u32 b = lane; b < n_blocks; b += stride) {
        const u8* blk = wr + (u64)b * 144u;
        float d = selfware_f16_to_f32(selfware_load_u16_le(blk));
        float dmin = selfware_f16_to_f32(selfware_load_u16_le(blk + 2u));
        const u8* sc = blk + 4u;
        const u8* qs = blk + 16u;
        const float* xb = x + (u64)b * 256u;
        for (u32 j = 0u; j < 4u; ++j) {
            u32 s0, m0, s1, m1;
            selfware_q4k_scale_min(2u * j, sc, &s0, &m0);
            selfware_q4k_scale_min(2u * j + 1u, sc, &s1, &m1);
            float d0 = d * (float)s0;
            float dm0 = dmin * (float)m0;
            float d1 = d * (float)s1;
            float dm1 = dmin * (float)m1;
            const u8* q = qs + j * 32u;
            const float* x0 = xb + j * 64u;
            const float* x1 = x0 + 32u;
            for (u32 l = 0u; l < 32u; ++l) {
                acc = fmaf(d0 * (float)(q[l] & 0x0Fu) - dm0, x0[l], acc);
                acc = fmaf(d1 * (float)(q[l] >> 4) - dm1, x1[l], acc);
            }
        }
    }
    acc = selfware_wave_sum(acc);
    if (lane == 0u) out[row] = acc;
}

__global__ void selfware_matvec_q5_k(
    const u8* __restrict__ w,
    const float* __restrict__ x,
    float* __restrict__ out,
    u32 out_rows,
    u32 n_blocks
) {
    u32 row = hipBlockIdx_x;
    u32 lane = hipThreadIdx_x;
    u32 stride = (u32)warpSize;
    if (row >= out_rows) return;
    const u8* wr = w + (u64)row * n_blocks * 176u;
    float acc = 0.0f;
    for (u32 b = lane; b < n_blocks; b += stride) {
        const u8* blk = wr + (u64)b * 176u;
        float d = selfware_f16_to_f32(selfware_load_u16_le(blk));
        float dmin = selfware_f16_to_f32(selfware_load_u16_le(blk + 2u));
        const u8* sc = blk + 4u;
        const u8* qh = blk + 16u;
        const u8* qs = blk + 48u;
        const float* xb = x + (u64)b * 256u;
        u8 u1 = 1u;
        u8 u2 = 2u;
        for (u32 j = 0u; j < 4u; ++j) {
            u32 s0, m0, s1, m1;
            selfware_q4k_scale_min(2u * j, sc, &s0, &m0);
            selfware_q4k_scale_min(2u * j + 1u, sc, &s1, &m1);
            float d0 = d * (float)s0;
            float dm0 = dmin * (float)m0;
            float d1 = d * (float)s1;
            float dm1 = dmin * (float)m1;
            const u8* q = qs + j * 32u;
            const float* x0 = xb + j * 64u;
            const float* x1 = x0 + 32u;
            for (u32 l = 0u; l < 32u; ++l) {
                u32 q0 = (u32)(q[l] & 0x0Fu) + ((qh[l] & u1) ? 16u : 0u);
                u32 q1 = (u32)(q[l] >> 4) + ((qh[l] & u2) ? 16u : 0u);
                acc = fmaf(d0 * (float)q0 - dm0, x0[l], acc);
                acc = fmaf(d1 * (float)q1 - dm1, x1[l], acc);
            }
            u1 <<= 2;
            u2 <<= 2;
        }
    }
    acc = selfware_wave_sum(acc);
    if (lane == 0u) out[row] = acc;
}

__global__ void selfware_matvec_q6_k(
    const u8* __restrict__ w,
    const float* __restrict__ x,
    float* __restrict__ out,
    u32 out_rows,
    u32 n_blocks
) {
    u32 row = hipBlockIdx_x;
    u32 lane = hipThreadIdx_x;
    u32 stride = (u32)warpSize;
    if (row >= out_rows) return;
    const u8* wr = w + (u64)row * n_blocks * 210u;
    float acc = 0.0f;
    for (u32 b = lane; b < n_blocks; b += stride) {
        const u8* blk = wr + (u64)b * 210u;
        const u8* ql = blk;
        const u8* qh = blk + 128u;
        const i8* sc = (const i8*)(blk + 192u);
        float d = selfware_f16_to_f32(selfware_load_u16_le(blk + 208u));
        const float* xb = x + (u64)b * 256u;
        for (u32 half_i = 0u; half_i < 2u; ++half_i) {
            const u8* qlp = ql + half_i * 64u;
            const u8* qhp = qh + half_i * 32u;
            const i8* scp = sc + half_i * 8u;
            const float* xp = xb + half_i * 128u;
            for (u32 l = 0u; l < 32u; ++l) {
                u32 is = l / 16u;
                i32 q1 = (i32)((qlp[l] & 0x0Fu) | (((qhp[l] >> 0) & 3u) << 4)) - 32;
                i32 q2 = (i32)((qlp[l + 32u] & 0x0Fu) | (((qhp[l] >> 2) & 3u) << 4)) - 32;
                i32 q3 = (i32)((qlp[l] >> 4) | (((qhp[l] >> 4) & 3u) << 4)) - 32;
                i32 q4 = (i32)((qlp[l + 32u] >> 4) | (((qhp[l] >> 6) & 3u) << 4)) - 32;
                acc = fmaf(d * (float)scp[is + 0u] * (float)q1, xp[l + 0u], acc);
                acc = fmaf(d * (float)scp[is + 2u] * (float)q2, xp[l + 32u], acc);
                acc = fmaf(d * (float)scp[is + 4u] * (float)q3, xp[l + 64u], acc);
                acc = fmaf(d * (float)scp[is + 6u] * (float)q4, xp[l + 96u], acc);
            }
        }
    }
    acc = selfware_wave_sum(acc);
    if (lane == 0u) out[row] = acc;
}

// 14-22. IQ-quants: IQ4_NL, IQ4_XS, IQ3_S, IQ3_XXS, IQ2_XXS, IQ2_XS, IQ2_S, IQ1_S, IQ1_M

__global__ void selfware_matvec_iq4_nl(
    const u8* __restrict__ w,
    const float* __restrict__ x,
    float* __restrict__ out,
    u32 out_rows,
    u32 n_blocks
) {
    u32 row = hipBlockIdx_x;
    u32 lane = hipThreadIdx_x;
    u32 stride = (u32)warpSize;
    if (row >= out_rows) return;
    const u8* wr = w + (u64)row * n_blocks * 18u;
    float acc = 0.0f;
    for (u32 b = lane; b < n_blocks; b += stride) {
        const u8* blk = wr + (u64)b * 18u;
        float d = selfware_f16_to_f32(selfware_load_u16_le(blk));
        const u8* qs = blk + 2u;
        const float* xb = x + (u64)b * 32u;
        float bsum = 0.0f;
        for (u32 i = 0u; i < 16u; ++i) {
            bsum = fmaf((float)SELFWARE_KVALUES_IQ4NL[qs[i] & 0x0Fu], xb[i], bsum);
            bsum = fmaf((float)SELFWARE_KVALUES_IQ4NL[qs[i] >> 4], xb[i + 16u], bsum);
        }
        acc = fmaf(bsum, d, acc);
    }
    acc = selfware_wave_sum(acc);
    if (lane == 0u) out[row] = acc;
}

__global__ void selfware_matvec_iq4_xs(
    const u8* __restrict__ w,
    const float* __restrict__ x,
    float* __restrict__ out,
    u32 out_rows,
    u32 n_blocks
) {
    u32 row = hipBlockIdx_x;
    u32 lane = hipThreadIdx_x;
    u32 stride = (u32)warpSize;
    if (row >= out_rows) return;
    const u8* wr = w + (u64)row * n_blocks * 136u;
    float acc = 0.0f;
    for (u32 b = lane; b < n_blocks; b += stride) {
        const u8* blk = wr + (u64)b * 136u;
        float d = selfware_f16_to_f32(selfware_load_u16_le(blk));
        u16 scales_h = selfware_load_u16_le(blk + 2u);
        const u8* scales_l = blk + 4u;
        const u8* qs = blk + 8u;
        const float* xb = x + (u64)b * 256u;
        for (u32 ib = 0u; ib < 8u; ++ib) {
            u32 ls = (u32)(((scales_l[ib >> 1] >> (4u * (ib & 1u))) & 0x0Fu)
                   | (((scales_h >> (2u * ib)) & 3u) << 4));
            float dl = d * (float)((i32)ls - 32);
            const u8* q = qs + ib * 16u;
            const float* xp = xb + ib * 32u;
            float ssum = 0.0f;
            for (u32 i = 0u; i < 16u; ++i) {
                ssum = fmaf((float)SELFWARE_KVALUES_IQ4NL[q[i] & 0x0Fu], xp[i], ssum);
                ssum = fmaf((float)SELFWARE_KVALUES_IQ4NL[q[i] >> 4], xp[i + 16u], ssum);
            }
            acc = fmaf(ssum, dl, acc);
        }
    }
    acc = selfware_wave_sum(acc);
    if (lane == 0u) out[row] = acc;
}

__global__ void selfware_matvec_iq3_s(
    const u8* __restrict__ w,
    const float* __restrict__ x,
    const u32* __restrict__ iq3s_grid,
    float* __restrict__ out,
    u32 out_rows,
    u32 n_blocks
) {
    u32 row = hipBlockIdx_x;
    u32 lane = hipThreadIdx_x;
    u32 stride = (u32)warpSize;
    if (row >= out_rows) return;
    const u8* wr = w + (u64)row * n_blocks * 110u;
    float acc = 0.0f;
    for (u32 b = lane; b < n_blocks; b += stride) {
        const u8* blk = wr + (u64)b * 110u;
        float d = selfware_f16_to_f32(selfware_load_u16_le(blk));
        const u8* qs = blk + 2u;
        const u8* qh = blk + 66u;
        const u8* signs = blk + 74u;
        const u8* scales = blk + 106u;
        const float* xb = x + (u64)b * 256u;
        for (u32 ib = 0u; ib < 8u; ++ib) {
            u32 sc_nibble = (ib & 1u) ? (u32)(scales[ib >> 1] >> 4) : (u32)(scales[ib >> 1] & 0x0Fu);
            float dl = d * (float)(1u + 2u * sc_nibble);
            float ssum = 0.0f;
            for (u32 l = 0u; l < 4u; ++l) {
                u32 qidx = ib * 8u + l * 2u;
                u32 hi_bits = (u32)qh[ib];
                u32 g1 = iq3s_grid[(u32)qs[qidx]     | (((hi_bits >> (2u * l))      & 1u) << 8)];
                u32 g2 = iq3s_grid[(u32)qs[qidx + 1u] | (((hi_bits >> (2u * l + 1u)) & 1u) << 8)];
                u8 sgn = signs[ib * 4u + l];
                const float* xp = xb + ib * 32u + l * 8u;
                for (u32 k = 0u; k < 4u; ++k) {
                    float m1 = (float)((g1 >> (k * 8u)) & 0xFFu);
                    float m2 = (float)((g2 >> (k * 8u)) & 0xFFu);
                    ssum = fmaf((sgn & (1u << k))        ? -m1 : m1, xp[k],      ssum);
                    ssum = fmaf((sgn & (1u << (k + 4u))) ? -m2 : m2, xp[k + 4u], ssum);
                }
            }
            acc = fmaf(ssum, dl, acc);
        }
    }
    acc = selfware_wave_sum(acc);
    if (lane == 0u) out[row] = acc;
}

__global__ void selfware_matvec_iq3_xxs(
    const u8* __restrict__ w,
    const float* __restrict__ x,
    const u32* __restrict__ iq3xxs_grid,
    float* __restrict__ out,
    u32 out_rows,
    u32 n_blocks
) {
    u32 row = hipBlockIdx_x;
    u32 lane = hipThreadIdx_x;
    u32 stride = (u32)warpSize;
    if (row >= out_rows) return;
    const u8* wr = w + (u64)row * n_blocks * 98u;
    float acc = 0.0f;
    for (u32 b = lane; b < n_blocks; b += stride) {
        const u8* blk = wr + (u64)b * 98u;
        float d = selfware_f16_to_f32(selfware_load_u16_le(blk));
        const u8* qs = blk + 2u;
        const u8* aux_bytes = blk + 66u;
        const float* xb = x + (u64)b * 256u;
        for (u32 ib = 0u; ib < 8u; ++ib) {
            u32 aux = selfware_load_u32_le(aux_bytes + ib * 4u);
            float db = d * (0.5f + (float)(aux >> 28)) * 0.5f;
            float ssum = 0.0f;
            for (u32 l = 0u; l < 4u; ++l) {
                u32 g1 = iq3xxs_grid[qs[ib * 8u + l * 2u]];
                u32 g2 = iq3xxs_grid[qs[ib * 8u + l * 2u + 1u]];
                u8 sgn = selfware_ksign_iq2xs((aux >> (l * 7u)) & 0x7Fu);
                const float* xp = xb + ib * 32u + l * 8u;
                for (u32 k = 0u; k < 4u; ++k) {
                    float m1 = (float)((g1 >> (k * 8u)) & 0xFFu);
                    float m2 = (float)((g2 >> (k * 8u)) & 0xFFu);
                    ssum = fmaf((sgn & (1u << k))        ? -m1 : m1, xp[k],      ssum);
                    ssum = fmaf((sgn & (1u << (k + 4u))) ? -m2 : m2, xp[k + 4u], ssum);
                }
            }
            acc = fmaf(ssum, db, acc);
        }
    }
    acc = selfware_wave_sum(acc);
    if (lane == 0u) out[row] = acc;
}

__global__ void selfware_matvec_iq2_xxs(
    const u8* __restrict__ w,
    const float* __restrict__ x,
    const u64* __restrict__ iq2xxs_grid,
    float* __restrict__ out,
    u32 out_rows,
    u32 n_blocks
) {
    u32 row = hipBlockIdx_x;
    u32 lane = hipThreadIdx_x;
    u32 stride = (u32)warpSize;
    if (row >= out_rows) return;
    const u8* wr = w + (u64)row * n_blocks * 66u;
    float acc = 0.0f;
    for (u32 b = lane; b < n_blocks; b += stride) {
        const u8* blk = wr + (u64)b * 66u;
        float d = selfware_f16_to_f32(selfware_load_u16_le(blk));
        const u8* qs = blk + 2u;
        const float* xb = x + (u64)b * 256u;
        for (u32 ib = 0u; ib < 8u; ++ib) {
            u32 aux0 = selfware_load_u32_le(qs + ib * 8u);
            u32 aux1 = selfware_load_u32_le(qs + ib * 8u + 4u);
            float db = d * (0.5f + (float)(aux1 >> 28)) * 0.25f;
            float ssum = 0.0f;
            for (u32 l = 0u; l < 4u; ++l) {
                u64 g = iq2xxs_grid[(aux0 >> (l * 8u)) & 0xFFu];
                u8 sgn = selfware_ksign_iq2xs((aux1 >> (l * 7u)) & 0x7Fu);
                const float* xp = xb + ib * 32u + l * 8u;
                for (u32 k = 0u; k < 8u; ++k) {
                    float v = (float)((g >> (k * 8u)) & 0xFFu);
                    ssum = fmaf((sgn & (1u << k)) ? -v : v, xp[k], ssum);
                }
            }
            acc = fmaf(ssum, db, acc);
        }
    }
    acc = selfware_wave_sum(acc);
    if (lane == 0u) out[row] = acc;
}

__global__ void selfware_matvec_iq2_xs(
    const u8* __restrict__ w,
    const float* __restrict__ x,
    const u64* __restrict__ iq2xs_grid,
    float* __restrict__ out,
    u32 out_rows,
    u32 n_blocks
) {
    u32 row = hipBlockIdx_x;
    u32 lane = hipThreadIdx_x;
    u32 stride = (u32)warpSize;
    if (row >= out_rows) return;
    const u8* wr = w + (u64)row * n_blocks * 74u;
    float acc = 0.0f;
    for (u32 b = lane; b < n_blocks; b += stride) {
        const u8* blk = wr + (u64)b * 74u;
        float d = selfware_f16_to_f32(selfware_load_u16_le(blk));
        const u8* qs = blk + 2u;
        const u8* scales = blk + 66u;
        const float* xb = x + (u64)b * 256u;
        for (u32 ib = 0u; ib < 8u; ++ib) {
            float db0 = d * (0.5f + (float)(scales[ib] & 0x0Fu)) * 0.25f;
            float db1 = d * (0.5f + (float)(scales[ib] >> 4)) * 0.25f;
            for (u32 l = 0u; l < 4u; ++l) {
                u16 qv = selfware_load_u16_le(qs + (ib * 4u + l) * 2u);
                u64 g = iq2xs_grid[qv & 0x1FFu];
                u8 sgn = selfware_ksign_iq2xs((u32)(qv >> 9));
                float db = (l < 2u) ? db0 : db1;
                const float* xp = xb + ib * 32u + l * 8u;
                float ssum = 0.0f;
                for (u32 k = 0u; k < 8u; ++k) {
                    float v = (float)((g >> (k * 8u)) & 0xFFu);
                    ssum = fmaf((sgn & (1u << k)) ? -v : v, xp[k], ssum);
                }
                acc = fmaf(ssum, db, acc);
            }
        }
    }
    acc = selfware_wave_sum(acc);
    if (lane == 0u) out[row] = acc;
}

__global__ void selfware_matvec_iq2_s(
    const u8* __restrict__ w,
    const float* __restrict__ x,
    const u64* __restrict__ iq2s_grid,
    float* __restrict__ out,
    u32 out_rows,
    u32 n_blocks
) {
    u32 row = hipBlockIdx_x;
    u32 lane = hipThreadIdx_x;
    u32 stride = (u32)warpSize;
    if (row >= out_rows) return;
    const u8* wr = w + (u64)row * n_blocks * 82u;
    float acc = 0.0f;
    for (u32 b = lane; b < n_blocks; b += stride) {
        const u8* blk = wr + (u64)b * 82u;
        float d = selfware_f16_to_f32(selfware_load_u16_le(blk));
        const u8* qs = blk + 2u;
        const u8* signs = blk + 34u;
        const u8* qh = blk + 66u;
        const u8* scales = blk + 74u;
        const float* xb = x + (u64)b * 256u;
        for (u32 ib = 0u; ib < 8u; ++ib) {
            float db0 = d * (0.5f + (float)(scales[ib] & 0x0Fu)) * 0.25f;
            float db1 = d * (0.5f + (float)(scales[ib] >> 4)) * 0.25f;
            for (u32 l = 0u; l < 4u; ++l) {
                u32 idx = (u32)qs[ib * 4u + l] | (((u32)(qh[ib] >> (2u * l)) & 3u) << 8);
                u64 g = iq2s_grid[idx];
                u8 sgn = signs[ib * 4u + l];
                float db = (l < 2u) ? db0 : db1;
                const float* xp = xb + ib * 32u + l * 8u;
                float ssum = 0.0f;
                for (u32 k = 0u; k < 8u; ++k) {
                    float v = (float)((g >> (k * 8u)) & 0xFFu);
                    ssum = fmaf((sgn & (1u << k)) ? -v : v, xp[k], ssum);
                }
                acc = fmaf(ssum, db, acc);
            }
        }
    }
    acc = selfware_wave_sum(acc);
    if (lane == 0u) out[row] = acc;
}

__global__ void selfware_matvec_iq1_s(
    const u8* __restrict__ w,
    const float* __restrict__ x,
    const u64* __restrict__ iq1s_grid,
    float* __restrict__ out,
    u32 out_rows,
    u32 n_blocks
) {
    u32 row = hipBlockIdx_x;
    u32 lane = hipThreadIdx_x;
    u32 stride = (u32)warpSize;
    if (row >= out_rows) return;
    const u8* wr = w + (u64)row * n_blocks * 50u;
    float acc = 0.0f;
    for (u32 b = lane; b < n_blocks; b += stride) {
        const u8* blk = wr + (u64)b * 50u;
        float d = selfware_f16_to_f32(selfware_load_u16_le(blk));
        const u8* qs = blk + 2u;
        const u8* qh = blk + 34u;
        const float* xb = x + (u64)b * 256u;
        for (u32 ib = 0u; ib < 8u; ++ib) {
            u16 h = selfware_load_u16_le(qh + ib * 2u);
            float dl = d * (float)(2 * (i32)((h >> 12) & 7u) + 1);
            float delta = (h & 0x8000u) ? -0.125f : 0.125f;
            float ssum = 0.0f;
            for (u32 l = 0u; l < 4u; ++l) {
                u32 idx = (u32)qs[ib * 4u + l] | (((u32)(h >> (3u * l)) & 7u) << 8);
                u64 g = iq1s_grid[idx];
                const float* xp = xb + ib * 32u + l * 8u;
                for (u32 k = 0u; k < 8u; ++k) {
                    i8 gv = (i8)((g >> (k * 8u)) & 0xFFu);
                    ssum = fmaf((float)gv + delta, xp[k], ssum);
                }
            }
            acc = fmaf(ssum, dl, acc);
        }
    }
    acc = selfware_wave_sum(acc);
    if (lane == 0u) out[row] = acc;
}

__global__ void selfware_matvec_iq1_m(
    const u8* __restrict__ w,
    const float* __restrict__ x,
    const u64* __restrict__ iq1s_grid,
    float* __restrict__ out,
    u32 out_rows,
    u32 n_blocks
) {
    u32 row = hipBlockIdx_x;
    u32 lane = hipThreadIdx_x;
    u32 stride = (u32)warpSize;
    if (row >= out_rows) return;
    const u8* wr = w + (u64)row * n_blocks * 56u;
    float acc = 0.0f;
    for (u32 b = lane; b < n_blocks; b += stride) {
        const u8* blk = wr + (u64)b * 56u;
        const u8* qs = blk;
        const u8* qh = blk + 32u;
        const u8* sc = blk + 48u;
        u16 sc0 = selfware_load_u16_le(sc);
        u16 sc1 = selfware_load_u16_le(sc + 2u);
        u16 sc2 = selfware_load_u16_le(sc + 4u);
        u16 sc3 = selfware_load_u16_le(sc + 6u);
        u16 d_bits = (u16)((sc0 >> 12) | ((sc1 >> 8) & 0x00F0u) | ((sc2 >> 4) & 0x0F00u) | (sc3 & 0xF000u));
        float d = selfware_f16_to_f32(d_bits);
        const float* xb = x + (u64)b * 256u;
        for (u32 ib = 0u; ib < 8u; ++ib) {
            u16 sc_word = selfware_load_u16_le(sc + (ib >> 1) * 2u);
            u32 s_shift = (ib & 1u) ? 6u : 0u;
            float dl0 = d * (float)(2 * (i32)((sc_word >> s_shift) & 7u) + 1);
            float dl1 = d * (float)(2 * (i32)((sc_word >> (s_shift + 3u)) & 7u) + 1);
            for (u32 l = 0u; l < 4u; ++l) {
                u8 hb = qh[ib * 2u + (l >> 1)];
                u32 shift = (l & 1u) ? 4u : 0u;
                u32 idx = (u32)qs[ib * 4u + l] | (((u32)(hb >> shift) & 7u) << 8);
                float delta = ((hb >> (shift + 3u)) & 1u) ? -0.125f : 0.125f;
                float dl = (l < 2u) ? dl0 : dl1;
                u64 g = iq1s_grid[idx];
                const float* xp = xb + ib * 32u + l * 8u;
                float ssum = 0.0f;
                for (u32 k = 0u; k < 8u; ++k) {
                    i8 gv = (i8)((g >> (k * 8u)) & 0xFFu);
                    ssum = fmaf((float)gv + delta, xp[k], ssum);
                }
                acc = fmaf(ssum, dl, acc);
            }
        }
    }
    acc = selfware_wave_sum(acc);
    if (lane == 0u) out[row] = acc;
}

// 23-24. Q2_0 (18B / 64W) & PTQ1_0 (28B / 128W Ternary-Bonsai-2.5-27B)

__global__ void selfware_matvec_q2_0(
    const u8* __restrict__ w,
    const float* __restrict__ x,
    float* __restrict__ out,
    u32 out_rows,
    u32 n_blocks
) {
    u32 row = hipBlockIdx_x;
    u32 lane = hipThreadIdx_x;
    u32 stride = (u32)warpSize;
    if (row >= out_rows) return;
    const u8* wr = w + (u64)row * n_blocks * 18u;
    float acc = 0.0f;
    for (u32 b = lane; b < n_blocks; b += stride) {
        const u8* blk = wr + (u64)b * 18u;
        float d = selfware_f16_to_f32(selfware_load_u16_le(blk));
        const u8* qs = blk + 2u;
        const float* xb = x + (u64)b * 64u;
        float bsum = 0.0f;
        for (u32 i = 0u; i < 16u; ++i) {
            u8 byte_v = qs[i];
            for (u32 s = 0u; s < 4u; ++s) {
                i32 q = (i32)((byte_v >> (2u * s)) & 3u) - 1;
                bsum = fmaf((float)q, xb[i * 4u + s], bsum);
            }
        }
        acc = fmaf(bsum, d, acc);
    }
    acc = selfware_wave_sum(acc);
    if (lane == 0u) out[row] = acc;
}

__global__ void selfware_matvec_ptq1_0(
    const u8* __restrict__ w,
    const float* __restrict__ x,
    float* __restrict__ out,
    u32 out_rows,
    u32 n_blocks
) {
    u32 row = hipBlockIdx_x;
    u32 lane = hipThreadIdx_x;
    u32 stride = (u32)warpSize;
    if (row >= out_rows) return;
    const u8* wr = w + (u64)row * n_blocks * 28u;
    float acc = 0.0f;
    for (u32 b = lane; b < n_blocks; b += stride) {
        const u8* blk = wr + (u64)b * 28u;
        const float* xb = x + (u64)b * 128u;
        float d = selfware_f16_to_f32(selfware_load_u16_le(blk + 26u));
        float bsum = 0.0f;
        for (u32 i = 0u; i < 16u; ++i) {
            u32 bv = blk[i];
            for (u32 m = 0u; m < 5u; ++m) {
                u32 prod = bv * 3u;
                i32 trit = (i32)(prod >> 8) - 1;
                bv = prod & 0xFFu;
                bsum = fmaf((float)trit, xb[m * 16u + i], bsum);
            }
        }
        for (u32 i = 0u; i < 8u; ++i) {
            u32 bv = blk[16u + i];
            for (u32 m = 0u; m < 5u; ++m) {
                u32 prod = bv * 3u;
                i32 trit = (i32)(prod >> 8) - 1;
                bv = prod & 0xFFu;
                bsum = fmaf((float)trit, xb[80u + m * 8u + i], bsum);
            }
        }
        for (u32 i = 0u; i < 2u; ++i) {
            u32 bv = blk[24u + i];
            for (u32 m = 0u; m < 4u; ++m) {
                u32 prod = bv * 3u;
                i32 trit = (i32)(prod >> 8) - 1;
                bv = prod & 0xFFu;
                bsum = fmaf((float)trit, xb[120u + m * 2u + i], bsum);
            }
        }
        acc = fmaf(bsum, d, acc);
    }
    acc = selfware_wave_sum(acc);
    if (lane == 0u) out[row] = acc;
}

// 25-36. Fused Multi-Token Prefill GEMM Kernels (TILE_B = 8, Wave32/Wave64 agnostic)

__global__ void selfware_matvec_mt_f32(
    const float* __restrict__ w,
    const float* __restrict__ x_batch,
    float* __restrict__ out_batch,
    u32 out_rows,
    u32 in_cols,
    u32 batch_size,
    u32 x_stride,
    u32 out_stride
) {
    u32 row = hipBlockIdx_x;
    u32 t_base = hipBlockIdx_y * 8u;
    u32 lane = hipThreadIdx_x;
    u32 stride = (u32)warpSize;
    if (row >= out_rows || t_base >= batch_size) return;
    u32 t_count = batch_size - t_base;
    if (t_count > 8u) t_count = 8u;
    const float* wr = w + (u64)row * in_cols;
    float acc[8];
    for (u32 t = 0u; t < 8u; ++t) acc[t] = 0.0f;
    for (u32 c = lane; c < in_cols; c += stride) {
        float wv = wr[c];
        for (u32 t = 0u; t < t_count; ++t) {
            acc[t] = fmaf(wv, x_batch[(u64)(t_base + t) * x_stride + c], acc[t]);
        }
    }
    for (u32 t = 0u; t < t_count; ++t) {
        float sum = selfware_wave_sum(acc[t]);
        if (lane == 0u) out_batch[(u64)(t_base + t) * out_stride + row] = sum;
    }
}

__global__ void selfware_matvec_mt_f16(
    const u16* __restrict__ w,
    const float* __restrict__ x_batch,
    float* __restrict__ out_batch,
    u32 out_rows,
    u32 in_cols,
    u32 batch_size,
    u32 x_stride,
    u32 out_stride
) {
    u32 row = hipBlockIdx_x;
    u32 t_base = hipBlockIdx_y * 8u;
    u32 lane = hipThreadIdx_x;
    u32 stride = (u32)warpSize;
    if (row >= out_rows || t_base >= batch_size) return;
    u32 t_count = batch_size - t_base;
    if (t_count > 8u) t_count = 8u;
    const u16* wr = w + (u64)row * in_cols;
    float acc[8];
    for (u32 t = 0u; t < 8u; ++t) acc[t] = 0.0f;
    for (u32 c = lane; c < in_cols; c += stride) {
        float wv = selfware_f16_to_f32(wr[c]);
        for (u32 t = 0u; t < t_count; ++t) {
            acc[t] = fmaf(wv, x_batch[(u64)(t_base + t) * x_stride + c], acc[t]);
        }
    }
    for (u32 t = 0u; t < t_count; ++t) {
        float sum = selfware_wave_sum(acc[t]);
        if (lane == 0u) out_batch[(u64)(t_base + t) * out_stride + row] = sum;
    }
}

__global__ void selfware_matvec_mt_bf16(
    const u16* __restrict__ w,
    const float* __restrict__ x_batch,
    float* __restrict__ out_batch,
    u32 out_rows,
    u32 in_cols,
    u32 batch_size,
    u32 x_stride,
    u32 out_stride
) {
    u32 row = hipBlockIdx_x;
    u32 t_base = hipBlockIdx_y * 8u;
    u32 lane = hipThreadIdx_x;
    u32 stride = (u32)warpSize;
    if (row >= out_rows || t_base >= batch_size) return;
    u32 t_count = batch_size - t_base;
    if (t_count > 8u) t_count = 8u;
    const u16* wr = w + (u64)row * in_cols;
    float acc[8];
    for (u32 t = 0u; t < 8u; ++t) acc[t] = 0.0f;
    for (u32 c = lane; c < in_cols; c += stride) {
        float wv = selfware_bf16_to_f32(wr[c]);
        for (u32 t = 0u; t < t_count; ++t) {
            acc[t] = fmaf(wv, x_batch[(u64)(t_base + t) * x_stride + c], acc[t]);
        }
    }
    for (u32 t = 0u; t < t_count; ++t) {
        float sum = selfware_wave_sum(acc[t]);
        if (lane == 0u) out_batch[(u64)(t_base + t) * out_stride + row] = sum;
    }
}

__global__ void selfware_matvec_mt_q8_0(
    const u8* __restrict__ w,
    const u8* __restrict__ x_batch_q8,
    float* __restrict__ out_batch,
    u32 out_rows,
    u32 n_blocks,
    u32 batch_size,
    u32 x_stride_bytes,
    u32 out_stride
) {
    u32 row = hipBlockIdx_x;
    u32 t_base = hipBlockIdx_y * 8u;
    u32 lane = hipThreadIdx_x;
    u32 stride = (u32)warpSize;
    if (row >= out_rows || t_base >= batch_size) return;
    u32 t_count = batch_size - t_base;
    if (t_count > 8u) t_count = 8u;
    const u8* wr = w + (u64)row * n_blocks * 34u;
    float acc[8];
    for (u32 t = 0u; t < 8u; ++t) acc[t] = 0.0f;
    for (u32 b = lane; b < n_blocks; b += stride) {
        const u8* bw = wr + (u64)b * 34u;
        float dw = selfware_f16_to_f32(selfware_load_u16_le(bw));
        i32 wa[8];
        for (u32 g = 0u; g < 8u; ++g) {
            wa[g] = (i32)selfware_load_u32_le(bw + 2u + g * 4u);
        }
        for (u32 t = 0u; t < t_count; ++t) {
            const u8* bx = x_batch_q8 + (u64)(t_base + t) * x_stride_bytes + (u64)b * 34u;
            float scale = dw * selfware_f16_to_f32(selfware_load_u16_le(bx));
            i32 isum = 0;
            for (u32 g = 0u; g < 8u; ++g) {
                isum = selfware_sdot4(wa[g], (i32)selfware_load_u32_le(bx + 2u + g * 4u), isum);
            }
            acc[t] = fmaf((float)isum, scale, acc[t]);
        }
    }
    for (u32 t = 0u; t < t_count; ++t) {
        float sum = selfware_wave_sum(acc[t]);
        if (lane == 0u) out_batch[(u64)(t_base + t) * out_stride + row] = sum;
    }
}

__global__ void selfware_matvec_mt_q4_0(
    const u8* __restrict__ w,
    const u8* __restrict__ x_batch_q8,
    float* __restrict__ out_batch,
    u32 out_rows,
    u32 n_blocks,
    u32 batch_size,
    u32 x_stride_bytes,
    u32 out_stride
) {
    u32 row = hipBlockIdx_x;
    u32 t_base = hipBlockIdx_y * 8u;
    u32 lane = hipThreadIdx_x;
    u32 stride = (u32)warpSize;
    if (row >= out_rows || t_base >= batch_size) return;
    u32 t_count = batch_size - t_base;
    if (t_count > 8u) t_count = 8u;
    const u8* wr = w + (u64)row * n_blocks * 18u;
    float acc[8];
    for (u32 t = 0u; t < 8u; ++t) acc[t] = 0.0f;
    for (u32 b = lane; b < n_blocks; b += stride) {
        const u8* bw = wr + (u64)b * 18u;
        float dw = selfware_f16_to_f32(selfware_load_u16_le(bw));
        i32 lo[4], hi[4];
        for (u32 g = 0u; g < 4u; ++g) {
            u32 packed = selfware_load_u32_le(bw + 2u + g * 4u);
            lo[g] = (i32)(packed & 0x0F0F0F0Fu);
            hi[g] = (i32)((packed >> 4) & 0x0F0F0F0Fu);
        }
        for (u32 t = 0u; t < t_count; ++t) {
            const u8* bx = x_batch_q8 + (u64)(t_base + t) * x_stride_bytes + (u64)b * 34u;
            float scale = dw * selfware_f16_to_f32(selfware_load_u16_le(bx));
            i32 dot = 0;
            i32 sumx = 0;
            for (u32 g = 0u; g < 4u; ++g) {
                i32 xlo = (i32)selfware_load_u32_le(bx + 2u + g * 4u);
                i32 xhi = (i32)selfware_load_u32_le(bx + 18u + g * 4u);
                dot  = selfware_sdot4(lo[g], xlo, dot);
                dot  = selfware_sdot4(hi[g], xhi, dot);
                sumx = selfware_sdot4(0x01010101, xlo, sumx);
                sumx = selfware_sdot4(0x01010101, xhi, sumx);
            }
            acc[t] = fmaf((float)(dot - (sumx << 3)), scale, acc[t]);
        }
    }
    for (u32 t = 0u; t < t_count; ++t) {
        float sum = selfware_wave_sum(acc[t]);
        if (lane == 0u) out_batch[(u64)(t_base + t) * out_stride + row] = sum;
    }
}

__global__ void selfware_matvec_mt_q4_k(
    const u8* __restrict__ w,
    const float* __restrict__ x_batch,
    float* __restrict__ out_batch,
    u32 out_rows,
    u32 n_blocks,
    u32 batch_size,
    u32 x_stride,
    u32 out_stride
) {
    u32 row = hipBlockIdx_x;
    u32 t_base = hipBlockIdx_y * 8u;
    u32 lane = hipThreadIdx_x;
    u32 stride = (u32)warpSize;
    if (row >= out_rows || t_base >= batch_size) return;
    u32 t_count = batch_size - t_base;
    if (t_count > 8u) t_count = 8u;
    const u8* wr = w + (u64)row * n_blocks * 144u;
    float acc[8];
    for (u32 t = 0u; t < 8u; ++t) acc[t] = 0.0f;
    for (u32 b = lane; b < n_blocks; b += stride) {
        const u8* blk = wr + (u64)b * 144u;
        float d = selfware_f16_to_f32(selfware_load_u16_le(blk));
        float dmin = selfware_f16_to_f32(selfware_load_u16_le(blk + 2u));
        const u8* sc = blk + 4u;
        const u8* qs = blk + 16u;
        for (u32 j = 0u; j < 4u; ++j) {
            u32 s0, m0, s1, m1;
            selfware_q4k_scale_min(2u * j, sc, &s0, &m0);
            selfware_q4k_scale_min(2u * j + 1u, sc, &s1, &m1);
            float d0 = d * (float)s0;
            float dm0 = dmin * (float)m0;
            float d1 = d * (float)s1;
            float dm1 = dmin * (float)m1;
            const u8* q = qs + j * 32u;
            u32 x_off = b * 256u + j * 64u;
            for (u32 l = 0u; l < 32u; ++l) {
                float w0 = d0 * (float)(q[l] & 0x0Fu) - dm0;
                float w1 = d1 * (float)(q[l] >> 4) - dm1;
                for (u32 t = 0u; t < t_count; ++t) {
                    const float* x0 = x_batch + (u64)(t_base + t) * x_stride + x_off;
                    acc[t] = fmaf(w0, x0[l], acc[t]);
                    acc[t] = fmaf(w1, x0[l + 32u], acc[t]);
                }
            }
        }
    }
    for (u32 t = 0u; t < t_count; ++t) {
        float sum = selfware_wave_sum(acc[t]);
        if (lane == 0u) out_batch[(u64)(t_base + t) * out_stride + row] = sum;
    }
}

__global__ void selfware_matvec_mt_q5_k(
    const u8* __restrict__ w,
    const float* __restrict__ x_batch,
    float* __restrict__ out_batch,
    u32 out_rows,
    u32 n_blocks,
    u32 batch_size,
    u32 x_stride,
    u32 out_stride
) {
    u32 row = hipBlockIdx_x;
    u32 t_base = hipBlockIdx_y * 8u;
    u32 lane = hipThreadIdx_x;
    u32 stride = (u32)warpSize;
    if (row >= out_rows || t_base >= batch_size) return;
    u32 t_count = batch_size - t_base;
    if (t_count > 8u) t_count = 8u;
    const u8* wr = w + (u64)row * n_blocks * 176u;
    float acc[8];
    for (u32 t = 0u; t < 8u; ++t) acc[t] = 0.0f;
    for (u32 b = lane; b < n_blocks; b += stride) {
        const u8* blk = wr + (u64)b * 176u;
        float d = selfware_f16_to_f32(selfware_load_u16_le(blk));
        float dmin = selfware_f16_to_f32(selfware_load_u16_le(blk + 2u));
        const u8* sc = blk + 4u;
        const u8* qh = blk + 16u;
        const u8* qs = blk + 48u;
        u8 u1 = 1u;
        u8 u2 = 2u;
        for (u32 j = 0u; j < 4u; ++j) {
            u32 s0, m0, s1, m1;
            selfware_q4k_scale_min(2u * j, sc, &s0, &m0);
            selfware_q4k_scale_min(2u * j + 1u, sc, &s1, &m1);
            float d0 = d * (float)s0;
            float dm0 = dmin * (float)m0;
            float d1 = d * (float)s1;
            float dm1 = dmin * (float)m1;
            const u8* q = qs + j * 32u;
            u32 x_off = b * 256u + j * 64u;
            for (u32 l = 0u; l < 32u; ++l) {
                u32 q0 = (u32)(q[l] & 0x0Fu) + ((qh[l] & u1) ? 16u : 0u);
                u32 q1 = (u32)(q[l] >> 4) + ((qh[l] & u2) ? 16u : 0u);
                float w0 = d0 * (float)q0 - dm0;
                float w1 = d1 * (float)q1 - dm1;
                for (u32 t = 0u; t < t_count; ++t) {
                    const float* x0 = x_batch + (u64)(t_base + t) * x_stride + x_off;
                    acc[t] = fmaf(w0, x0[l], acc[t]);
                    acc[t] = fmaf(w1, x0[l + 32u], acc[t]);
                }
            }
            u1 <<= 2;
            u2 <<= 2;
        }
    }
    for (u32 t = 0u; t < t_count; ++t) {
        float sum = selfware_wave_sum(acc[t]);
        if (lane == 0u) out_batch[(u64)(t_base + t) * out_stride + row] = sum;
    }
}

__global__ void selfware_matvec_mt_q6_k(
    const u8* __restrict__ w,
    const float* __restrict__ x_batch,
    float* __restrict__ out_batch,
    u32 out_rows,
    u32 n_blocks,
    u32 batch_size,
    u32 x_stride,
    u32 out_stride
) {
    u32 row = hipBlockIdx_x;
    u32 t_base = hipBlockIdx_y * 8u;
    u32 lane = hipThreadIdx_x;
    u32 stride = (u32)warpSize;
    if (row >= out_rows || t_base >= batch_size) return;
    u32 t_count = batch_size - t_base;
    if (t_count > 8u) t_count = 8u;
    const u8* wr = w + (u64)row * n_blocks * 210u;
    float acc[8];
    for (u32 t = 0u; t < 8u; ++t) acc[t] = 0.0f;
    for (u32 b = lane; b < n_blocks; b += stride) {
        const u8* blk = wr + (u64)b * 210u;
        const u8* ql = blk;
        const u8* qh = blk + 128u;
        const i8* sc = (const i8*)(blk + 192u);
        float d = selfware_f16_to_f32(selfware_load_u16_le(blk + 208u));
        for (u32 half_i = 0u; half_i < 2u; ++half_i) {
            const u8* qlp = ql + half_i * 64u;
            const u8* qhp = qh + half_i * 32u;
            const i8* scp = sc + half_i * 8u;
            u32 x_off = b * 256u + half_i * 128u;
            for (u32 l = 0u; l < 32u; ++l) {
                u32 is = l / 16u;
                i32 q1 = (i32)((qlp[l] & 0x0Fu) | (((qhp[l] >> 0) & 3u) << 4)) - 32;
                i32 q2 = (i32)((qlp[l + 32u] & 0x0Fu) | (((qhp[l] >> 2) & 3u) << 4)) - 32;
                i32 q3 = (i32)((qlp[l] >> 4) | (((qhp[l] >> 4) & 3u) << 4)) - 32;
                i32 q4 = (i32)((qlp[l + 32u] >> 4) | (((qhp[l] >> 6) & 3u) << 4)) - 32;
                float w1 = d * (float)scp[is + 0u] * (float)q1;
                float w2 = d * (float)scp[is + 2u] * (float)q2;
                float w3 = d * (float)scp[is + 4u] * (float)q3;
                float w4 = d * (float)scp[is + 6u] * (float)q4;
                for (u32 t = 0u; t < t_count; ++t) {
                    const float* xp = x_batch + (u64)(t_base + t) * x_stride + x_off;
                    acc[t] = fmaf(w1, xp[l + 0u], acc[t]);
                    acc[t] = fmaf(w2, xp[l + 32u], acc[t]);
                    acc[t] = fmaf(w3, xp[l + 64u], acc[t]);
                    acc[t] = fmaf(w4, xp[l + 96u], acc[t]);
                }
            }
        }
    }
    for (u32 t = 0u; t < t_count; ++t) {
        float sum = selfware_wave_sum(acc[t]);
        if (lane == 0u) out_batch[(u64)(t_base + t) * out_stride + row] = sum;
    }
}

__global__ void selfware_matvec_mt_iq4_nl(
    const u8* __restrict__ w,
    const float* __restrict__ x_batch,
    float* __restrict__ out_batch,
    u32 out_rows,
    u32 n_blocks,
    u32 batch_size,
    u32 x_stride,
    u32 out_stride
) {
    u32 row = hipBlockIdx_x;
    u32 t_base = hipBlockIdx_y * 8u;
    u32 lane = hipThreadIdx_x;
    u32 stride = (u32)warpSize;
    if (row >= out_rows || t_base >= batch_size) return;
    u32 t_count = batch_size - t_base;
    if (t_count > 8u) t_count = 8u;
    const u8* wr = w + (u64)row * n_blocks * 18u;
    float acc[8];
    for (u32 t = 0u; t < 8u; ++t) acc[t] = 0.0f;
    for (u32 b = lane; b < n_blocks; b += stride) {
        const u8* blk = wr + (u64)b * 18u;
        float d = selfware_f16_to_f32(selfware_load_u16_le(blk));
        const u8* qs = blk + 2u;
        float bsum[8];
        for (u32 t = 0u; t < 8u; ++t) bsum[t] = 0.0f;
        for (u32 i = 0u; i < 16u; ++i) {
            float w0 = (float)SELFWARE_KVALUES_IQ4NL[qs[i] & 0x0Fu];
            float w1 = (float)SELFWARE_KVALUES_IQ4NL[qs[i] >> 4];
            for (u32 t = 0u; t < t_count; ++t) {
                const float* xb = x_batch + (u64)(t_base + t) * x_stride + (u64)b * 32u;
                bsum[t] = fmaf(w0, xb[i], bsum[t]);
                bsum[t] = fmaf(w1, xb[i + 16u], bsum[t]);
            }
        }
        for (u32 t = 0u; t < t_count; ++t) {
            acc[t] = fmaf(bsum[t], d, acc[t]);
        }
    }
    for (u32 t = 0u; t < t_count; ++t) {
        float sum = selfware_wave_sum(acc[t]);
        if (lane == 0u) out_batch[(u64)(t_base + t) * out_stride + row] = sum;
    }
}

__global__ void selfware_matvec_mt_iq4_xs(
    const u8* __restrict__ w,
    const float* __restrict__ x_batch,
    float* __restrict__ out_batch,
    u32 out_rows,
    u32 n_blocks,
    u32 batch_size,
    u32 x_stride,
    u32 out_stride
) {
    u32 row = hipBlockIdx_x;
    u32 t_base = hipBlockIdx_y * 8u;
    u32 lane = hipThreadIdx_x;
    u32 stride = (u32)warpSize;
    if (row >= out_rows || t_base >= batch_size) return;
    u32 t_count = batch_size - t_base;
    if (t_count > 8u) t_count = 8u;
    const u8* wr = w + (u64)row * n_blocks * 136u;
    float acc[8];
    for (u32 t = 0u; t < 8u; ++t) acc[t] = 0.0f;
    for (u32 b = lane; b < n_blocks; b += stride) {
        const u8* blk = wr + (u64)b * 136u;
        float d = selfware_f16_to_f32(selfware_load_u16_le(blk));
        u16 scales_h = selfware_load_u16_le(blk + 2u);
        const u8* scales_l = blk + 4u;
        const u8* qs = blk + 8u;
        for (u32 ib = 0u; ib < 8u; ++ib) {
            u32 ls = (u32)(((scales_l[ib >> 1] >> (4u * (ib & 1u))) & 0x0Fu)
                   | (((scales_h >> (2u * ib)) & 3u) << 4));
            float dl = d * (float)((i32)ls - 32);
            const u8* q = qs + ib * 16u;
            u32 x_off = b * 256u + ib * 32u;
            float ssum[8];
            for (u32 t = 0u; t < 8u; ++t) ssum[t] = 0.0f;
            for (u32 i = 0u; i < 16u; ++i) {
                float w0 = (float)SELFWARE_KVALUES_IQ4NL[q[i] & 0x0Fu];
                float w1 = (float)SELFWARE_KVALUES_IQ4NL[q[i] >> 4];
                for (u32 t = 0u; t < t_count; ++t) {
                    const float* xp = x_batch + (u64)(t_base + t) * x_stride + x_off;
                    ssum[t] = fmaf(w0, xp[i], ssum[t]);
                    ssum[t] = fmaf(w1, xp[i + 16u], ssum[t]);
                }
            }
            for (u32 t = 0u; t < t_count; ++t) {
                acc[t] = fmaf(ssum[t], dl, acc[t]);
            }
        }
    }
    for (u32 t = 0u; t < t_count; ++t) {
        float sum = selfware_wave_sum(acc[t]);
        if (lane == 0u) out_batch[(u64)(t_base + t) * out_stride + row] = sum;
    }
}

__global__ void selfware_matvec_mt_q2_0(
    const u8* __restrict__ w,
    const float* __restrict__ x_batch,
    float* __restrict__ out_batch,
    u32 out_rows,
    u32 n_blocks,
    u32 batch_size,
    u32 x_stride,
    u32 out_stride
) {
    u32 row = hipBlockIdx_x;
    u32 t_base = hipBlockIdx_y * 8u;
    u32 lane = hipThreadIdx_x;
    u32 stride = (u32)warpSize;
    if (row >= out_rows || t_base >= batch_size) return;
    u32 t_count = batch_size - t_base;
    if (t_count > 8u) t_count = 8u;
    const u8* wr = w + (u64)row * n_blocks * 18u;
    float acc[8];
    for (u32 t = 0u; t < 8u; ++t) acc[t] = 0.0f;
    for (u32 b = lane; b < n_blocks; b += stride) {
        const u8* blk = wr + (u64)b * 18u;
        float d = selfware_f16_to_f32(selfware_load_u16_le(blk));
        const u8* qs = blk + 2u;
        float bsum[8];
        for (u32 t = 0u; t < 8u; ++t) bsum[t] = 0.0f;
        for (u32 i = 0u; i < 16u; ++i) {
            u8 byte_v = qs[i];
            for (u32 s = 0u; s < 4u; ++s) {
                i32 q = (i32)((byte_v >> (2u * s)) & 3u) - 1;
                float wv = (float)q;
                u32 xi = i * 4u + s;
                for (u32 t = 0u; t < t_count; ++t) {
                    const float* xb = x_batch + (u64)(t_base + t) * x_stride + (u64)b * 64u;
                    bsum[t] = fmaf(wv, xb[xi], bsum[t]);
                }
            }
        }
        for (u32 t = 0u; t < t_count; ++t) {
            acc[t] = fmaf(bsum[t], d, acc[t]);
        }
    }
    for (u32 t = 0u; t < t_count; ++t) {
        float sum = selfware_wave_sum(acc[t]);
        if (lane == 0u) out_batch[(u64)(t_base + t) * out_stride + row] = sum;
    }
}

__global__ void selfware_matvec_mt_ptq1_0(
    const u8* __restrict__ w,
    const float* __restrict__ x_batch,
    float* __restrict__ out_batch,
    u32 out_rows,
    u32 n_blocks,
    u32 batch_size,
    u32 x_stride,
    u32 out_stride
) {
    u32 row = hipBlockIdx_x;
    u32 t_base = hipBlockIdx_y * 8u;
    u32 lane = hipThreadIdx_x;
    u32 stride = (u32)warpSize;
    if (row >= out_rows || t_base >= batch_size) return;
    u32 t_count = batch_size - t_base;
    if (t_count > 8u) t_count = 8u;
    const u8* wr = w + (u64)row * n_blocks * 28u;
    float acc[8];
    for (u32 t = 0u; t < 8u; ++t) acc[t] = 0.0f;
    for (u32 b = lane; b < n_blocks; b += stride) {
        const u8* blk = wr + (u64)b * 28u;
        float d = selfware_f16_to_f32(selfware_load_u16_le(blk + 26u));
        float bsum[8];
        for (u32 t = 0u; t < 8u; ++t) bsum[t] = 0.0f;
        for (u32 i = 0u; i < 16u; ++i) {
            u32 bv = blk[i];
            for (u32 m = 0u; m < 5u; ++m) {
                u32 prod = bv * 3u;
                i32 trit = (i32)(prod >> 8) - 1;
                bv = prod & 0xFFu;
                float wv = (float)trit;
                u32 xi = m * 16u + i;
                for (u32 t = 0u; t < t_count; ++t) {
                    const float* xb = x_batch + (u64)(t_base + t) * x_stride + (u64)b * 128u;
                    bsum[t] = fmaf(wv, xb[xi], bsum[t]);
                }
            }
        }
        for (u32 i = 0u; i < 8u; ++i) {
            u32 bv = blk[16u + i];
            for (u32 m = 0u; m < 5u; ++m) {
                u32 prod = bv * 3u;
                i32 trit = (i32)(prod >> 8) - 1;
                bv = prod & 0xFFu;
                float wv = (float)trit;
                u32 xi = 80u + m * 8u + i;
                for (u32 t = 0u; t < t_count; ++t) {
                    const float* xb = x_batch + (u64)(t_base + t) * x_stride + (u64)b * 128u;
                    bsum[t] = fmaf(wv, xb[xi], bsum[t]);
                }
            }
        }
        for (u32 i = 0u; i < 2u; ++i) {
            u32 bv = blk[24u + i];
            for (u32 m = 0u; m < 4u; ++m) {
                u32 prod = bv * 3u;
                i32 trit = (i32)(prod >> 8) - 1;
                bv = prod & 0xFFu;
                float wv = (float)trit;
                u32 xi = 120u + m * 2u + i;
                for (u32 t = 0u; t < t_count; ++t) {
                    const float* xb = x_batch + (u64)(t_base + t) * x_stride + (u64)b * 128u;
                    bsum[t] = fmaf(wv, xb[xi], bsum[t]);
                }
            }
        }
        for (u32 t = 0u; t < t_count; ++t) {
            acc[t] = fmaf(bsum[t], d, acc[t]);
        }
    }
    for (u32 t = 0u; t < t_count; ++t) {
        float sum = selfware_wave_sum(acc[t]);
        if (lane == 0u) out_batch[(u64)(t_base + t) * out_stride + row] = sum;
    }
}

// Elementwise, Norm, RoPE, and PrismML Hadamard

__global__ void selfware_rmsnorm_f32(
    const float* __restrict__ x,
    const float* __restrict__ weight,
    float* __restrict__ out,
    u32 dim,
    float eps
) {
    u32 lane = hipThreadIdx_x;
    u32 stride = (u32)warpSize;
    float ss = 0.0f;
    for (u32 i = lane; i < dim; i += stride) {
        float v = x[i];
        ss = fmaf(v, v, ss);
    }
    ss = selfware_wave_sum(ss);
    float inv_rms = rsqrtf(ss / (float)dim + eps);
    inv_rms = __shfl(inv_rms, 0);
    for (u32 i = lane; i < dim; i += stride) {
        out[i] = x[i] * inv_rms * weight[i];
    }
}

__global__ void selfware_silu_mul_f32(
    const float* __restrict__ gate,
    const float* __restrict__ up,
    float* __restrict__ out,
    u32 dim
) {
    u32 i = hipBlockIdx_x * hipBlockDim_x + hipThreadIdx_x;
    if (i >= dim) return;
    float g = gate[i];
    out[i] = (g / (1.0f + expf(-g))) * up[i];
}

__global__ void selfware_geglu_mul_f32(
    const float* __restrict__ gate,
    const float* __restrict__ up,
    float* __restrict__ out,
    u32 dim
) {
    u32 i = hipBlockIdx_x * hipBlockDim_x + hipThreadIdx_x;
    if (i >= dim) return;
    float g = gate[i];
    float z = 0.7978845608028654f * (g + 0.044715f * g * g * g);
    out[i] = (0.5f * g * (1.0f + tanhf(z))) * up[i];
}

__global__ void selfware_rope_neox_f32(
    float* __restrict__ qk,
    u32 n_heads,
    u32 head_dim,
    u32 rot_dim,
    u32 pos,
    float theta_base
) {
    u32 idx = hipBlockIdx_x * hipBlockDim_x + hipThreadIdx_x;
    u32 half_rot = rot_dim >> 1;
    if (idx >= n_heads * half_rot) return;
    u32 h = idx / half_rot;
    u32 i = idx % half_rot;
    float freq = powf(theta_base, -2.0f * (float)i / (float)rot_dim);
    float angle = (float)pos * freq;
    float c = cosf(angle);
    float s = sinf(angle);
    float* base = qk + (u64)h * head_dim;
    float x0 = base[i];
    float x1 = base[i + half_rot];
    base[i]            = x0 * c - x1 * s;
    base[i + half_rot] = x0 * s + x1 * c;
}

__global__ void selfware_prism_hadamard_128(
    float* __restrict__ x,
    u32 n_blocks
) {
    __shared__ float smem[128];
    u32 blk = hipBlockIdx_x;
    u32 tid = hipThreadIdx_x;
    if (blk >= n_blocks) return;
    float* base = x + (u64)blk * 128u;
    if (tid < 128u) {
        smem[tid] = base[tid];
    }
    __syncthreads();
    for (u32 step = 1u; step < 128u; step <<= 1) {
        float v = 0.0f;
        if (tid < 128u) {
            u32 partner = tid ^ step;
            float a = smem[tid];
            float b = smem[partner];
            v = (tid < partner) ? (a + b) : (b - a);
        }
        __syncthreads();
        if (tid < 128u) {
            smem[tid] = v;
        }
        __syncthreads();
    }
    // 1 / sqrt(128) = 0.08838834764831845
    if (tid < 128u) {
        base[tid] = smem[tid] * 0.08838834764831845f;
    }
}

// FlashAttention-2 Online-Softmax, GSQ-Q4 & TurboQuant Compressed GPU KV Kernels (Wave32 & Wave64)

__device__ __forceinline__ float selfware_dequant_q2_0_lloyd_elem(
    const u8* blk18,
    u32 in_blk64
) {
    float d = selfware_f16_to_f32(selfware_load_u16_le(blk18));
    u32 q = (u32)((blk18[2u + (in_blk64 >> 2)] >> ((in_blk64 & 3u) * 2u)) & 3u);
    float c = (q == 0u) ? -1.5104f : ((q == 1u) ? -0.4528f : ((q == 2u) ? 0.4528f : 1.5104f));
    return d * c;
}

__device__ __forceinline__ u64 selfware_compressed_kv_head_bytes(
    u32 padded_dim,
    u32 kv_mode,
    u32 is_key
) {
    if (kv_mode == 3u) {
        return (u64)(padded_dim >> 6) * 42u;
    }
    if (kv_mode == 2u || (kv_mode == 1u && is_key == 0u)) {
        return (u64)(padded_dim >> 6) * 18u;
    }
    return (u64)(padded_dim >> 5) * 18u;
}

__global__ void selfware_kv_write_compressed(
    const float* __restrict__ k_cur,
    const float* __restrict__ v_cur,
    u8* __restrict__ k_cache_q4,
    u8* __restrict__ v_cache_q4,
    u32 n_head_kv,
    u32 head_dim,
    u32 padded_head_dim,
    u32 rot_block_size,
    u32 pos,
    u32 kv_capacity,
    u32 kv_mode
) {
    __shared__ float smem[512];
    u32 blk = hipBlockIdx_x;
    u32 tid = hipThreadIdx_x;
    u32 bdim = hipBlockDim_x;
    if (blk >= 2u * n_head_kv || padded_head_dim > 512u || kv_capacity == 0u) return;

    u32 is_key = (blk < n_head_kv) ? 1u : 0u;
    u32 kh = is_key ? blk : (blk - n_head_kv);
    u32 slot = pos % kv_capacity;
    u64 head_bytes = selfware_compressed_kv_head_bytes(padded_head_dim, kv_mode, is_key);
    u64 dst_off = ((u64)slot * (u64)n_head_kv + (u64)kh) * head_bytes;

    const float* src = (is_key ? k_cur : v_cur) + (u64)kh * (u64)head_dim;
    u8* dst = (is_key ? k_cache_q4 : v_cache_q4) + dst_off;

    for (u32 d = tid; d < padded_head_dim; d += bdim) {
        smem[d] = (d < head_dim) ? src[d] : 0.0f;
    }
    __syncthreads();

    u32 n_q4_blocks = padded_head_dim >> 5;
    u32 n_groups = padded_head_dim >> 6;
    if (kv_mode == 3u) {
        u8* trailer_base = dst + (u64)n_q4_blocks * 18u;
        for (u32 g = tid; g < n_groups; g += bdim) {
            float* grp = smem + g * 64u;
            u32 idx0 = 0u, idx1 = 1u;
            float val0 = grp[0], val1 = grp[1];
            float abs0 = fabsf(val0), abs1 = fabsf(val1);
            if (abs1 > abs0) {
                idx0 = 1u; val0 = grp[1]; abs0 = abs1;
                idx1 = 0u; val1 = grp[0]; abs1 = fabsf(val1);
            }
            for (u32 i = 2u; i < 64u; ++i) {
                float v = grp[i];
                float a = fabsf(v);
                if (a > abs0) {
                    idx1 = idx0; val1 = val0; abs1 = abs0;
                    idx0 = i;    val0 = v;    abs0 = a;
                } else if (a > abs1) {
                    idx1 = i;    val1 = v;    abs1 = a;
                }
            }
            u16 h0 = selfware_f32_to_f16(val0);
            u16 h1 = selfware_f32_to_f16(val1);
            grp[idx0] -= selfware_f16_to_f32(h0);
            grp[idx1] -= selfware_f16_to_f32(h1);
            u8* tr = trailer_base + (u64)g * 6u;
            tr[0] = (u8)idx0;
            tr[1] = (u8)idx1;
            tr[2] = (u8)(h0 & 0xFFu);
            tr[3] = (u8)(h0 >> 8);
            tr[4] = (u8)(h1 & 0xFFu);
            tr[5] = (u8)(h1 >> 8);
        }
        __syncthreads();
    }

    selfware_smem_fwht_inplace(smem, padded_head_dim, rot_block_size, tid, bdim);

    u32 use_q2 = (kv_mode == 2u || (kv_mode == 1u && is_key == 0u)) ? 1u : 0u;
    if (use_q2 != 0u) {
        for (u32 g = tid; g < n_groups; g += bdim) {
            const float* sb = smem + g * 64u;
            float sum_sq = 0.0f;
            float amax = 0.0f;
            for (u32 k = 0u; k < 64u; ++k) {
                float v = sb[k];
                sum_sq = fmaf(v, v, sum_sq);
                amax = fmaxf(amax, fabsf(v));
            }
            float rms = sqrtf(sum_sq * 0.015625f);
            float d = fmaxf(rms, amax * 0.56f);
            u8* blk_out = dst + (u64)g * 18u;
            u16 d_bits = selfware_f32_to_f16(d);
            blk_out[0] = (u8)(d_bits & 0xFFu);
            blk_out[1] = (u8)(d_bits >> 8);
            float d_f32 = selfware_f16_to_f32(d_bits);
            float inv_d = (d_f32 > 1.0e-20f) ? (1.0f / d_f32) : 0.0f;
            for (u32 j = 0u; j < 16u; ++j) {
                u8 packed = 0u;
                if (inv_d > 0.0f) {
                    for (u32 s = 0u; s < 4u; ++s) {
                        float z = sb[j * 4u + s] * inv_d;
                        u8 q = (z < 0.0f) ? ((z < -0.9816f) ? 0u : 1u) : ((z < 0.9816f) ? 2u : 3u);
                        packed |= (u8)(q << (2u * s));
                    }
                } else {
                    packed = 0xAAu;
                }
                blk_out[2u + j] = packed;
            }
        }
    } else {
        for (u32 b = tid; b < n_q4_blocks; b += bdim) {
            const float* sb = smem + b * 32u;
            float amax = 0.0f;
            float max_signed = 0.0f;
            for (u32 k = 0u; k < 32u; ++k) {
                float v = sb[k];
                float av = fabsf(v);
                if (av > amax) {
                    amax = av;
                    max_signed = v;
                }
            }
            float d = (amax > 0.0f) ? (max_signed * -0.125f) : 0.0f;
            float inv_d = (d != 0.0f) ? (1.0f / d) : 0.0f;
            u8* blk_out = dst + (u64)b * 18u;
            u16 d_bits = selfware_f32_to_f16(d);
            blk_out[0] = (u8)(d_bits & 0xFFu);
            blk_out[1] = (u8)(d_bits >> 8);
            for (u32 j = 0u; j < 16u; ++j) {
                i32 q0 = (i32)floorf(sb[j] * inv_d + 8.5f);
                i32 q1 = (i32)floorf(sb[j + 16u] * inv_d + 8.5f);
                q0 = q0 < 0 ? 0 : (q0 > 15 ? 15 : q0);
                q1 = q1 < 0 ? 0 : (q1 > 15 ? 15 : q1);
                blk_out[2u + j] = (u8)(q0 | (q1 << 4));
            }
        }
    }
}

__global__ void selfware_flash_attn_decode_compressed(
    const float* __restrict__ q,
    const u8* __restrict__ k_cache_q4,
    const u8* __restrict__ v_cache_q4,
    float* __restrict__ attn_out,
    u32 n_head,
    u32 n_head_kv,
    u32 head_dim,
    u32 padded_head_dim,
    u32 rot_block_size,
    u32 start_pos,
    u32 end_pos,
    u32 kv_capacity,
    float scale,
    float logit_softcap,
    u32 has_gate,
    u32 kv_mode
) {
    __shared__ float smem_o[8 * 512];
    __shared__ float smem_m[8];
    __shared__ float smem_l[8];

    u32 h = hipBlockIdx_x;
    u32 tid = hipThreadIdx_x;
    u32 bdim = hipBlockDim_x;
    u32 wave_sz = (u32)warpSize;
    u32 n_waves = bdim / wave_sz;
    if (h >= n_head || padded_head_dim > 512u || kv_capacity == 0u || start_pos >= end_pos || n_waves == 0u || n_waves > 8u) {
        return;
    }

    u32 lane = tid & (wave_sz - 1u);
    u32 wave_id = tid / wave_sz;
    u32 gqa_group = n_head / n_head_kv;
    u32 kv_h = h / gqa_group;
    u64 q_stride = (has_gate != 0u) ? ((u64)head_dim * 2u) : (u64)head_dim;
    const float* q_h = q + (u64)h * q_stride;
    const float* gate_h = q_h + head_dim;

    u32 n_q4_blocks = padded_head_dim >> 5;
    u32 n_groups = padded_head_dim >> 6;
    u64 k_head_bytes = selfware_compressed_kv_head_bytes(padded_head_dim, kv_mode, 1u);
    u64 v_head_bytes = selfware_compressed_kv_head_bytes(padded_head_dim, kv_mode, 0u);
    u64 gsq_bulk_bytes = (u64)n_q4_blocks * 18u;
    u32 n_chunks = (padded_head_dim + wave_sz - 1u) / wave_sz;

    for (u32 d = tid; d < padded_head_dim; d += bdim) {
        smem_o[d] = (d < head_dim) ? q_h[d] : 0.0f;
    }
    __syncthreads();
    selfware_smem_fwht_inplace(smem_o, padded_head_dim, rot_block_size, tid, bdim);

    float q_reg[16];
    float o_reg[16];
    float o_sal_reg[16];
    for (u32 k = 0u; k < 16u; ++k) {
        u32 d = k * wave_sz + lane;
        q_reg[k] = (k < n_chunks && d < padded_head_dim) ? smem_o[d] : 0.0f;
        o_reg[k] = 0.0f;
        o_sal_reg[k] = 0.0f;
    }
    __syncthreads();

    float m_sg = -3.402823466e+38f;
    float l_sg = 0.0f;
    float inv_cap = (logit_softcap > 0.0f) ? (1.0f / logit_softcap) : 0.0f;

    for (u32 t = start_pos + wave_id; t < end_pos; t += n_waves) {
        u32 slot = t % kv_capacity;
        const u8* kt = k_cache_q4 + ((u64)slot * (u64)n_head_kv + (u64)kv_h) * k_head_bytes;
        float dot_p = 0.0f;
        if (kv_mode == 2u) {
            for (u32 k = 0u; k < n_chunks; ++k) {
                u32 d = k * wave_sz + lane;
                if (d < padded_head_dim) {
                    dot_p = fmaf(q_reg[k], selfware_dequant_q2_0_lloyd_elem(kt + (u64)(d >> 6) * 18u, d & 63u), dot_p);
                }
            }
        } else {
            for (u32 k = 0u; k < n_chunks; ++k) {
                u32 d = k * wave_sz + lane;
                if (d < padded_head_dim) {
                    dot_p = fmaf(q_reg[k], selfware_dequant_q4_0_elem(kt + (u64)(d >> 5) * 18u, d & 31u), dot_p);
                }
            }
            if (kv_mode == 3u && lane < n_groups) {
                const u8* tr = kt + gsq_bulk_bytes + (u64)lane * 6u;
                u32 idx0 = lane * 64u + ((u32)tr[0] & 63u);
                u32 idx1 = lane * 64u + ((u32)tr[1] & 63u);
                float q0_u = (idx0 < head_dim) ? q_h[idx0] : 0.0f;
                float q1_u = (idx1 < head_dim) ? q_h[idx1] : 0.0f;
                dot_p = fmaf(q0_u, selfware_f16_to_f32(selfware_load_u16_le(tr + 2u)),
                        fmaf(q1_u, selfware_f16_to_f32(selfware_load_u16_le(tr + 4u)), dot_p));
            }
        }
        float score = selfware_wave_sum(dot_p) * scale;
        score = __shfl(score, 0);
        if (logit_softcap > 0.0f) {
            float x = fminf(fmaxf(score * inv_cap, -15.0f), 15.0f);
            score = logit_softcap * tanhf(x);
        }
        float m_new = fmaxf(m_sg, score);
        float alpha = (l_sg > 0.0f) ? expf(m_sg - m_new) : 0.0f;
        float w = expf(score - m_new);
        l_sg = fmaf(l_sg, alpha, w);
        m_sg = m_new;

        const u8* vt = v_cache_q4 + ((u64)slot * (u64)n_head_kv + (u64)kv_h) * v_head_bytes;
        if (kv_mode == 1u || kv_mode == 2u) {
            for (u32 k = 0u; k < n_chunks; ++k) {
                u32 d = k * wave_sz + lane;
                if (d < padded_head_dim) {
                    o_reg[k] = fmaf(o_reg[k], alpha, w * selfware_dequant_q2_0_lloyd_elem(vt + (u64)(d >> 6) * 18u, d & 63u));
                }
            }
        } else {
            for (u32 k = 0u; k < n_chunks; ++k) {
                u32 d = k * wave_sz + lane;
                if (d < padded_head_dim) {
                    o_reg[k] = fmaf(o_reg[k], alpha, w * selfware_dequant_q4_0_elem(vt + (u64)(d >> 5) * 18u, d & 31u));
                }
            }
            if (kv_mode == 3u) {
                for (u32 k = 0u; k < n_chunks; ++k) {
                    u32 d = k * wave_sz + lane;
                    if (d < padded_head_dim) {
                        u32 g = d >> 6;
                        u32 in_g = d & 63u;
                        const u8* tr = vt + gsq_bulk_bytes + (u64)g * 6u;
                        u32 i0 = (u32)tr[0] & 63u;
                        u32 i1 = (u32)tr[1] & 63u;
                        float s0 = selfware_f16_to_f32(selfware_load_u16_le(tr + 2u));
                        float s1 = selfware_f16_to_f32(selfware_load_u16_le(tr + 4u));
                        float add = ((i0 == in_g) ? (w * s0) : 0.0f) + ((i1 == in_g) ? (w * s1) : 0.0f);
                        o_sal_reg[k] = fmaf(o_sal_reg[k], alpha, add);
                    }
                }
            }
        }
    }

    if (lane == 0u) {
        smem_m[wave_id] = m_sg;
        smem_l[wave_id] = l_sg;
    }
    __syncthreads();

    float m_global = smem_m[0];
    for (u32 s = 1u; s < n_waves; ++s) m_global = fmaxf(m_global, smem_m[s]);
    float w_sg = (l_sg > 0.0f) ? expf(m_sg - m_global) : 0.0f;
    if (lane == 0u) {
        smem_l[wave_id] = l_sg * w_sg;
    }
    float* dst_o = smem_o + wave_id * padded_head_dim;
    for (u32 k = 0u; k < n_chunks; ++k) {
        u32 d = k * wave_sz + lane;
        if (d < padded_head_dim) {
            dst_o[d] = o_reg[k] * w_sg;
        }
    }
    __syncthreads();

    float l_global = 0.0f;
    for (u32 s = 0u; s < n_waves; ++s) l_global += smem_l[s];
    float inv_l = (l_global > 0.0f) ? (1.0f / l_global) : 0.0f;

    for (u32 d = tid; d < padded_head_dim; d += bdim) {
        float acc = 0.0f;
        for (u32 s = 0u; s < n_waves; ++s) {
            acc += smem_o[s * padded_head_dim + d];
        }
        smem_o[d] = acc * inv_l;
    }
    __syncthreads();

    selfware_smem_fwht_inplace(smem_o, padded_head_dim, rot_block_size, tid, bdim);

    float* out_h = attn_out + (u64)h * (u64)head_dim;
    if (kv_mode == 3u) {
        for (u32 d = tid; d < head_dim; d += bdim) {
            out_h[d] = smem_o[d];
        }
        __syncthreads();
        for (u32 k = 0u; k < n_chunks; ++k) {
            u32 d = k * wave_sz + lane;
            if (d < padded_head_dim) {
                dst_o[d] = o_sal_reg[k] * w_sg;
            }
        }
        __syncthreads();
        for (u32 d = tid; d < head_dim; d += bdim) {
            float sal_acc = 0.0f;
            for (u32 s = 0u; s < n_waves; ++s) {
                sal_acc += smem_o[s * padded_head_dim + d];
            }
            float val = out_h[d] + sal_acc * inv_l;
            if (has_gate != 0u) {
                float g = gate_h[d];
                float sig = (g >= -80.0f) ? (1.0f / (1.0f + expf(-g))) : 0.0f;
                val *= sig;
            }
            out_h[d] = val;
        }
    } else {
        for (u32 d = tid; d < head_dim; d += bdim) {
            float val = smem_o[d];
            if (has_gate != 0u) {
                float g = gate_h[d];
                float sig = (g >= -80.0f) ? (1.0f / (1.0f + expf(-g))) : 0.0f;
                val *= sig;
            }
            out_h[d] = val;
        }
    }
}

__global__ void selfware_kv_write_q4_rot(
    const float* __restrict__ k_cur,
    const float* __restrict__ v_cur,
    u8* __restrict__ k_cache_q4,
    u8* __restrict__ v_cache_q4,
    u32 n_head_kv,
    u32 head_dim,
    u32 padded_head_dim,
    u32 rot_block_size,
    u32 pos,
    u32 kv_capacity
) {
    __shared__ float smem[512];
    u32 blk = hipBlockIdx_x;
    u32 tid = hipThreadIdx_x;
    u32 bdim = hipBlockDim_x;
    if (blk >= 2u * n_head_kv || padded_head_dim > 512u || kv_capacity == 0u) return;

    u32 is_key = (blk < n_head_kv) ? 1u : 0u;
    u32 kh = is_key ? blk : (blk - n_head_kv);
    u32 slot = pos % kv_capacity;
    u32 n_q4_blocks = padded_head_dim >> 5;
    u64 head_bytes = (u64)n_q4_blocks * 18u;
    u64 dst_off = ((u64)slot * (u64)n_head_kv + (u64)kh) * head_bytes;

    const float* src = (is_key ? k_cur : v_cur) + (u64)kh * (u64)head_dim;
    u8* dst = (is_key ? k_cache_q4 : v_cache_q4) + dst_off;

    for (u32 d = tid; d < padded_head_dim; d += bdim) {
        smem[d] = (d < head_dim) ? src[d] : 0.0f;
    }
    __syncthreads();

    selfware_smem_fwht_inplace(smem, padded_head_dim, rot_block_size, tid, bdim);

    for (u32 b = tid; b < n_q4_blocks; b += bdim) {
        const float* sb = smem + b * 32u;
        float amax = 0.0f;
        float max_signed = 0.0f;
        for (u32 k = 0u; k < 32u; ++k) {
            float v = sb[k];
            float av = fabsf(v);
            if (av > amax) {
                amax = av;
                max_signed = v;
            }
        }
        float d = (amax > 0.0f) ? (max_signed * -0.125f) : 0.0f;
        float inv_d = (d != 0.0f) ? (1.0f / d) : 0.0f;
        u8* blk_out = dst + (u64)b * 18u;
        u16 d_bits = selfware_f32_to_f16(d);
        blk_out[0] = (u8)(d_bits & 0xFFu);
        blk_out[1] = (u8)(d_bits >> 8);
        for (u32 j = 0u; j < 16u; ++j) {
            i32 q0 = (i32)floorf(sb[j] * inv_d + 8.5f);
            i32 q1 = (i32)floorf(sb[j + 16u] * inv_d + 8.5f);
            q0 = q0 < 0 ? 0 : (q0 > 15 ? 15 : q0);
            q1 = q1 < 0 ? 0 : (q1 > 15 ? 15 : q1);
            blk_out[2u + j] = (u8)(q0 | (q1 << 4));
        }
    }
}

__global__ void selfware_flash_attn_decode_f16(
    const float* __restrict__ q,
    const u16* __restrict__ k_cache,
    const u16* __restrict__ v_cache,
    float* __restrict__ attn_out,
    u32 n_head,
    u32 n_head_kv,
    u32 head_dim,
    u32 start_pos,
    u32 end_pos,
    u32 kv_capacity,
    float scale,
    float logit_softcap,
    u32 has_gate
) {
    __shared__ float smem_o[8 * 512];
    __shared__ float smem_m[8];
    __shared__ float smem_l[8];

    u32 h = hipBlockIdx_x;
    u32 tid = hipThreadIdx_x;
    u32 bdim = hipBlockDim_x;
    u32 wave_sz = (u32)warpSize;
    u32 n_waves = bdim / wave_sz;
    if (h >= n_head || head_dim > 512u || kv_capacity == 0u || start_pos >= end_pos || n_waves == 0u || n_waves > 8u) {
        return;
    }

    u32 lane = tid & (wave_sz - 1u);
    u32 wave_id = tid / wave_sz;
    u32 gqa_group = n_head / n_head_kv;
    u32 kv_h = h / gqa_group;
    u64 q_stride = (has_gate != 0u) ? ((u64)head_dim * 2u) : (u64)head_dim;
    const float* q_h = q + (u64)h * q_stride;
    const float* gate_h = q_h + head_dim;

    u32 n_chunks = (head_dim + wave_sz - 1u) / wave_sz;
    float q_reg[16];
    float o_reg[16];
    for (u32 k = 0u; k < n_chunks; ++k) {
        u32 d = k * wave_sz + lane;
        q_reg[k] = (d < head_dim) ? q_h[d] : 0.0f;
        o_reg[k] = 0.0f;
    }

    float m_sg = -3.402823466e+38f;
    float l_sg = 0.0f;
    float inv_cap = (logit_softcap > 0.0f) ? (1.0f / logit_softcap) : 0.0f;

    for (u32 t = start_pos + wave_id; t < end_pos; t += n_waves) {
        u32 slot = t % kv_capacity;
        u64 kv_off = ((u64)slot * (u64)n_head_kv + (u64)kv_h) * (u64)head_dim;
        const u16* kt = k_cache + kv_off;
        float dot_p = 0.0f;
        for (u32 k = 0u; k < n_chunks; ++k) {
            u32 d = k * wave_sz + lane;
            if (d < head_dim) {
                dot_p = fmaf(q_reg[k], selfware_f16_to_f32(kt[d]), dot_p);
            }
        }
        float score = selfware_wave_sum(dot_p) * scale;
        score = __shfl(score, 0);
        if (logit_softcap > 0.0f) {
            float x = fminf(fmaxf(score * inv_cap, -15.0f), 15.0f);
            score = logit_softcap * tanhf(x);
        }
        float m_new = fmaxf(m_sg, score);
        float alpha = (l_sg > 0.0f) ? expf(m_sg - m_new) : 0.0f;
        float w = expf(score - m_new);
        l_sg = fmaf(l_sg, alpha, w);
        m_sg = m_new;

        const u16* vt = v_cache + kv_off;
        for (u32 k = 0u; k < n_chunks; ++k) {
            u32 d = k * wave_sz + lane;
            float vv = (d < head_dim) ? selfware_f16_to_f32(vt[d]) : 0.0f;
            o_reg[k] = fmaf(o_reg[k], alpha, w * vv);
        }
    }

    if (lane == 0u) {
        smem_m[wave_id] = m_sg;
        smem_l[wave_id] = l_sg;
    }
    __syncthreads();

    float m_global = smem_m[0];
    for (u32 s = 1u; s < n_waves; ++s) m_global = fmaxf(m_global, smem_m[s]);
    float w_sg = (l_sg > 0.0f) ? expf(m_sg - m_global) : 0.0f;
    if (lane == 0u) {
        smem_l[wave_id] = l_sg * w_sg;
    }
    float* dst_o = smem_o + wave_id * head_dim;
    for (u32 k = 0u; k < n_chunks; ++k) {
        u32 d = k * wave_sz + lane;
        if (d < head_dim) {
            dst_o[d] = o_reg[k] * w_sg;
        }
    }
    __syncthreads();

    float l_global = 0.0f;
    for (u32 s = 0u; s < n_waves; ++s) l_global += smem_l[s];
    float inv_l = (l_global > 0.0f) ? (1.0f / l_global) : 0.0f;

    float* out_h = attn_out + (u64)h * (u64)head_dim;
    for (u32 d = tid; d < head_dim; d += bdim) {
        float acc = 0.0f;
        for (u32 s = 0u; s < n_waves; ++s) {
            acc += smem_o[s * head_dim + d];
        }
        float val = acc * inv_l;
        if (has_gate != 0u) {
            float g = gate_h[d];
            float sig = (g >= -80.0f) ? (1.0f / (1.0f + expf(-g))) : 0.0f;
            val *= sig;
        }
        out_h[d] = val;
    }
}

__global__ void selfware_flash_attn_decode_q4_rot(
    const float* __restrict__ q,
    const u8* __restrict__ k_cache_q4,
    const u8* __restrict__ v_cache_q4,
    float* __restrict__ attn_out,
    u32 n_head,
    u32 n_head_kv,
    u32 head_dim,
    u32 padded_head_dim,
    u32 rot_block_size,
    u32 start_pos,
    u32 end_pos,
    u32 kv_capacity,
    float scale,
    float logit_softcap,
    u32 has_gate
) {
    __shared__ float smem_o[8 * 512];
    __shared__ float smem_m[8];
    __shared__ float smem_l[8];

    u32 h = hipBlockIdx_x;
    u32 tid = hipThreadIdx_x;
    u32 bdim = hipBlockDim_x;
    u32 wave_sz = (u32)warpSize;
    u32 n_waves = bdim / wave_sz;
    if (h >= n_head || padded_head_dim > 512u || kv_capacity == 0u || start_pos >= end_pos || n_waves == 0u || n_waves > 8u) {
        return;
    }

    u32 lane = tid & (wave_sz - 1u);
    u32 wave_id = tid / wave_sz;
    u32 gqa_group = n_head / n_head_kv;
    u32 kv_h = h / gqa_group;
    u64 q_stride = (has_gate != 0u) ? ((u64)head_dim * 2u) : (u64)head_dim;
    const float* q_h = q + (u64)h * q_stride;
    const float* gate_h = q_h + head_dim;

    u32 n_q4_blocks = padded_head_dim >> 5;
    u64 head_bytes = (u64)n_q4_blocks * 18u;
    u32 n_chunks = (padded_head_dim + wave_sz - 1u) / wave_sz;

    // 1. Load Q + zero-pad and apply ONE forward normalized Sylvester FWHT.
    for (u32 d = tid; d < padded_head_dim; d += bdim) {
        smem_o[d] = (d < head_dim) ? q_h[d] : 0.0f;
    }
    __syncthreads();
    selfware_smem_fwht_inplace(smem_o, padded_head_dim, rot_block_size, tid, bdim);

    float q_reg[16];
    float o_reg[16];
    for (u32 k = 0u; k < n_chunks; ++k) {
        u32 d = k * wave_sz + lane;
        q_reg[k] = (d < padded_head_dim) ? smem_o[d] : 0.0f;
        o_reg[k] = 0.0f;
    }
    __syncthreads();

    float m_sg = -3.402823466e+38f;
    float l_sg = 0.0f;
    float inv_cap = (logit_softcap > 0.0f) ? (1.0f / logit_softcap) : 0.0f;

    for (u32 t = start_pos + wave_id; t < end_pos; t += n_waves) {
        u32 slot = t % kv_capacity;
        u64 kv_off = ((u64)slot * (u64)n_head_kv + (u64)kv_h) * head_bytes;
        const u8* kt = k_cache_q4 + kv_off;
        float dot_p = 0.0f;
        for (u32 k = 0u; k < n_chunks; ++k) {
            u32 d = k * wave_sz + lane;
            if (d < padded_head_dim) {
                float kv = selfware_dequant_q4_0_elem(kt + (u64)(d >> 5) * 18u, d & 31u);
                dot_p = fmaf(q_reg[k], kv, dot_p);
            }
        }
        float score = selfware_wave_sum(dot_p) * scale;
        score = __shfl(score, 0);
        if (logit_softcap > 0.0f) {
            float x = fminf(fmaxf(score * inv_cap, -15.0f), 15.0f);
            score = logit_softcap * tanhf(x);
        }
        float m_new = fmaxf(m_sg, score);
        float alpha = (l_sg > 0.0f) ? expf(m_sg - m_new) : 0.0f;
        float w = expf(score - m_new);
        l_sg = fmaf(l_sg, alpha, w);
        m_sg = m_new;

        const u8* vt = v_cache_q4 + kv_off;
        for (u32 k = 0u; k < n_chunks; ++k) {
            u32 d = k * wave_sz + lane;
            if (d < padded_head_dim) {
                float vv = selfware_dequant_q4_0_elem(vt + (u64)(d >> 5) * 18u, d & 31u);
                o_reg[k] = fmaf(o_reg[k], alpha, w * vv);
            }
        }
    }

    if (lane == 0u) {
        smem_m[wave_id] = m_sg;
        smem_l[wave_id] = l_sg;
    }
    __syncthreads();

    float m_global = smem_m[0];
    for (u32 s = 1u; s < n_waves; ++s) m_global = fmaxf(m_global, smem_m[s]);
    float w_sg = (l_sg > 0.0f) ? expf(m_sg - m_global) : 0.0f;
    if (lane == 0u) {
        smem_l[wave_id] = l_sg * w_sg;
    }
    float* dst_o = smem_o + wave_id * padded_head_dim;
    for (u32 k = 0u; k < n_chunks; ++k) {
        u32 d = k * wave_sz + lane;
        if (d < padded_head_dim) {
            dst_o[d] = o_reg[k] * w_sg;
        }
    }
    __syncthreads();

    float l_global = 0.0f;
    for (u32 s = 0u; s < n_waves; ++s) l_global += smem_l[s];
    float inv_l = (l_global > 0.0f) ? (1.0f / l_global) : 0.0f;

    for (u32 d = tid; d < padded_head_dim; d += bdim) {
        float acc = 0.0f;
        for (u32 s = 0u; s < n_waves; ++s) {
            acc += smem_o[s * padded_head_dim + d];
        }
        smem_o[d] = acc * inv_l;
    }
    __syncthreads();

    // 2. ONE inverse normalized Sylvester FWHT on the merged rotated output.
    selfware_smem_fwht_inplace(smem_o, padded_head_dim, rot_block_size, tid, bdim);

    float* out_h = attn_out + (u64)h * (u64)head_dim;
    for (u32 d = tid; d < head_dim; d += bdim) {
        float val = smem_o[d];
        if (has_gate != 0u) {
            float g = gate_h[d];
            float sig = (g >= -80.0f) ? (1.0f / (1.0f + expf(-g))) : 0.0f;
            val *= sig;
        }
        out_h[d] = val;
    }
}

} // extern "C"
"#;

// ============================================================================
// Dynamic ROCm HIP Driver & HIPRTC Loaders (`libloading`, zero ROCm SDK!)
// ============================================================================

/// ROCm HIP API error code (`hipError_t`).
pub type HipError = c_int;
/// Opaque HIP module handle (`hipModule_t`).
pub type HipModule = *mut c_void;
/// Opaque HIP function handle (`hipFunction_t`).
pub type HipFunction = *mut c_void;
/// Opaque HIP stream handle (`hipStream_t`).
pub type HipStream = *mut c_void;
/// HIP device pointer (`void*`).
pub type HipDevicePtr = *mut c_void;
/// HIPRTC status code (`hiprtcResult`).
pub type HiprtcResult = c_int;
/// Opaque HIPRTC program handle (`hiprtcProgram`).
pub type HiprtcProgram = *mut c_void;

/// HIP success status (`hipSuccess`).
pub const HIP_SUCCESS: HipError = 0;
/// HIPRTC success status (`HIPRTC_SUCCESS`).
pub const HIPRTC_SUCCESS: HiprtcResult = 0;

/// `hipMemcpyKind` enum values.
const HIP_MEMCPY_HOST_TO_DEVICE: c_int = 1;
const HIP_MEMCPY_DEVICE_TO_HOST: c_int = 2;
/// `hipHostRegisterMapped` flag for Strix Halo UMA zero-copy mapping.
const HIP_HOST_REGISTER_MAPPED: c_uint = 0x02;

fn check_hip(code: HipError, op: &str) -> Result<()> {
    if code == HIP_SUCCESS {
        Ok(())
    } else {
        bail!("{op} failed with hipError_t={code}");
    }
}

fn check_hiprtc(code: HiprtcResult, op: &str) -> Result<()> {
    if code == HIPRTC_SUCCESS {
        Ok(())
    } else {
        bail!("{op} failed with hiprtcResult={code}");
    }
}

/// Platform-ordered shared library candidates for the ROCm HIP runtime (ROCm 6.x–7.x+).
pub fn hip_library_candidates() -> &'static [&'static str] {
    #[cfg(target_os = "windows")]
    {
        &["amdhip64_7.dll", "amdhip64_6.dll", "amdhip64.dll"]
    }
    #[cfg(target_os = "linux")]
    {
        &[
            "libamdhip64.so.7",
            "libamdhip64.so.6",
            "libamdhip64.so",
            "/opt/rocm/lib/libamdhip64.so.7",
            "/opt/rocm/lib/libamdhip64.so.6",
            "/opt/rocm/lib/libamdhip64.so",
        ]
    }
    #[cfg(not(any(target_os = "linux", target_os = "windows")))]
    {
        &["libamdhip64.dylib", "libamdhip64.so.7", "libamdhip64.so.6"]
    }
}

/// Platform-ordered shared library candidates for ROCm HIPRTC runtime JIT (ROCm 6.x–7.x+).
pub fn hiprtc_library_candidates() -> &'static [&'static str] {
    #[cfg(target_os = "windows")]
    {
        &[
            "hiprtc0702.dll",
            "hiprtc0701.dll",
            "hiprtc0700.dll",
            "hiprtc0604.dll",
            "hiprtc0603.dll",
            "hiprtc0602.dll",
            "hiprtc0601.dll",
            "hiprtc0600.dll",
            "hiprtc.dll",
        ]
    }
    #[cfg(target_os = "linux")]
    {
        &[
            "libhiprtc.so.7",
            "libhiprtc.so.6",
            "libhiprtc.so",
            "/opt/rocm/lib/libhiprtc.so.7",
            "/opt/rocm/lib/libhiprtc.so.6",
            "/opt/rocm/lib/libhiprtc.so",
        ]
    }
    #[cfg(not(any(target_os = "linux", target_os = "windows")))]
    {
        &["libhiprtc.dylib", "libhiprtc.so.7", "libhiprtc.so.6"]
    }
}

/// Expand ROCm library search candidates across `ROCM_PATH`, `HIP_PATH`, and `/opt/rocm-*`.
fn expand_rocm_library_candidates(base_candidates: &[&str], lib_basenames: &[&str]) -> Vec<String> {
    let mut out = Vec::new();
    let mut push_unique = |s: String| {
        if !out.contains(&s) {
            out.push(s);
        }
    };
    for env_key in ["ROCM_PATH", "HIP_PATH"] {
        if let Ok(root) = std::env::var(env_key) {
            let trimmed = root.trim();
            if !trimmed.is_empty() {
                for subdir in ["lib", "lib64", "bin"] {
                    let dir = std::path::Path::new(trimmed).join(subdir);
                    for base in lib_basenames {
                        let p = dir.join(base);
                        if p.is_file() {
                            push_unique(p.to_string_lossy().into_owned());
                        }
                    }
                }
            }
        }
    }
    for &c in base_candidates {
        push_unique(c.to_string());
    }
    if let Ok(entries) = std::fs::read_dir("/opt") {
        let mut rocm_dirs: Vec<std::path::PathBuf> = entries
            .flatten()
            .map(|e| e.path())
            .filter(|p| {
                p.file_name()
                    .and_then(|n| n.to_str())
                    .is_some_and(|n| n.starts_with("rocm-"))
            })
            .collect();
        rocm_dirs.sort_by(|a, b| b.cmp(a));
        for dir in rocm_dirs {
            for base in lib_basenames {
                let p = dir.join("lib").join(base);
                if p.is_file() {
                    push_unique(p.to_string_lossy().into_owned());
                }
            }
        }
    }
    out
}

/// Official ROCm `hipDeviceAttribute_t` enum discriminants (`hip/hip_runtime_api.h`).
///
/// Verified against `ROCm/HIP` `include/hip/hip_runtime_api.h` (`hipDeviceAttributeCudaCompatibleBegin = 0`).
pub const HIP_DEVICE_ATTRIBUTE_CAN_MAP_HOST_MEMORY: c_int = 3;
/// Whether the device is an integrated GPU / APU sharing host memory (`hipDeviceAttributeIntegrated`).
pub const HIP_DEVICE_ATTRIBUTE_INTEGRATED: c_int = 16;
/// Maximum X-dimension of a grid of workgroups (`hipDeviceAttributeMaxGridDimX`).
pub const HIP_DEVICE_ATTRIBUTE_MAX_GRID_DIM_X: c_int = 29;
/// Maximum number of work-items per workgroup (`hipDeviceAttributeMaxThreadsPerBlock`).
pub const HIP_DEVICE_ATTRIBUTE_MAX_THREADS_PER_BLOCK: c_int = 56;
/// Number of Compute Units / Multiprocessors (`hipDeviceAttributeMultiprocessorCount`).
pub const HIP_DEVICE_ATTRIBUTE_MULTIPROCESSOR_COUNT: c_int = 63;
/// Hardware wavefront/warp width in threads (`hipDeviceAttributeWarpSize`).
pub const HIP_DEVICE_ATTRIBUTE_WARP_SIZE: c_int = 87;

/// Heap buffer size in `u64` words (16,384 bytes, 8-byte aligned) allocated for
/// `hipGetDevicePropertiesR0600` / `hipGetDeviceProperties` calls. Generously
/// exceeds both `sizeof(hipDeviceProp_tR0600) == 1472` and
/// `sizeof(hipDeviceProp_tR0000) == 792` so ROCm 6/7+ struct growth cannot
/// overflow the caller's memory.
const HIP_DEVICE_PROP_BUF_U64_WORDS: usize = 2048;
/// Documented byte offset of `char gcnArchName[256]` in 64-bit `hipDeviceProp_tR0600` (ROCm 6+).
const HIP_PROP_R0600_GCN_ARCH_NAME_OFFSET: usize = 1160;
/// Documented byte offset of `char gcnArchName[256]` in 64-bit `hipDeviceProp_tR0000` (ROCm 5.x).
const HIP_PROP_R0000_GCN_ARCH_NAME_OFFSET: usize = 396;
/// Size in bytes of the fixed `char gcnArchName[256]` field in `hipDeviceProp_t`.
const HIP_PROP_GCN_ARCH_NAME_LEN: usize = 256;

/// Which versioned `hipGetDeviceProperties*` ABI symbol was resolved at runtime.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
enum HipDevicePropAbi {
    /// ROCm 6.0+ `hipGetDevicePropertiesR0600` (`sizeof = 1472`, `gcnArchName` at byte offset 1160).
    R0600,
    /// Legacy ROCm 5.x `hipGetDeviceProperties` (`sizeof = 792`, `gcnArchName` at byte offset 396).
    R0000,
}

type HipDevice = c_int;
type HipGetDeviceCountFn = unsafe extern "C" fn(*mut c_int) -> HipError;
type HipDeviceGetFn = unsafe extern "C" fn(*mut HipDevice, c_int) -> HipError;
type HipDeviceGetNameFn = unsafe extern "C" fn(*mut c_char, c_int, HipDevice) -> HipError;
type HipDeviceTotalMemFn = unsafe extern "C" fn(*mut usize, HipDevice) -> HipError;
type HipMemGetInfoFn = unsafe extern "C" fn(*mut usize, *mut usize) -> HipError;
type HipDeviceGetAttributeFn = unsafe extern "C" fn(*mut c_int, c_int, c_int) -> HipError;
type HipSetDeviceFn = unsafe extern "C" fn(c_int) -> HipError;
type HipGetDevicePropertiesFn = unsafe extern "C" fn(*mut c_void, c_int) -> HipError;
type HipMallocFn = unsafe extern "C" fn(*mut HipDevicePtr, usize) -> HipError;
type HipFreeFn = unsafe extern "C" fn(HipDevicePtr) -> HipError;
type HipMemsetFn = unsafe extern "C" fn(*mut c_void, c_int, usize) -> HipError;
type HipMemcpyFn = unsafe extern "C" fn(*mut c_void, *const c_void, usize, c_int) -> HipError;
type HipHostRegisterFn = unsafe extern "C" fn(*mut c_void, usize, c_uint) -> HipError;
type HipHostUnregisterFn = unsafe extern "C" fn(*mut c_void) -> HipError;
type HipHostGetDevicePointerFn =
    unsafe extern "C" fn(*mut HipDevicePtr, *mut c_void, c_uint) -> HipError;
type HipModuleLoadDataFn = unsafe extern "C" fn(*mut HipModule, *const c_void) -> HipError;
type HipModuleUnloadFn = unsafe extern "C" fn(HipModule) -> HipError;
type HipModuleGetFunctionFn =
    unsafe extern "C" fn(*mut HipFunction, HipModule, *const c_char) -> HipError;
type HipModuleLaunchKernelFn = unsafe extern "C" fn(
    HipFunction,
    c_uint,
    c_uint,
    c_uint,
    c_uint,
    c_uint,
    c_uint,
    c_uint,
    HipStream,
    *mut *mut c_void,
    *mut *mut c_void,
) -> HipError;
type HipStreamCreateFn = unsafe extern "C" fn(*mut HipStream) -> HipError;
type HipStreamDestroyFn = unsafe extern "C" fn(HipStream) -> HipError;
type HipStreamSynchronizeFn = unsafe extern "C" fn(HipStream) -> HipError;

/// Dynamically loaded ROCm HIP driver C ABI symbol table.
pub struct HipDriverApi {
    /// Loaded library name or path.
    pub library_name: String,
    hip_get_device_count: HipGetDeviceCountFn,
    hip_device_get: HipDeviceGetFn,
    hip_device_get_name: HipDeviceGetNameFn,
    hip_device_total_mem: HipDeviceTotalMemFn,
    hip_mem_get_info: Option<HipMemGetInfoFn>,
    hip_device_get_attribute: HipDeviceGetAttributeFn,
    hip_set_device: HipSetDeviceFn,
    hip_get_device_properties: HipGetDevicePropertiesFn,
    prop_abi: HipDevicePropAbi,
    hip_malloc: HipMallocFn,
    hip_free: HipFreeFn,
    hip_memset: HipMemsetFn,
    hip_memcpy: HipMemcpyFn,
    hip_host_register: HipHostRegisterFn,
    hip_host_unregister: HipHostUnregisterFn,
    hip_host_get_device_pointer: HipHostGetDevicePointerFn,
    hip_module_load_data: HipModuleLoadDataFn,
    hip_module_unload: HipModuleUnloadFn,
    hip_module_get_function: HipModuleGetFunctionFn,
    hip_module_launch_kernel: HipModuleLaunchKernelFn,
    hip_stream_create: HipStreamCreateFn,
    hip_stream_destroy: HipStreamDestroyFn,
    hip_stream_synchronize: HipStreamSynchronizeFn,
    _lib: libloading::Library,
}

// SAFETY: HIP C ABI function pointers are immutable process-global symbols pinned by `_lib`.
unsafe impl Send for HipDriverApi {}
unsafe impl Sync for HipDriverApi {}

impl std::fmt::Debug for HipDriverApi {
    fn fmt(&self, f: &mut std::fmt::Formatter<'_>) -> std::fmt::Result {
        f.debug_struct("HipDriverApi")
            .field("library_name", &self.library_name)
            .field("prop_abi", &self.prop_abi)
            .finish_non_exhaustive()
    }
}

impl HipDriverApi {
    /// Attempt to dynamically load `libamdhip64` / `amdhip64.dll` and bind all
    /// required HIP Driver API symbols.
    pub fn load() -> Result<Self> {
        let mut errors = Vec::new();
        let candidates = expand_rocm_library_candidates(
            hip_library_candidates(),
            &[
                "libamdhip64.so.7",
                "libamdhip64.so.6",
                "libamdhip64.so",
                "amdhip64_7.dll",
                "amdhip64_6.dll",
                "amdhip64.dll",
            ],
        );
        for candidate in &candidates {
            // SAFETY: Probing standard platform ROCm HIP runtime library names.
            match unsafe { libloading::Library::new(candidate.as_str()) } {
                Ok(lib) => match Self::from_library(candidate.clone(), lib) {
                    Ok(api) => return Ok(api),
                    Err(err) => errors.push(format!("{candidate}: {err}")),
                },
                Err(err) => errors.push(format!("{candidate}: {err}")),
            }
        }
        bail!(
            "ROCm HIP runtime library unavailable (probed: {})",
            errors.join("; ")
        )
    }

    fn from_library(library_name: String, lib: libloading::Library) -> Result<Self> {
        macro_rules! load_sym {
            ($name:literal, $ty:ty) => {{
                // SAFETY: Exact C ABI signature from `hip/hip_runtime_api.h`.
                let sym: libloading::Symbol<'_, $ty> = unsafe {
                    lib.get($name)
                        .with_context(|| format!("missing HIP symbol {:?}", $name))?
                };
                *sym
            }};
        }

        // ROCm 6+ exports `hipGetDevicePropertiesR0600` (1472B, `gcnArchName` at offset 1160);
        // older ROCm 5.x exports `hipGetDeviceProperties` (792B, `gcnArchName` at offset 396).
        let (hip_get_device_properties, prop_abi) = unsafe {
            if let Ok(sym) = lib.get::<HipGetDevicePropertiesFn>(b"hipGetDevicePropertiesR0600\0") {
                (*sym, HipDevicePropAbi::R0600)
            } else if let Ok(sym) = lib.get::<HipGetDevicePropertiesFn>(b"hipGetDeviceProperties\0")
            {
                (*sym, HipDevicePropAbi::R0000)
            } else {
                bail!("missing HIP symbol hipGetDevicePropertiesR0600 / hipGetDeviceProperties");
            }
        };

        Ok(Self {
            library_name,
            hip_get_device_count: load_sym!(b"hipGetDeviceCount\0", HipGetDeviceCountFn),
            hip_device_get: load_sym!(b"hipDeviceGet\0", HipDeviceGetFn),
            hip_device_get_name: load_sym!(b"hipDeviceGetName\0", HipDeviceGetNameFn),
            hip_device_total_mem: load_sym!(b"hipDeviceTotalMem\0", HipDeviceTotalMemFn),
            hip_mem_get_info: unsafe {
                lib.get::<HipMemGetInfoFn>(b"hipMemGetInfo\0")
                    .ok()
                    .map(|s| *s)
            },
            hip_device_get_attribute: load_sym!(
                b"hipDeviceGetAttribute\0",
                HipDeviceGetAttributeFn
            ),
            hip_set_device: load_sym!(b"hipSetDevice\0", HipSetDeviceFn),
            hip_get_device_properties,
            prop_abi,
            hip_malloc: load_sym!(b"hipMalloc\0", HipMallocFn),
            hip_free: load_sym!(b"hipFree\0", HipFreeFn),
            hip_memset: load_sym!(b"hipMemset\0", HipMemsetFn),
            hip_memcpy: load_sym!(b"hipMemcpy\0", HipMemcpyFn),
            hip_host_register: load_sym!(b"hipHostRegister\0", HipHostRegisterFn),
            hip_host_unregister: load_sym!(b"hipHostUnregister\0", HipHostUnregisterFn),
            hip_host_get_device_pointer: load_sym!(
                b"hipHostGetDevicePointer\0",
                HipHostGetDevicePointerFn
            ),
            hip_module_load_data: load_sym!(b"hipModuleLoadData\0", HipModuleLoadDataFn),
            hip_module_unload: load_sym!(b"hipModuleUnload\0", HipModuleUnloadFn),
            hip_module_get_function: load_sym!(b"hipModuleGetFunction\0", HipModuleGetFunctionFn),
            hip_module_launch_kernel: load_sym!(
                b"hipModuleLaunchKernel\0",
                HipModuleLaunchKernelFn
            ),
            hip_stream_create: load_sym!(b"hipStreamCreate\0", HipStreamCreateFn),
            hip_stream_destroy: load_sym!(b"hipStreamDestroy\0", HipStreamDestroyFn),
            hip_stream_synchronize: load_sym!(b"hipStreamSynchronize\0", HipStreamSynchronizeFn),
            _lib: lib,
        })
    }

    fn set_device(&self, ordinal: c_int) -> Result<()> {
        // SAFETY: `ordinal` is a validated HIP device ordinal for this process.
        check_hip(unsafe { (self.hip_set_device)(ordinal) }, "hipSetDevice")
    }

    fn device_count(&self) -> Result<usize> {
        let mut count: c_int = 0;
        // SAFETY: Valid mutable `c_int` pointer.
        check_hip(
            unsafe { (self.hip_get_device_count)(&mut count) },
            "hipGetDeviceCount",
        )?;
        Ok(count.max(0) as usize)
    }

    fn query_device(&self, ordinal: usize) -> Result<AmdDeviceInfo> {
        let ordinal_i32 =
            c_int::try_from(ordinal).map_err(|_| anyhow!("AMD HIP ordinal overflow: {ordinal}"))?;
        let mut dev: HipDevice = 0;
        // SAFETY: `hipDeviceGet` writes the device handle for `ordinal_i32` into `dev`.
        check_hip(
            unsafe { (self.hip_device_get)(&mut dev, ordinal_i32) },
            "hipDeviceGet",
        )?;

        // Query stable, ABI-independent device metadata first.
        let mut name_buf = [0 as c_char; 256];
        // SAFETY: `name_buf` is 256 bytes and NUL-terminated at index 255 below.
        check_hip(
            unsafe { (self.hip_device_get_name)(name_buf.as_mut_ptr(), 255, dev) },
            "hipDeviceGetName",
        )?;
        name_buf[255] = 0;
        // SAFETY: `name_buf` is guaranteed NUL-terminated.
        let name = unsafe { CStr::from_ptr(name_buf.as_ptr()) }
            .to_string_lossy()
            .trim()
            .to_string();

        let _ = self.set_device(ordinal_i32);
        let mut free_mem: usize = 0;
        let mut total_mem: usize = 0;
        let mem_info_ok = if let Some(mem_get_info) = self.hip_mem_get_info {
            // SAFETY: Valid mutable `usize` (`size_t`) pointers on bound device.
            unsafe { mem_get_info(&mut free_mem, &mut total_mem) == HIP_SUCCESS && total_mem > 0 }
        } else {
            false
        };
        if !mem_info_ok {
            // SAFETY: Valid mutable `usize` (`size_t`) pointer fallback.
            check_hip(
                unsafe { (self.hip_device_total_mem)(&mut total_mem, dev) },
                "hipDeviceTotalMem",
            )?;
            free_mem = 0;
        }

        let get_attr = |attr_id: c_int| -> Option<i32> {
            let mut val: c_int = 0;
            // SAFETY: Valid pointer to `c_int`.
            let rc = unsafe { (self.hip_device_get_attribute)(&mut val, attr_id, ordinal_i32) };
            if rc == HIP_SUCCESS {
                Some(val)
            } else {
                None
            }
        };

        let compute_units = get_attr(HIP_DEVICE_ATTRIBUTE_MULTIPROCESSOR_COUNT)
            .unwrap_or(0)
            .max(0) as u32;
        let max_threads_per_block = get_attr(HIP_DEVICE_ATTRIBUTE_MAX_THREADS_PER_BLOCK)
            .unwrap_or(0)
            .max(0) as u32;
        let max_grid_dim_x = get_attr(HIP_DEVICE_ATTRIBUTE_MAX_GRID_DIM_X)
            .filter(|&v| v > 0)
            .map(|v| v as u32)
            .unwrap_or(65_535);
        let can_map_attr = get_attr(HIP_DEVICE_ATTRIBUTE_CAN_MAP_HOST_MEMORY).unwrap_or(0);
        let integrated_attr = get_attr(HIP_DEVICE_ATTRIBUTE_INTEGRATED).unwrap_or(0);
        let reported_warp = get_attr(HIP_DEVICE_ATTRIBUTE_WARP_SIZE).unwrap_or(0);

        // Allocate a generous 8-byte-aligned 4096-byte heap buffer (never a small
        // stack struct!) solely to extract `gcnArchName` from `hipGetDeviceProperties*`.
        let mut prop_words = vec![0u64; HIP_DEVICE_PROP_BUF_U64_WORDS];
        // SAFETY: `prop_words` provides 4096 zeroed, 8-byte-aligned bytes on the heap,
        // far larger than `hipDeviceProp_tR0600` (1472B) and `hipDeviceProp_tR0000` (792B).
        check_hip(
            unsafe {
                (self.hip_get_device_properties)(prop_words.as_mut_ptr().cast(), ordinal_i32)
            },
            "hipGetDeviceProperties",
        )?;
        // SAFETY: Viewing initialized `[u64; 512]` heap slice as 4096 bytes.
        let prop_bytes: &[u8] = unsafe {
            std::slice::from_raw_parts(
                prop_words.as_ptr().cast::<u8>(),
                prop_words.len() * std::mem::size_of::<u64>(),
            )
        };

        // Refuse the device if no valid `gfx*` architecture string can be parsed —
        // never fall back to a guessed architecture or garbage `warp_size`.
        let (gcn_arch_name, arch) = parse_gcn_arch_from_prop_bytes(prop_bytes, self.prop_abi)
            .with_context(|| {
                format!(
                    "refusing AMD HIP device {ordinal} (`{name}`): unable to parse supported gfx* gcnArchName"
                )
            })?;

        // Derive wavefront size strictly from the validated `AmdGpuArch` (32 or 64).
        let wavefront_size = arch.wavefront_size();
        if reported_warp > 0 && reported_warp as u32 != wavefront_size {
            warn!(
                ordinal,
                device = %name,
                gcn_arch = %gcn_arch_name,
                reported_warp,
                validated_wavefront = wavefront_size,
                "hipDeviceAttributeWarpSize differed from validated arch wavefront size; using validated arch wavefront"
            );
        }

        Ok(AmdDeviceInfo {
            ordinal,
            name,
            gcn_arch_name,
            arch,
            total_mem_bytes: total_mem as u64,
            free_mem_bytes: free_mem as u64,
            free_mem_measured: mem_info_ok,
            compute_units,
            wavefront_size,
            max_threads_per_block,
            max_grid_dim_x,
            can_map_host_memory: can_map_attr != 0
                || integrated_attr != 0
                || arch.is_unified_memory_apu(),
        })
    }
}

/// Extract and validate `gcnArchName` + [`AmdGpuArch`] from a raw
/// `hipGetDeviceProperties*` byte buffer at the documented R0600 (offset 1160)
/// or R0000 (offset 396) slot, with a fallback `gfx*` token scan for forward
/// ROCm 7+ compatibility. Fails closed (`Err`) if no supported `gfx*` arch is found.
fn parse_gcn_arch_from_prop_bytes(
    bytes: &[u8],
    abi: HipDevicePropAbi,
) -> Result<(String, AmdGpuArch)> {
    let offset = match abi {
        HipDevicePropAbi::R0600 => HIP_PROP_R0600_GCN_ARCH_NAME_OFFSET,
        HipDevicePropAbi::R0000 => HIP_PROP_R0000_GCN_ARCH_NAME_OFFSET,
    };
    if let Some(slot) = bytes.get(offset..offset + HIP_PROP_GCN_ARCH_NAME_LEN) {
        let end = slot.iter().position(|&b| b == 0).unwrap_or(slot.len());
        let raw = String::from_utf8_lossy(&slot[..end]).trim().to_string();
        if let Some(arch) = AmdGpuArch::from_gcn_arch_name(&raw) {
            return Ok((raw, arch));
        }
    }
    if let Some(found) = scan_gfx_arch_token(bytes) {
        if let Some(arch) = AmdGpuArch::from_gcn_arch_name(&found) {
            return Ok((found, arch));
        }
    }
    bail!(
        "no recognized AMD gfx* gcnArchName found in {:?} device properties buffer",
        abi
    )
}

fn scan_gfx_arch_token(bytes: &[u8]) -> Option<String> {
    for win in bytes.windows(6) {
        if &win[..3] == b"gfx" && win[3].is_ascii_hexdigit() {
            let start = win.as_ptr() as usize - bytes.as_ptr() as usize;
            let mut end = start + 3;
            while end < bytes.len()
                && (bytes[end].is_ascii_alphanumeric()
                    || bytes[end] == b':'
                    || bytes[end] == b'-'
                    || bytes[end] == b'+')
            {
                end += 1;
            }
            // Require NUL-termination in the properties buffer so arbitrary binary fields cannot match.
            if end < bytes.len() && bytes[end] == 0 {
                if let Ok(s) = std::str::from_utf8(&bytes[start..end]) {
                    if AmdGpuArch::from_gcn_arch_name(s).is_some() {
                        return Some(s.to_string());
                    }
                }
            }
        }
    }
    None
}

type HiprtcCreateProgramFn = unsafe extern "C" fn(
    *mut HiprtcProgram,
    *const c_char,
    *const c_char,
    c_int,
    *const *const c_char,
    *const *const c_char,
) -> HiprtcResult;
type HiprtcCompileProgramFn =
    unsafe extern "C" fn(HiprtcProgram, c_int, *const *const c_char) -> HiprtcResult;
type HiprtcGetCodeSizeFn = unsafe extern "C" fn(HiprtcProgram, *mut usize) -> HiprtcResult;
type HiprtcGetCodeFn = unsafe extern "C" fn(HiprtcProgram, *mut c_char) -> HiprtcResult;
type HiprtcGetProgramLogSizeFn = unsafe extern "C" fn(HiprtcProgram, *mut usize) -> HiprtcResult;
type HiprtcGetProgramLogFn = unsafe extern "C" fn(HiprtcProgram, *mut c_char) -> HiprtcResult;
type HiprtcDestroyProgramFn = unsafe extern "C" fn(*mut HiprtcProgram) -> HiprtcResult;

/// Dynamically loaded ROCm HIPRTC runtime JIT compiler (`libhiprtc` / `hiprtc060*.dll`).
pub struct HiprtcApi {
    /// Loaded shared library path or soname.
    pub library_name: String,
    create_program: HiprtcCreateProgramFn,
    compile_program: HiprtcCompileProgramFn,
    get_code_size: HiprtcGetCodeSizeFn,
    get_code: HiprtcGetCodeFn,
    get_program_log_size: HiprtcGetProgramLogSizeFn,
    get_program_log: HiprtcGetProgramLogFn,
    destroy_program: HiprtcDestroyProgramFn,
    _lib: libloading::Library,
}

// SAFETY: HIPRTC symbols are immutable process-global C entry points pinned by `_lib`.
unsafe impl Send for HiprtcApi {}
unsafe impl Sync for HiprtcApi {}

impl std::fmt::Debug for HiprtcApi {
    fn fmt(&self, f: &mut std::fmt::Formatter<'_>) -> std::fmt::Result {
        f.debug_struct("HiprtcApi")
            .field("library_name", &self.library_name)
            .finish_non_exhaustive()
    }
}

impl HiprtcApi {
    /// Probe and dynamically load `libhiprtc` if installed on the host.
    pub fn try_load() -> Option<Self> {
        let candidates = expand_rocm_library_candidates(
            hiprtc_library_candidates(),
            &[
                "libhiprtc.so.7",
                "libhiprtc.so.6",
                "libhiprtc.so",
                "hiprtc0702.dll",
                "hiprtc0701.dll",
                "hiprtc0700.dll",
                "hiprtc0604.dll",
                "hiprtc0600.dll",
                "hiprtc.dll",
            ],
        );
        for candidate in &candidates {
            // SAFETY: Probing standard ROCm HIPRTC runtime library names.
            if let Ok(lib) = unsafe { libloading::Library::new(candidate.as_str()) } {
                if let Ok(api) = Self::from_library(candidate.clone(), lib) {
                    return Some(api);
                }
            }
        }
        None
    }

    fn from_library(library_name: String, lib: libloading::Library) -> Result<Self> {
        macro_rules! load_sym {
            ($name:literal, $ty:ty) => {{
                // SAFETY: Exact C ABI signature from `hip/hiprtc.h`.
                let sym: libloading::Symbol<'_, $ty> = unsafe {
                    lib.get($name)
                        .with_context(|| format!("missing HIPRTC symbol {:?}", $name))?
                };
                *sym
            }};
        }

        Ok(Self {
            library_name,
            create_program: load_sym!(b"hiprtcCreateProgram\0", HiprtcCreateProgramFn),
            compile_program: load_sym!(b"hiprtcCompileProgram\0", HiprtcCompileProgramFn),
            get_code_size: load_sym!(b"hiprtcGetCodeSize\0", HiprtcGetCodeSizeFn),
            get_code: load_sym!(b"hiprtcGetCode\0", HiprtcGetCodeFn),
            get_program_log_size: load_sym!(
                b"hiprtcGetProgramLogSize\0",
                HiprtcGetProgramLogSizeFn
            ),
            get_program_log: load_sym!(b"hiprtcGetProgramLog\0", HiprtcGetProgramLogFn),
            destroy_program: load_sym!(b"hiprtcDestroyProgram\0", HiprtcDestroyProgramFn),
            _lib: lib,
        })
    }

    /// Compile HIP C++17 source at runtime directly to an AMDGCN HSACO ELF binary.
    pub fn compile_to_hsaco(
        &self,
        source: &str,
        program_name: &str,
        arch: AmdGpuArch,
    ) -> Result<(Vec<u8>, String)> {
        let c_src = CString::new(source).context("HIP source contains interior NUL")?;
        let c_name = CString::new(program_name).context("program name contains interior NUL")?;
        let mut prog: HiprtcProgram = ptr::null_mut();

        check_hiprtc(
            // SAFETY: Valid NUL-terminated strings, zero headers.
            unsafe {
                (self.create_program)(
                    &mut prog,
                    c_src.as_ptr(),
                    c_name.as_ptr(),
                    0,
                    ptr::null(),
                    ptr::null(),
                )
            },
            "hiprtcCreateProgram",
        )?;

        struct Guard<'a> {
            api: &'a HiprtcApi,
            prog: HiprtcProgram,
        }
        impl Drop for Guard<'_> {
            fn drop(&mut self) {
                if !self.prog.is_null() {
                    // SAFETY: Program created by `hiprtcCreateProgram`.
                    unsafe {
                        let _ = (self.api.destroy_program)(&mut self.prog);
                    }
                }
            }
        }
        let guard = Guard { api: self, prog };

        let arch_opt = CString::new(format!("--offload-arch={}", arch.gcn_arch_name()))?;
        let opt_level = CString::new("-O3")?;
        let std_opt = CString::new("-std=c++17")?;
        let opts = [arch_opt.as_ptr(), opt_level.as_ptr(), std_opt.as_ptr()];

        // SAFETY: All option strings are NUL-terminated for the call lifetime.
        let rc = unsafe { (self.compile_program)(guard.prog, opts.len() as c_int, opts.as_ptr()) };

        let mut log_size: usize = 0;
        let log_text = unsafe {
            if (self.get_program_log_size)(guard.prog, &mut log_size) == HIPRTC_SUCCESS
                && log_size > 1
            {
                let mut buf = vec![0u8; log_size];
                if (self.get_program_log)(guard.prog, buf.as_mut_ptr().cast()) == HIPRTC_SUCCESS {
                    let end = buf.iter().position(|&b| b == 0).unwrap_or(buf.len());
                    String::from_utf8_lossy(&buf[..end]).trim().to_string()
                } else {
                    String::new()
                }
            } else {
                String::new()
            }
        };

        if rc != HIPRTC_SUCCESS {
            bail!(
                "hiprtcCompileProgram failed (code {rc}) for {}: {log_text}",
                arch.gcn_arch_name()
            );
        }

        let mut code_size: usize = 0;
        // SAFETY: Valid compiled HIPRTC program.
        check_hiprtc(
            unsafe { (self.get_code_size)(guard.prog, &mut code_size) },
            "hiprtcGetCodeSize",
        )?;
        let mut hsaco = vec![0u8; code_size];
        // SAFETY: `hsaco` is sized to `code_size`.
        check_hiprtc(
            unsafe { (self.get_code)(guard.prog, hsaco.as_mut_ptr().cast()) },
            "hiprtcGetCode",
        )?;

        Ok((hsaco, log_text))
    }
}

// ============================================================================
// Runtime 3-Path Compilation Pipeline (`AmdKernelCompiler`)
// ============================================================================

/// Compilation path used to produce AMDGCN HSACO or machine assembly.
#[derive(Debug, Clone, Copy, PartialEq, Eq, Serialize, Deserialize)]
pub enum AmdCompilePath {
    /// Path A: `mlir-opt` -> `mlir-translate --mlir-to-llvmir` -> `llc` -> `lld`.
    MlirToolchain,
    /// Path B: Pure-Rust [`amdgcn_llvm_emitter`] -> `llc -march=amdgcn` -> `lld`.
    DirectLlvmAmdgcn,
    /// Path C: Zero-LLVM-tools `libhiprtc` runtime JIT of [`AMD_HIP_QUANT_KERNELS`].
    HiprtcRuntimeJit,
}

/// Discovered host compiler toolchain inventory for AMD GPU kernel compilation.
#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
pub struct AmdToolchainProbe {
    /// Path to `mlir-opt` if installed.
    pub mlir_opt: Option<PathBuf>,
    /// Path to `mlir-translate` if installed.
    pub mlir_translate: Option<PathBuf>,
    /// Path to `llc` (with `amdgcn` target verified) if installed.
    pub llc: Option<PathBuf>,
    /// Detected LLVM major version of `llc` (e.g. `14`, `18`, `19`).
    pub llc_llvm_major: Option<u32>,
    /// Path to `ld.lld` / `lld` if installed.
    pub lld: Option<PathBuf>,
    /// Whether `libhiprtc` loaded dynamically via `libloading`.
    pub hiprtc_available: bool,
}

impl AmdToolchainProbe {
    /// Ordered list of all compilation paths available on this host (including
    /// offline MLIR dialect lowering and assembly-only `llc` codegen).
    pub fn available_paths(&self) -> Vec<AmdCompilePath> {
        let mut paths = Vec::new();
        if self.mlir_opt.is_some()
            && self.mlir_translate.is_some()
            && self.llc.is_some()
            && self.lld.is_some()
        {
            paths.push(AmdCompilePath::MlirToolchain);
        }
        if self.llc.is_some() {
            paths.push(AmdCompilePath::DirectLlvmAmdgcn);
        }
        if self.hiprtc_available {
            paths.push(AmdCompilePath::HiprtcRuntimeJit);
        }
        paths
    }

    /// Ordered list of compilation paths that emit an executable HSACO ELF
    /// matching the raw-pointer `extern "C" selfware_*` ABI expected by
    /// [`AmdMlirComputeBackend::matvec_quant`] (`Path C: HIPRTC` and
    /// `Path B: DirectLlvmAmdgcn` with both `llc` and `lld`).
    ///
    /// Note: Path A (`MlirToolchain`) emits high-level MLIR dialect
    /// `gpu.func @matvec_*` kernels with memref descriptors and is intentionally
    /// excluded from runtime GPU dispatch (`AGENTS.md` Rule 3).
    pub fn runtime_executable_paths(&self) -> Vec<AmdCompilePath> {
        let mut paths = Vec::new();
        if self.hiprtc_available {
            paths.push(AmdCompilePath::HiprtcRuntimeJit);
        }
        if self.llc.is_some() && self.lld.is_some() {
            paths.push(AmdCompilePath::DirectLlvmAmdgcn);
        }
        paths
    }
}

/// Required raw-pointer `selfware_*` kernel symbols for a runtime-executable
/// [`AmdCompilePath`].
pub fn required_amd_kernel_symbols(path: AmdCompilePath) -> &'static [&'static str] {
    match path {
        AmdCompilePath::HiprtcRuntimeJit => &[
            "selfware_matvec_f32",
            "selfware_matvec_f16",
            "selfware_matvec_bf16",
            "selfware_matvec_q8_0",
            "selfware_matvec_q4_0",
            "selfware_matvec_q4_1",
            "selfware_matvec_q5_0",
            "selfware_matvec_q5_1",
            "selfware_matvec_q2_k",
            "selfware_matvec_q3_k",
            "selfware_matvec_q4_k",
            "selfware_matvec_q5_k",
            "selfware_matvec_q6_k",
            "selfware_matvec_iq4_nl",
            "selfware_matvec_iq4_xs",
            "selfware_matvec_q2_0",
            "selfware_matvec_ptq1_0",
            "selfware_matvec_mt_f32",
            "selfware_matvec_mt_f16",
            "selfware_matvec_mt_bf16",
            "selfware_matvec_mt_q8_0",
            "selfware_matvec_mt_q4_0",
            "selfware_matvec_mt_q4_k",
            "selfware_matvec_mt_q5_k",
            "selfware_matvec_mt_q6_k",
            "selfware_matvec_mt_iq4_nl",
            "selfware_matvec_mt_iq4_xs",
            "selfware_matvec_mt_q2_0",
            "selfware_matvec_mt_ptq1_0",
            "selfware_rmsnorm_f32",
            "selfware_silu_mul_f32",
            "selfware_geglu_mul_f32",
            "selfware_rope_neox_f32",
            "selfware_prism_hadamard_128",
        ],
        AmdCompilePath::DirectLlvmAmdgcn => &[
            "selfware_matvec_f32",
            "selfware_matvec_q8_0",
            "selfware_matvec_q4_0",
            "selfware_matvec_ptq1_0",
            "selfware_rmsnorm_f32",
            "selfware_silu_mul_f32",
            "selfware_geglu_mul_f32",
        ],
        // Path A emits high-level MLIR dialect `@matvec_*` memref ABI, not raw-pointer `selfware_*`.
        AmdCompilePath::MlirToolchain => &[],
    }
}

fn validate_resolved_amd_kernel_set(
    path: AmdCompilePath,
    resolved: &std::collections::HashSet<&str>,
) -> Result<()> {
    let required = required_amd_kernel_symbols(path);
    ensure!(
        !required.is_empty(),
        "AMD compile path {path:?} does not produce raw-pointer selfware_* runtime kernels"
    );
    let missing: Vec<&str> = required
        .iter()
        .copied()
        .filter(|sym| !resolved.contains(sym))
        .collect();
    ensure!(
        missing.is_empty(),
        "AMD {path:?} HSACO module is missing required kernel symbol(s): {}",
        missing.join(", ")
    );
    Ok(())
}

/// Output artifact produced by [`AmdKernelCompiler`].
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct AmdCompiledArtifact {
    /// Which compilation path produced this artifact.
    pub path_used: AmdCompilePath,
    /// Target architecture compiled for.
    pub arch: AmdGpuArch,
    /// Linked HSACO ELF binary bytes (empty if only `.s` assembly was requested).
    pub hsaco_bytes: Vec<u8>,
    /// Optional AMDGCN assembly text produced by `llc`.
    pub assembly_text: Option<String>,
    /// Diagnostic compiler log.
    pub compiler_log: String,
}

/// Three-path AMD GPU kernel compiler orchestrating MLIR (`mlir-opt` +
/// `mlir-translate`), direct LLVM AMDGCN (`llc` + `lld`), and dynamic HIPRTC.
#[derive(Debug, Clone)]
pub struct AmdKernelCompiler {
    toolchain: AmdToolchainProbe,
}

impl AmdKernelCompiler {
    /// Probe the host for MLIR, LLVM `llc`/`lld`, and dynamic `libhiprtc`.
    pub fn detect() -> Self {
        let mlir_opt = find_executable("mlir-opt");
        let mlir_translate = find_executable("mlir-translate");
        let (llc, llc_llvm_major) = probe_llc_amdgcn();
        let lld = find_executable("ld.lld").or_else(|| find_executable("lld"));
        let hiprtc_available = HiprtcApi::try_load().is_some();

        Self {
            toolchain: AmdToolchainProbe {
                mlir_opt,
                mlir_translate,
                llc,
                llc_llvm_major,
                lld,
                hiprtc_available,
            },
        }
    }

    /// Inspect discovered host compiler tools.
    pub fn toolchain(&self) -> &AmdToolchainProbe {
        &self.toolchain
    }

    /// Compile the pure-Rust AMDGCN LLVM IR module into real AMDGCN machine
    /// assembly via `llc -march=amdgcn -mcpu=<arch>` (Path B).
    pub fn compile_llvm_ir_to_asm(&self, arch: AmdGpuArch) -> Result<String> {
        let llc = self
            .toolchain
            .llc
            .as_ref()
            .ok_or_else(|| anyhow!("llc with amdgcn target is not installed on this host"))?;
        let ir = amdgcn_llvm_emitter::emit_amdgcn_llvm_ir(arch);
        let mut cmd = Command::new(llc);
        crate::safety::process_env::sanitize_std_command_env_for_gpu_engine(&mut cmd);
        if self.toolchain.llc_llvm_major == Some(14) {
            cmd.arg("--opaque-pointers");
        }
        cmd.args([
            "-march=amdgcn",
            &format!("-mcpu={}", arch.gcn_arch_name()),
            "-o",
            "-",
        ])
        .stdin(Stdio::piped())
        .stdout(Stdio::piped())
        .stderr(Stdio::piped());

        let mut child = cmd.spawn().context("failed to spawn llc")?;
        if let Some(mut stdin) = child.stdin.take() {
            stdin.write_all(ir.as_bytes())?;
        }
        let output = child.wait_with_output()?;
        if !output.status.success() {
            bail!(
                "llc -march=amdgcn -mcpu={} failed: {}",
                arch.gcn_arch_name(),
                String::from_utf8_lossy(&output.stderr).trim()
            );
        }
        Ok(String::from_utf8_lossy(&output.stdout).into_owned())
    }

    /// Compile the best runtime-executable kernel bundle into an HSACO ELF
    /// binary matching the raw-pointer `selfware_*` ABI for `arch`, trying
    /// Path C (HIPRTC full 24-format suite) and then Path B (direct LLVM AMDGCN
    /// `llc` + `lld`).
    ///
    /// Path A (`MlirToolchain`) is kept separate as [`Self::compile_offline_mlir_hsaco`]
    /// because [`mlir_emitter`] emits high-level memref-ABI `@matvec_*` MLIR
    /// dialect kernels rather than the raw-pointer `selfware_*` runtime ABI.
    pub fn compile_hsaco(&self, arch: AmdGpuArch) -> Result<AmdCompiledArtifact> {
        let mut errors = Vec::new();

        // Path C: Zero-LLVM-tools HIPRTC runtime JIT (covers all 21+ GGML formats).
        if let Some(hiprtc) = HiprtcApi::try_load() {
            match hiprtc.compile_to_hsaco(AMD_HIP_QUANT_KERNELS, "selfware_hip_kernels.hip", arch) {
                Ok((hsaco_bytes, compiler_log)) => {
                    return Ok(AmdCompiledArtifact {
                        path_used: AmdCompilePath::HiprtcRuntimeJit,
                        arch,
                        hsaco_bytes,
                        assembly_text: None,
                        compiler_log,
                    });
                }
                Err(err) => {
                    warn!("HIPRTC compile failed ({err}); falling back to direct AMDGCN LLVM pipeline");
                    errors.push(format!("HIPRTC: {err}"));
                }
            }
        }

        // Path B: Direct pure-Rust AMDGCN LLVM IR -> `llc --filetype=obj` -> `lld -shared`.
        if let (Some(llc), Some(lld)) = (&self.toolchain.llc, &self.toolchain.lld) {
            let ir = amdgcn_llvm_emitter::emit_amdgcn_llvm_ir(arch);
            match link_llvm_ir_to_hsaco(llc, lld, self.toolchain.llc_llvm_major, arch, &ir) {
                Ok(hsaco_bytes) => {
                    return Ok(AmdCompiledArtifact {
                        path_used: AmdCompilePath::DirectLlvmAmdgcn,
                        arch,
                        hsaco_bytes,
                        assembly_text: None,
                        compiler_log: format!(
                            "compiled pure-Rust AMDGCN LLVM IR via {} + {}",
                            llc.display(),
                            lld.display()
                        ),
                    });
                }
                Err(err) => errors.push(format!("DirectLlvmAmdgcn: {err}")),
            }
        }

        if errors.is_empty() {
            bail!(
                "no runtime-executable AMD GPU compiler pipeline available on this host (requires libhiprtc or both llc[amdgcn] and lld)"
            )
        } else {
            bail!(
                "all runtime-executable AMD GPU compiler pipelines failed for {}: {}",
                arch.gcn_arch_name(),
                errors.join("; ")
            )
        }
    }

    /// Offline MLIR dialect lowering pipeline (`Path A`: `mlir-opt` ->
    /// `mlir-translate --mlir-to-llvmir` -> `llc` -> `lld`).
    ///
    /// Emits high-level memref-ABI `@matvec_*` kernels from [`mlir_emitter`] for
    /// offline IR compilation and verification; NOT used by live
    /// [`AmdMlirComputeBackend::matvec_quant`] raw-pointer dispatch.
    pub fn compile_offline_mlir_hsaco(&self, arch: AmdGpuArch) -> Result<AmdCompiledArtifact> {
        let (Some(mlir_opt), Some(mlir_translate), Some(llc), Some(lld)) = (
            &self.toolchain.mlir_opt,
            &self.toolchain.mlir_translate,
            &self.toolchain.llc,
            &self.toolchain.lld,
        ) else {
            bail!("offline MLIR toolchain requires mlir-opt, mlir-translate, llc[amdgcn], and lld");
        };
        self.compile_via_mlir_toolchain(mlir_opt, mlir_translate, llc, lld, arch)
    }

    fn compile_via_mlir_toolchain(
        &self,
        mlir_opt: &PathBuf,
        mlir_translate: &PathBuf,
        llc: &PathBuf,
        lld: &PathBuf,
        arch: AmdGpuArch,
    ) -> Result<AmdCompiledArtifact> {
        let mlir = mlir_emitter::emit_mlir_module(arch);
        let lowered_mlir = run_piped_tool(
            mlir_opt,
            &[
                "--convert-scf-to-cf",
                "--convert-gpu-to-rocdl",
                "--reconcile-unrealized-casts",
            ],
            mlir.as_bytes(),
        )?;
        let llvm_ir = run_piped_tool(mlir_translate, &["--mlir-to-llvmir"], &lowered_mlir)?;
        let llvm_ir_str = String::from_utf8(llvm_ir)?;
        let hsaco_bytes =
            link_llvm_ir_to_hsaco(llc, lld, self.toolchain.llc_llvm_major, arch, &llvm_ir_str)?;
        Ok(AmdCompiledArtifact {
            path_used: AmdCompilePath::MlirToolchain,
            arch,
            hsaco_bytes,
            assembly_text: None,
            compiler_log: format!(
                "lowered MLIR gpu/amdgpu/rocdl pipeline for {}",
                arch.gcn_arch_name()
            ),
        })
    }
}

fn run_piped_tool(tool: &PathBuf, args: &[&str], input: &[u8]) -> Result<Vec<u8>> {
    let mut cmd = Command::new(tool);
    crate::safety::process_env::sanitize_std_command_env_for_gpu_engine(&mut cmd);
    let mut child = cmd
        .args(args)
        .stdin(Stdio::piped())
        .stdout(Stdio::piped())
        .stderr(Stdio::piped())
        .spawn()
        .with_context(|| format!("failed to spawn {}", tool.display()))?;
    if let Some(mut stdin) = child.stdin.take() {
        stdin.write_all(input)?;
    }
    let output = child.wait_with_output()?;
    if !output.status.success() {
        bail!(
            "{} failed: {}",
            tool.display(),
            String::from_utf8_lossy(&output.stderr).trim()
        );
    }
    Ok(output.stdout)
}

fn link_llvm_ir_to_hsaco(
    llc: &PathBuf,
    lld: &PathBuf,
    llvm_major: Option<u32>,
    arch: AmdGpuArch,
    llvm_ir: &str,
) -> Result<Vec<u8>> {
    let temp_dir =
        tempfile::tempdir().context("failed to create temporary directory for HSACO link")?;
    let obj_path = temp_dir
        .path()
        .join(format!("selfware_amd_{}.o", arch.gcn_arch_name()));
    let hsaco_path = temp_dir
        .path()
        .join(format!("selfware_amd_{}.hsaco", arch.gcn_arch_name()));

    let mut llc_cmd = Command::new(llc);
    crate::safety::process_env::sanitize_std_command_env_for_gpu_engine(&mut llc_cmd);
    if llvm_major == Some(14) {
        llc_cmd.arg("--opaque-pointers");
    }
    let obj_str = obj_path.to_string_lossy().into_owned();
    let mut child = llc_cmd
        .args([
            "-march=amdgcn",
            &format!("-mcpu={}", arch.gcn_arch_name()),
            "--filetype=obj",
            "-o",
            &obj_str,
        ])
        .stdin(Stdio::piped())
        .stdout(Stdio::piped())
        .stderr(Stdio::piped())
        .spawn()
        .context("failed to spawn llc for AMDGCN object generation")?;
    if let Some(mut stdin) = child.stdin.take() {
        stdin.write_all(llvm_ir.as_bytes())?;
    }
    let llc_out = child.wait_with_output()?;
    if !llc_out.status.success() {
        bail!(
            "llc --filetype=obj failed for {}: {}",
            arch.gcn_arch_name(),
            String::from_utf8_lossy(&llc_out.stderr).trim()
        );
    }

    let hsaco_str = hsaco_path.to_string_lossy().into_owned();
    let mut lld_cmd = Command::new(lld);
    crate::safety::process_env::sanitize_std_command_env_for_gpu_engine(&mut lld_cmd);
    if lld
        .file_name()
        .and_then(|n| n.to_str())
        .is_some_and(|n| n == "lld" || n == "lld.exe")
    {
        lld_cmd.args(["-flavor", "gnu"]);
    }
    let lld_out = lld_cmd
        .args(["-shared", &obj_str, "-o", &hsaco_str])
        .output()
        .context("failed to spawn lld to link HSACO")?;
    if !lld_out.status.success() {
        bail!(
            "lld HSACO link failed: {}",
            String::from_utf8_lossy(&lld_out.stderr).trim()
        );
    }

    let bytes = std::fs::read(&hsaco_path).context("failed to read linked HSACO ELF")?;
    ensure!(
        bytes.len() >= 4 && &bytes[..4] == b"\x7fELF",
        "linked HSACO artifact did not start with ELF magic"
    );
    Ok(bytes)
}

fn find_executable(name: &str) -> Option<PathBuf> {
    let path_var = std::env::var_os("PATH")?;
    for dir in std::env::split_paths(&path_var) {
        let candidate = dir.join(name);
        if candidate.is_file() {
            return Some(candidate);
        }
        #[cfg(target_os = "windows")]
        {
            let exe = dir.join(format!("{name}.exe"));
            if exe.is_file() {
                return Some(exe);
            }
        }
    }
    None
}

fn probe_llc_amdgcn() -> (Option<PathBuf>, Option<u32>) {
    let Some(llc) = find_executable("llc") else {
        return (None, None);
    };
    let mut cmd = Command::new(&llc);
    crate::safety::process_env::sanitize_std_command_env_for_gpu_engine(&mut cmd);
    cmd.arg("--version");
    let Ok(out) = crate::tools::process_guard::std_output_bounded_in_process_group(
        &mut cmd,
        std::time::Duration::from_secs(5),
        64 * 1024,
    ) else {
        return (None, None);
    };
    if !out.status.success() {
        return (None, None);
    }
    let text = String::from_utf8_lossy(&out.stdout);
    if !text.contains("amdgcn") {
        return (None, None);
    }
    let major = text.lines().find_map(|line| {
        let pos = line.find("LLVM version ")?;
        let ver = line[pos + "LLVM version ".len()..].trim();
        ver.split('.').next()?.parse::<u32>().ok()
    });
    (Some(llc), major)
}

// ============================================================================
// Public Device Info, Honest Probe Status, RAII Buffers & Compute Backend
// ============================================================================

/// Measured hardware capabilities of one AMD ROCm/HIP GPU device.
#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
pub struct AmdDeviceInfo {
    /// Zero-based HIP device ordinal.
    pub ordinal: usize,
    /// Product name reported by `hipDeviceGetName`.
    pub name: String,
    /// Raw ROCm `gcnArchName` string (e.g. `"gfx1151"`, `"gfx942:sramecc+:xnack-"`).
    pub gcn_arch_name: String,
    /// Classified [`AmdGpuArch`].
    pub arch: AmdGpuArch,
    /// Total global VRAM (or UMA carveout) in bytes from `hipMemGetInfo` / `hipDeviceTotalMem`.
    pub total_mem_bytes: u64,
    /// Free global VRAM in bytes reported by `hipMemGetInfo` (`0` when unmeasured).
    #[serde(default)]
    pub free_mem_bytes: u64,
    /// `true` iff `free_mem_bytes` was genuinely measured via `hipMemGetInfo`.
    #[serde(default)]
    pub free_mem_measured: bool,
    /// Compute Unit (CU / WGP) count from `hipDeviceGetAttribute`.
    pub compute_units: u32,
    /// Hardware wavefront size derived from validated [`AmdGpuArch`] (`32` on RDNA, `64` on CDNA).
    pub wavefront_size: u32,
    /// Maximum work-items per workgroup.
    pub max_threads_per_block: u32,
    /// Maximum grid X-dimension (`hipDeviceAttributeMaxGridDimX`).
    pub max_grid_dim_x: u32,
    /// Whether host-pinned memory can be mapped zero-copy into GPU address space.
    pub can_map_host_memory: bool,
}

impl AmdDeviceInfo {
    /// Honest usable VRAM in bytes: returns `min(free_mem_bytes, total_mem_bytes)`
    /// when free VRAM was measured via `hipMemGetInfo`, else `0` (`AGENTS.md`
    /// Rule 4: never claim total VRAM is free when occupancy was not measured).
    pub fn usable_vram_bytes(&self) -> u64 {
        if self.free_mem_measured {
            self.free_mem_bytes.min(self.total_mem_bytes)
        } else {
            0
        }
    }
}

/// Honest probe outcome for AMD MLIR / ROCm HIP acceleration (`AGENTS.md` Rule 3).
#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
pub enum AmdMlirProbeStatus {
    /// Real ROCm HIP runtime loaded, at least one runtime-executable HSACO
    /// compiler path exists, and a trial HSACO load resolved all required
    /// `selfware_*` kernel symbols on at least one AMD GPU.
    Available {
        /// Enumerated and load-verified AMD GPU devices.
        devices: Vec<AmdDeviceInfo>,
        /// Active runtime-executable compilation pipelines detected on this host.
        active_compile_paths: Vec<AmdCompilePath>,
    },
    /// No verified AMD GPU runtime execution available, but offline MLIR/LLVM
    /// AMDGCN compilation tools ARE available on this host.
    CompilerOnly {
        /// Available offline compilation paths.
        available_paths: Vec<AmdCompilePath>,
        /// Honest diagnostic explaining why GPU execution is inactive.
        reason: String,
    },
    /// Neither verified ROCm HIP GPU runtime nor offline AMDGCN compilation tools found.
    Unavailable(String),
}

impl AmdMlirProbeStatus {
    /// True ONLY when a real AMD GPU passed trial HSACO load and has an active
    /// runtime-executable compile path.
    pub fn is_gpu_available(&self) -> bool {
        matches!(
            self,
            Self::Available {
                devices,
                active_compile_paths,
            } if !devices.is_empty() && !active_compile_paths.is_empty()
        )
    }
}

/// RAII handle to an AMD HIP device memory allocation (`hipMalloc` / `hipFree`).
pub struct AmdDeviceBuffer {
    ptr: HipDevicePtr,
    byte_len: usize,
    device_ordinal: c_int,
    driver: Arc<HipDriverApi>,
}

// SAFETY: `AmdDeviceBuffer::drop` binds `self.device_ordinal` via `hipSetDevice`
// on the dropping thread before freeing via `hipFree`; `device_ptr()` is an immutable address.
unsafe impl Send for AmdDeviceBuffer {}
unsafe impl Sync for AmdDeviceBuffer {}

impl AmdDeviceBuffer {
    /// Raw GPU device pointer.
    pub fn device_ptr(&self) -> HipDevicePtr {
        self.ptr
    }

    /// Allocation size in bytes.
    pub fn byte_len(&self) -> usize {
        self.byte_len
    }
}

impl Drop for AmdDeviceBuffer {
    fn drop(&mut self) {
        if !self.ptr.is_null() {
            if let Err(err) = self.driver.set_device(self.device_ordinal) {
                warn!("hipSetDevice failed during AmdDeviceBuffer drop: {err}");
            } else {
                // SAFETY: `self.ptr` was allocated by `hipMalloc` on `self.device_ordinal`.
                let rc = unsafe { (self.driver.hip_free)(self.ptr) };
                if rc != HIP_SUCCESS {
                    warn!("hipFree failed during drop: hipError_t={rc}");
                }
            }
            self.ptr = ptr::null_mut();
        }
    }
}

/// RAII handle to a zero-copy Strix Halo UMA host-registered mapping
/// (`hipHostRegister` + `hipHostGetDevicePointer` / `hipHostUnregister`).
pub struct AmdUmaMapping {
    host_ptr: *mut c_void,
    device_ptr: HipDevicePtr,
    byte_len: usize,
    device_ordinal: c_int,
    driver: Arc<HipDriverApi>,
}

// SAFETY: `AmdUmaMapping::drop` binds `self.device_ordinal` via `hipSetDevice`
// before unregistering `self.host_ptr` via `hipHostUnregister`; `device_ptr()` is an immutable address.
unsafe impl Send for AmdUmaMapping {}
unsafe impl Sync for AmdUmaMapping {}

impl AmdUmaMapping {
    /// GPU-accessible device pointer aliasing the host memory without copying.
    pub fn device_ptr(&self) -> HipDevicePtr {
        self.device_ptr
    }

    /// Mapped region size in bytes.
    pub fn byte_len(&self) -> usize {
        self.byte_len
    }
}

impl Drop for AmdUmaMapping {
    fn drop(&mut self) {
        if !self.host_ptr.is_null() {
            if let Err(err) = self.driver.set_device(self.device_ordinal) {
                warn!("hipSetDevice failed during AmdUmaMapping drop: {err}");
            } else {
                // SAFETY: `self.host_ptr` was registered with `hipHostRegister` on `self.device_ordinal`.
                let rc = unsafe { (self.driver.hip_host_unregister)(self.host_ptr) };
                if rc != HIP_SUCCESS {
                    warn!("hipHostUnregister failed during drop: hipError_t={rc}");
                }
            }
            self.host_ptr = ptr::null_mut();
        }
    }
}

/// Single independent quantized matrix-vector job for
/// [`AmdMlirComputeBackend::matvec_quant_batch_device_ptrs`].
pub struct AmdMatvecJob<'a> {
    pub qtype: GgmlType,
    pub weights_dev_ptr: *const c_void,
    pub weights_total_bytes: usize,
    pub byte_offset: usize,
    pub out_rows: usize,
    pub in_cols: usize,
    pub x: &'a [f32],
    pub out: &'a mut [f32],
}

/// Persistent reusable device/host staging buffers serialized by mutex so steady-state
/// `matvec_quant_device_ptr` performs zero per-call `hipMalloc` / `hipFree` calls.
#[derive(Default)]
struct AmdScratch {
    x_scratch: Option<AmdDeviceBuffer>,
    out_scratch: Option<AmdDeviceBuffer>,
    host_q8_scratch: Vec<u8>,
    host_f32_scratch: Vec<u8>,
}

/// Pure-Rust AMD MLIR / AMDGCN / ROCm HIP compute backend.
pub struct AmdMlirComputeBackend {
    info: AmdDeviceInfo,
    device_ordinal: c_int,
    compile_path: AmdCompilePath,
    functions: HashMap<String, HipFunction>,
    scratch: Mutex<AmdScratch>,
    module: HipModule,
    stream: Mutex<HipStream>,
    driver: Arc<HipDriverApi>,
}

// SAFETY: Every HIP driver operation and `Drop` binds `self.device_ordinal` on
// the calling thread via `hipSetDevice` before calling into HIP, and stream
// launches/synchronizations are serialized under `self.stream`'s `Mutex`.
unsafe impl Send for AmdMlirComputeBackend {}
unsafe impl Sync for AmdMlirComputeBackend {}

impl Drop for AmdMlirComputeBackend {
    fn drop(&mut self) {
        let _ = self.driver.set_device(self.device_ordinal);
        if let Ok(mut sc) = self.scratch.lock() {
            sc.x_scratch = None;
            sc.out_scratch = None;
        }
        let mut stream_guard = self
            .stream
            .lock()
            .unwrap_or_else(|poisoned| poisoned.into_inner());
        if !(*stream_guard).is_null() {
            // SAFETY: Stream created by `hipStreamCreate` on `self.device_ordinal`.
            unsafe {
                let _ = (self.driver.hip_stream_destroy)(*stream_guard);
            }
            *stream_guard = ptr::null_mut();
        }
        drop(stream_guard);
        if !self.module.is_null() {
            // SAFETY: Module loaded by `hipModuleLoadData` on `self.device_ordinal`.
            unsafe {
                let _ = (self.driver.hip_module_unload)(self.module);
            }
            self.module = ptr::null_mut();
        }
    }
}

fn resolve_required_hip_kernels(
    driver: &HipDriverApi,
    module: HipModule,
    path: AmdCompilePath,
) -> Result<HashMap<String, HipFunction>> {
    let required = required_amd_kernel_symbols(path);
    ensure!(
        !required.is_empty(),
        "AMD compile path {path:?} does not expose raw-pointer selfware_* runtime kernels"
    );

    let mut functions = HashMap::with_capacity(required.len());
    let mut resolved_names = std::collections::HashSet::with_capacity(required.len());
    for &name in required {
        let c_name = CString::new(name)?;
        let mut func: HipFunction = ptr::null_mut();
        // SAFETY: Valid loaded `module` and NUL-terminated kernel symbol.
        let rc = unsafe { (driver.hip_module_get_function)(&mut func, module, c_name.as_ptr()) };
        if rc == HIP_SUCCESS && !func.is_null() {
            functions.insert(name.to_string(), func);
            resolved_names.insert(name);
        }
    }
    validate_resolved_amd_kernel_set(path, &resolved_names)?;
    Ok(functions)
}

fn trial_verify_amd_device(
    driver: &HipDriverApi,
    compiler: &AmdKernelCompiler,
    dev: &AmdDeviceInfo,
) -> Result<AmdCompilePath> {
    let ordinal_i32 = c_int::try_from(dev.ordinal)
        .map_err(|_| anyhow!("AMD HIP ordinal overflow: {}", dev.ordinal))?;
    driver.set_device(ordinal_i32)?;
    let artifact = compiler.compile_hsaco(dev.arch)?;
    driver.set_device(ordinal_i32)?;

    let mut module: HipModule = ptr::null_mut();
    // SAFETY: `artifact.hsaco_bytes` contains a compiled HSACO ELF image.
    check_hip(
        unsafe { (driver.hip_module_load_data)(&mut module, artifact.hsaco_bytes.as_ptr().cast()) },
        "hipModuleLoadData(probe)",
    )?;

    struct TrialModuleGuard<'a> {
        driver: &'a HipDriverApi,
        ordinal: c_int,
        module: HipModule,
    }
    impl Drop for TrialModuleGuard<'_> {
        fn drop(&mut self) {
            if !self.module.is_null() {
                let _ = self.driver.set_device(self.ordinal);
                // SAFETY: Trial module was loaded by `hipModuleLoadData`.
                unsafe {
                    let _ = (self.driver.hip_module_unload)(self.module);
                }
                self.module = ptr::null_mut();
            }
        }
    }
    let guard = TrialModuleGuard {
        driver,
        ordinal: ordinal_i32,
        module,
    };

    let _resolved = resolve_required_hip_kernels(driver, guard.module, artifact.path_used)?;
    Ok(artifact.path_used)
}

impl AmdMlirComputeBackend {
    /// Honestly probe this host for live ROCm HIP GPUs and AMDGCN/MLIR/HIPRTC
    /// compilation toolchains (`AGENTS.md` Rule 3).
    ///
    /// Returns [`AmdMlirProbeStatus::Available`] ONLY when:
    /// 1. `libamdhip64` loads and enumerates at least one device with a valid
    ///    parsed `gfx*` architecture,
    /// 2. At least one runtime-executable HSACO compiler path (`HIPRTC` or
    ///    `DirectLlvmAmdgcn` with both `llc` and `lld`) is present, AND
    /// 3. A trial HSACO compile + `hipModuleLoadData` + required `selfware_*`
    ///    symbol resolution succeeds on the device.
    pub fn probe() -> AmdMlirProbeStatus {
        let compiler = AmdKernelCompiler::detect();
        let available_paths = compiler.toolchain().available_paths();
        let runtime_paths = compiler.toolchain().runtime_executable_paths();

        let fallback_status = |reason: String| -> AmdMlirProbeStatus {
            if available_paths.is_empty() {
                AmdMlirProbeStatus::Unavailable(reason)
            } else {
                AmdMlirProbeStatus::CompilerOnly {
                    available_paths: available_paths.clone(),
                    reason,
                }
            }
        };

        let driver = match HipDriverApi::load() {
            Ok(d) => d,
            Err(err) => return fallback_status(err.to_string()),
        };

        let count = match driver.device_count() {
            Ok(c) => c,
            Err(err) => {
                return fallback_status(format!(
                    "ROCm HIP loaded, but hipGetDeviceCount failed: {err}"
                ));
            }
        };

        if count == 0 {
            return fallback_status("ROCm HIP loaded, but zero AMD GPUs were detected".to_string());
        }

        let mut devices = Vec::with_capacity(count);
        for ordinal in 0..count {
            match driver.query_device(ordinal) {
                Ok(dev) => devices.push(dev),
                Err(err) => warn!("skipping AMD HIP device {ordinal}: {err}"),
            }
        }

        if devices.is_empty() {
            return AmdMlirProbeStatus::Unavailable(
                "AMD HIP devices enumerated, but none returned valid gfx* properties".to_string(),
            );
        }

        if runtime_paths.is_empty() {
            return AmdMlirProbeStatus::Unavailable(
                "AMD HIP GPU detected, but no runtime-executable HSACO compiler (libhiprtc or llc[amdgcn]+lld) is available"
                    .to_string(),
            );
        }

        let mut verified_devices = Vec::with_capacity(devices.len());
        let mut trial_errors = Vec::new();
        for dev in devices {
            match trial_verify_amd_device(&driver, &compiler, &dev) {
                Ok(_path) => verified_devices.push(dev),
                Err(err) => {
                    warn!(
                        ordinal = dev.ordinal,
                        arch = %dev.arch.gcn_arch_name(),
                        "AMD HIP trial HSACO load failed: {err}"
                    );
                    trial_errors.push(format!(
                        "device {} ({}): {err}",
                        dev.ordinal, dev.gcn_arch_name
                    ));
                }
            }
        }

        if verified_devices.is_empty() {
            AmdMlirProbeStatus::Unavailable(format!(
                "AMD HIP trial HSACO verification failed on all devices: {}",
                trial_errors.join("; ")
            ))
        } else {
            AmdMlirProbeStatus::Available {
                devices: verified_devices,
                active_compile_paths: runtime_paths,
            }
        }
    }

    /// Initialize a live ROCm HIP device context, stream, and HSACO module on
    /// `device_ordinal`. Fails closed if any required `selfware_*` kernel symbol
    /// fails to resolve.
    pub fn try_new(device_ordinal: usize) -> Result<Self> {
        let driver = Arc::new(HipDriverApi::load()?);
        let count = driver.device_count()?;
        ensure!(
            device_ordinal < count,
            "requested AMD HIP device ordinal {device_ordinal}, but host exposes {count} device(s)"
        );
        let ordinal_i32 = c_int::try_from(device_ordinal)
            .map_err(|_| anyhow!("AMD HIP ordinal overflow: {device_ordinal}"))?;

        driver.set_device(ordinal_i32)?;
        let info = driver.query_device(device_ordinal)?;

        let compiler = AmdKernelCompiler::detect();
        let artifact = compiler.compile_hsaco(info.arch)?;
        driver.set_device(ordinal_i32)?;

        let mut module: HipModule = ptr::null_mut();
        // SAFETY: `artifact.hsaco_bytes` contains a valid ELF HSACO image.
        check_hip(
            unsafe {
                (driver.hip_module_load_data)(&mut module, artifact.hsaco_bytes.as_ptr().cast())
            },
            "hipModuleLoadData",
        )?;

        let functions = match resolve_required_hip_kernels(&driver, module, artifact.path_used) {
            Ok(fns) => fns,
            Err(err) => {
                let _ = driver.set_device(ordinal_i32);
                // SAFETY: Unloading module after failed symbol verification.
                unsafe {
                    let _ = (driver.hip_module_unload)(module);
                }
                return Err(err);
            }
        };

        let mut stream: HipStream = ptr::null_mut();
        if let Err(err) = check_hip(
            // SAFETY: Valid active HIP device context.
            unsafe { (driver.hip_stream_create)(&mut stream) },
            "hipStreamCreate",
        ) {
            let _ = driver.set_device(ordinal_i32);
            unsafe {
                let _ = (driver.hip_module_unload)(module);
            }
            return Err(err);
        }

        info!(
            device = %info.name,
            arch = %info.arch.gcn_arch_name(),
            wavefront = info.wavefront_size,
            path = ?artifact.path_used,
            hsaco_bytes = artifact.hsaco_bytes.len(),
            loaded_kernels = functions.len(),
            "loaded AMD HSACO compute module"
        );
        debug!(
            loaded_kernels = functions.len(),
            "resolved all required AMD HIP kernel entry points"
        );

        Ok(Self {
            info,
            device_ordinal: ordinal_i32,
            compile_path: artifact.path_used,
            functions,
            scratch: Mutex::new(AmdScratch::default()),
            module,
            stream: Mutex::new(stream),
            driver,
        })
    }

    fn bind_device(&self) -> Result<()> {
        self.driver.set_device(self.device_ordinal)
    }

    /// Active AMD GPU descriptor.
    pub fn device_info(&self) -> &AmdDeviceInfo {
        &self.info
    }

    /// Compilation path that produced the loaded HSACO module.
    pub fn compile_path(&self) -> AmdCompilePath {
        self.compile_path
    }

    /// Allocate device memory (`hipMalloc`) and copy host bytes (`hipMemcpy`).
    pub fn upload_bytes(&self, data: &[u8]) -> Result<AmdDeviceBuffer> {
        ensure!(!data.is_empty(), "cannot upload empty buffer to AMD GPU");
        self.bind_device()?;
        let mut ptr: HipDevicePtr = ptr::null_mut();
        // SAFETY: Valid active HIP device bound via `self.bind_device()`.
        check_hip(
            unsafe { (self.driver.hip_malloc)(&mut ptr, data.len()) },
            "hipMalloc",
        )?;
        let buf = AmdDeviceBuffer {
            ptr,
            byte_len: data.len(),
            device_ordinal: self.device_ordinal,
            driver: Arc::clone(&self.driver),
        };
        // SAFETY: `buf.ptr` is allocated for `data.len()` bytes on `self.device_ordinal`.
        check_hip(
            unsafe {
                (self.driver.hip_memcpy)(
                    buf.ptr,
                    data.as_ptr().cast(),
                    data.len(),
                    HIP_MEMCPY_HOST_TO_DEVICE,
                )
            },
            "hipMemcpy(HtoD)",
        )?;
        Ok(buf)
    }

    /// Copy an AMD device buffer back to host RAM (`hipMemcpy`).
    pub fn download_bytes(&self, buf: &AmdDeviceBuffer) -> Result<Vec<u8>> {
        ensure!(
            buf.device_ordinal == self.device_ordinal,
            "AMD buffer belongs to device {}, expected {}",
            buf.device_ordinal,
            self.device_ordinal
        );
        self.bind_device()?;
        let mut out = vec![0u8; buf.byte_len];
        // SAFETY: `out` is sized to `buf.byte_len`.
        check_hip(
            unsafe {
                (self.driver.hip_memcpy)(
                    out.as_mut_ptr().cast(),
                    buf.ptr,
                    buf.byte_len,
                    HIP_MEMCPY_DEVICE_TO_HOST,
                )
            },
            "hipMemcpy(DtoH)",
        )?;
        Ok(out)
    }

    /// Register a host memory range for zero-copy GPU access via
    /// `hipHostRegister(..., hipHostRegisterMapped)` + `hipHostGetDevicePointer`
    /// (designed for AMD Strix Halo `gfx1151` unified-memory APUs).
    ///
    /// # Safety
    /// The caller must guarantee that `host_ptr..host_ptr+len` remains valid,
    /// pinned, and unfreed for the entire lifetime of the returned
    /// [`AmdUmaMapping`].
    pub unsafe fn register_uma_host_region(
        &self,
        host_ptr: *mut u8,
        len: usize,
    ) -> Result<AmdUmaMapping> {
        ensure!(
            self.info.can_map_host_memory,
            "device {} ({}) does not advertise host-mapped UMA support",
            self.info.name,
            self.info.gcn_arch_name
        );
        ensure!(
            !host_ptr.is_null() && len > 0,
            "register_uma_host_region requires non-null host_ptr and len > 0"
        );
        self.bind_device()?;
        check_hip(
            (self.driver.hip_host_register)(host_ptr.cast(), len, HIP_HOST_REGISTER_MAPPED),
            "hipHostRegister",
        )?;
        let mut dev_ptr: HipDevicePtr = ptr::null_mut();
        if let Err(err) = check_hip(
            (self.driver.hip_host_get_device_pointer)(&mut dev_ptr, host_ptr.cast(), 0),
            "hipHostGetDevicePointer",
        ) {
            let _ = (self.driver.hip_host_unregister)(host_ptr.cast());
            return Err(err);
        }
        Ok(AmdUmaMapping {
            host_ptr: host_ptr.cast(),
            device_ptr: dev_ptr,
            byte_len: len,
            device_ordinal: self.device_ordinal,
            driver: Arc::clone(&self.driver),
        })
    }

    fn alloc_uninit(&self, byte_len: usize) -> Result<AmdDeviceBuffer> {
        ensure!(byte_len > 0, "HIP allocation byte_len must be > 0");
        self.bind_device()?;
        let mut ptr: HipDevicePtr = ptr::null_mut();
        // SAFETY: Valid HIP device bound via `self.bind_device()`.
        check_hip(
            unsafe { (self.driver.hip_malloc)(&mut ptr, byte_len) },
            "hipMalloc",
        )?;
        Ok(AmdDeviceBuffer {
            ptr,
            byte_len,
            device_ordinal: self.device_ordinal,
            driver: Arc::clone(&self.driver),
        })
    }

    fn alloc_zeroed(&self, byte_len: usize) -> Result<AmdDeviceBuffer> {
        let buf = self.alloc_uninit(byte_len)?;
        // SAFETY: `buf.ptr` is a valid device allocation of `byte_len` bytes on `self.device_ordinal`.
        check_hip(
            unsafe { (self.driver.hip_memset)(buf.ptr, 0, byte_len) },
            "hipMemset",
        )?;
        Ok(buf)
    }

    fn kernel_fn(&self, name: &str) -> Result<HipFunction> {
        self.functions.get(name).copied().ok_or_else(|| {
            anyhow!(
                "AMD HIP kernel `{name}` is not present in loaded {:?} HSACO module",
                self.compile_path
            )
        })
    }

    fn single_kernel_name_for_qtype(qtype: GgmlType) -> Option<&'static str> {
        match qtype {
            GgmlType::F32 => Some("selfware_matvec_f32"),
            GgmlType::F16 => Some("selfware_matvec_f16"),
            GgmlType::Bf16 => Some("selfware_matvec_bf16"),
            GgmlType::Q8_0 => Some("selfware_matvec_q8_0"),
            GgmlType::Q4_0 => Some("selfware_matvec_q4_0"),
            GgmlType::Q4_1 => Some("selfware_matvec_q4_1"),
            GgmlType::Q5_0 => Some("selfware_matvec_q5_0"),
            GgmlType::Q5_1 => Some("selfware_matvec_q5_1"),
            GgmlType::Q2K => Some("selfware_matvec_q2_k"),
            GgmlType::Q3K => Some("selfware_matvec_q3_k"),
            GgmlType::Q4K => Some("selfware_matvec_q4_k"),
            GgmlType::Q5K => Some("selfware_matvec_q5_k"),
            GgmlType::Q6K => Some("selfware_matvec_q6_k"),
            GgmlType::Iq4Nl => Some("selfware_matvec_iq4_nl"),
            GgmlType::Iq4Xs => Some("selfware_matvec_iq4_xs"),
            GgmlType::Q2_0 => Some("selfware_matvec_q2_0"),
            GgmlType::Ptq1_0 => Some("selfware_matvec_ptq1_0"),
            _ => None,
        }
    }

    /// Canonical fused multi-token HIP GEMM kernel mapping for the 12 core GGML formats.
    pub fn mt_kernel_name_for_qtype(qtype: GgmlType) -> Option<&'static str> {
        match qtype {
            GgmlType::F32 => Some("selfware_matvec_mt_f32"),
            GgmlType::F16 => Some("selfware_matvec_mt_f16"),
            GgmlType::Bf16 => Some("selfware_matvec_mt_bf16"),
            GgmlType::Q8_0 => Some("selfware_matvec_mt_q8_0"),
            GgmlType::Q4_0 => Some("selfware_matvec_mt_q4_0"),
            GgmlType::Q4K => Some("selfware_matvec_mt_q4_k"),
            GgmlType::Q5K => Some("selfware_matvec_mt_q5_k"),
            GgmlType::Q6K => Some("selfware_matvec_mt_q6_k"),
            GgmlType::Iq4Nl => Some("selfware_matvec_mt_iq4_nl"),
            GgmlType::Iq4Xs => Some("selfware_matvec_mt_iq4_xs"),
            GgmlType::Q2_0 => Some("selfware_matvec_mt_q2_0"),
            GgmlType::Ptq1_0 => Some("selfware_matvec_mt_ptq1_0"),
            _ => None,
        }
    }

    fn launch_async_on_stream(
        &self,
        stream: HipStream,
        func: HipFunction,
        grid: [u32; 3],
        block: [u32; 3],
        lds_bytes: u32,
        params: &mut [*mut c_void],
    ) -> Result<()> {
        // SAFETY: Caller holds `self.stream` mutex, bound device, and passes valid ABI params.
        check_hip(
            unsafe {
                (self.driver.hip_module_launch_kernel)(
                    func,
                    grid[0],
                    grid[1],
                    grid[2],
                    block[0],
                    block[1],
                    block[2],
                    lds_bytes,
                    stream,
                    params.as_mut_ptr(),
                    ptr::null_mut(),
                )
            },
            "hipModuleLaunchKernel",
        )
    }

    fn launch_and_sync(
        &self,
        func: HipFunction,
        grid: [u32; 3],
        block: [u32; 3],
        lds_bytes: u32,
        params: &mut [*mut c_void],
    ) -> Result<()> {
        let stream_guard = self
            .stream
            .lock()
            .map_err(|_| anyhow!("AMD HIP stream mutex poisoned"))?;
        let stream = *stream_guard;
        self.bind_device()?;
        self.launch_async_on_stream(stream, func, grid, block, lds_bytes, params)?;
        // SAFETY: Synchronizes active stream before returning host results.
        check_hip(
            unsafe { (self.driver.hip_stream_synchronize)(stream) },
            "hipStreamSynchronize",
        )
    }

    unsafe fn validate_device_ptr_geometry(
        &self,
        qtype: GgmlType,
        weights_dev_ptr: *const c_void,
        weights_total_bytes: usize,
        byte_offset: usize,
        out_rows: usize,
        in_cols: usize,
    ) -> Result<(AmdDispatchGeometry, usize, usize, u32)> {
        ensure!(
            !weights_dev_ptr.is_null(),
            "AMD matvec_quant_device_ptr received null device weight pointer"
        );
        ensure!(
            out_rows > 0 && in_cols > 0,
            "matvec_quant requires non-zero shape (got {out_rows}x{in_cols})"
        );
        let geom = self
            .info
            .arch
            .try_dispatch_geometry(out_rows, self.info.max_grid_dim_x)?;

        let (block_elems, block_bytes) = qtype
            .block_geometry()
            .ok_or_else(|| anyhow!("unsupported GGML type {:?}", qtype))?;
        let qk = block_elems as usize;
        ensure!(
            in_cols.is_multiple_of(qk),
            "in_cols={in_cols} must be divisible by {} block size {qk}",
            qtype.name()
        );
        let blocks_per_row = in_cols / qk;
        let expected_bytes = out_rows
            .checked_mul(blocks_per_row)
            .and_then(|n| n.checked_mul(block_bytes as usize))
            .ok_or_else(|| anyhow!("weight byte size overflow"))?;
        let end_offset = byte_offset
            .checked_add(expected_bytes)
            .ok_or_else(|| anyhow!("AMD weight byte_offset + expected_bytes overflow"))?;
        ensure!(
            end_offset <= weights_total_bytes,
            "AMD weight buffer range {}..{} exceeds total {} bytes for {}",
            byte_offset,
            end_offset,
            weights_total_bytes,
            qtype.name()
        );

        let base_addr = weights_dev_ptr as usize;
        let offset_addr = base_addr
            .checked_add(byte_offset)
            .ok_or_else(|| anyhow!("AMD weight device pointer address overflow"))?;
        let required_align = match qtype {
            GgmlType::F32 => 4usize,
            GgmlType::F16 | GgmlType::Bf16 => 2usize,
            _ => 1usize,
        };
        ensure!(
            offset_addr.is_multiple_of(required_align),
            "AMD weight device pointer {offset_addr:#x} (byte_offset={byte_offset}) is not {required_align}-byte aligned for {}",
            qtype.name()
        );

        let in_cols_u32 = u32::try_from(in_cols)
            .map_err(|_| anyhow!("in_cols={in_cols} exceeds u32::MAX for HIP kernel"))?;
        let blocks_u32 = u32::try_from(blocks_per_row).map_err(|_| {
            anyhow!("blocks_per_row={blocks_per_row} exceeds u32::MAX for HIP kernel")
        })?;
        let count_arg = match qtype {
            GgmlType::F32 | GgmlType::F16 | GgmlType::Bf16 => in_cols_u32,
            _ => blocks_u32,
        };
        Ok((geom, offset_addr, blocks_per_row, count_arg))
    }

    /// Execute a quantized matrix-vector multiply `y = W * x` on the AMD GPU
    /// from an arbitrary raw GPU device pointer (discrete VRAM or Strix Halo
    /// UMA zero-copy mapping) at `byte_offset`, reusing persistent `AmdScratch`.
    ///
    /// # Safety
    /// The caller must guarantee that `weights_dev_ptr` is a valid device-accessible
    /// pointer on `self`'s HIP device (`self.device_ordinal`) spanning at least
    /// `weights_total_bytes` bytes of readable weight memory that remains live and
    /// unmutated for the full duration of this call.
    #[allow(clippy::too_many_arguments)]
    pub unsafe fn matvec_quant_device_ptr(
        &self,
        qtype: GgmlType,
        weights_dev_ptr: *const c_void,
        weights_total_bytes: usize,
        byte_offset: usize,
        x: &[f32],
        out_rows: usize,
        in_cols: usize,
    ) -> Result<Vec<f32>> {
        ensure!(
            x.len() == in_cols,
            "activation vector length {} does not match in_cols={in_cols}",
            x.len()
        );
        let (geom, offset_addr, blocks_per_row, count_arg) = self.validate_device_ptr_geometry(
            qtype,
            weights_dev_ptr,
            weights_total_bytes,
            byte_offset,
            out_rows,
            in_cols,
        )?;
        let kernel_name = Self::single_kernel_name_for_qtype(qtype).ok_or_else(|| {
            anyhow!(
                "AMD direct matvec kernel for {} requires lattice codebook upload or CPU fallback",
                qtype.name()
            )
        })?;
        let func = self.kernel_fn(kernel_name)?;
        let uses_q8_act = matches!(qtype, GgmlType::Q8_0 | GgmlType::Q4_0);
        let x_bytes = if uses_q8_act {
            blocks_per_row
                .checked_mul(34)
                .ok_or_else(|| anyhow!("AMD Q8_0 activation byte size overflow"))?
        } else {
            in_cols
                .checked_mul(std::mem::size_of::<f32>())
                .ok_or_else(|| anyhow!("AMD F32 activation byte size overflow"))?
        };
        let out_bytes = out_rows
            .checked_mul(std::mem::size_of::<f32>())
            .ok_or_else(|| {
                anyhow!("AMD output buffer byte size overflow for out_rows={out_rows}")
            })?;

        let mut sc = self.scratch.lock().unwrap_or_else(|e| e.into_inner());
        let stream_guard = self
            .stream
            .lock()
            .map_err(|_| anyhow!("AMD HIP stream mutex poisoned"))?;
        let stream = *stream_guard;
        self.bind_device()?;

        if sc.x_scratch.as_ref().is_none_or(|b| b.byte_len() < x_bytes) {
            sc.x_scratch = None;
            sc.x_scratch = Some(self.alloc_uninit(x_bytes.max(4096))?);
        }
        let p_x = sc.x_scratch.as_ref().expect("allocated above").device_ptr();

        if uses_q8_act {
            sc.host_q8_scratch.clear();
            quantize_f32_to_q8_0_append(x, &mut sc.host_q8_scratch);
            check_hip(
                (self.driver.hip_memcpy)(
                    p_x,
                    sc.host_q8_scratch.as_ptr().cast(),
                    x_bytes,
                    HIP_MEMCPY_HOST_TO_DEVICE,
                ),
                "hipMemcpy(HtoD x_q8)",
            )?;
        } else if cfg!(target_endian = "little") {
            check_hip(
                (self.driver.hip_memcpy)(
                    p_x,
                    x.as_ptr().cast(),
                    x_bytes,
                    HIP_MEMCPY_HOST_TO_DEVICE,
                ),
                "hipMemcpy(HtoD x_f32)",
            )?;
        } else {
            sc.host_f32_scratch.clear();
            sc.host_f32_scratch.reserve(x_bytes);
            for &v in x {
                sc.host_f32_scratch.extend_from_slice(&v.to_le_bytes());
            }
            check_hip(
                (self.driver.hip_memcpy)(
                    p_x,
                    sc.host_f32_scratch.as_ptr().cast(),
                    x_bytes,
                    HIP_MEMCPY_HOST_TO_DEVICE,
                ),
                "hipMemcpy(HtoD x_f32_be)",
            )?;
        }

        if sc
            .out_scratch
            .as_ref()
            .is_none_or(|b| b.byte_len() < out_bytes)
        {
            sc.out_scratch = None;
            sc.out_scratch = Some(self.alloc_uninit(out_bytes.max(4096))?);
        }
        let p_out = sc
            .out_scratch
            .as_ref()
            .expect("allocated above")
            .device_ptr();

        let mut p_w: HipDevicePtr = offset_addr as HipDevicePtr;
        let mut p_x_arg = p_x;
        let mut p_out_arg = p_out;
        let mut p_rows = geom.grid_dim[0];
        let mut p_count = count_arg;

        let mut params: [*mut c_void; 5] = [
            (&mut p_w as *mut HipDevicePtr).cast(),
            (&mut p_x_arg as *mut HipDevicePtr).cast(),
            (&mut p_out_arg as *mut HipDevicePtr).cast(),
            (&mut p_rows as *mut u32).cast(),
            (&mut p_count as *mut u32).cast(),
        ];
        self.launch_async_on_stream(
            stream,
            func,
            geom.grid_dim,
            geom.block_dim,
            geom.lds_bytes,
            &mut params,
        )?;
        check_hip(
            (self.driver.hip_stream_synchronize)(stream),
            "hipStreamSynchronize",
        )?;

        let mut out = vec![0.0f32; out_rows];
        if cfg!(target_endian = "little") {
            check_hip(
                (self.driver.hip_memcpy)(
                    out.as_mut_ptr().cast(),
                    p_out,
                    out_bytes,
                    HIP_MEMCPY_DEVICE_TO_HOST,
                ),
                "hipMemcpy(DtoH out)",
            )?;
        } else {
            sc.host_f32_scratch.resize(out_bytes, 0);
            check_hip(
                (self.driver.hip_memcpy)(
                    sc.host_f32_scratch.as_mut_ptr().cast(),
                    p_out,
                    out_bytes,
                    HIP_MEMCPY_DEVICE_TO_HOST,
                ),
                "hipMemcpy(DtoH out_be)",
            )?;
            for (dst, &chunk) in out
                .iter_mut()
                .zip(sc.host_f32_scratch.as_chunks::<4>().0.iter())
            {
                *dst = f32::from_le_bytes(chunk);
            }
        }
        Ok(out)
    }

    /// Execute a quantized matrix-vector multiply `y = W * x` on the AMD GPU
    /// from an [`AmdDeviceBuffer`] at `byte_offset`.
    pub fn matvec_quant_at_offset(
        &self,
        qtype: GgmlType,
        weights: &AmdDeviceBuffer,
        byte_offset: usize,
        x: &[f32],
        out_rows: usize,
        in_cols: usize,
    ) -> Result<Vec<f32>> {
        ensure!(
            weights.device_ordinal == self.device_ordinal,
            "AMD weight buffer belongs to device {}, expected {}",
            weights.device_ordinal,
            self.device_ordinal
        );
        // SAFETY: `weights` is an owned, live `AmdDeviceBuffer` allocated on
        // `self.device_ordinal` with exact length `weights.byte_len()`.
        unsafe {
            self.matvec_quant_device_ptr(
                qtype,
                weights.device_ptr().cast_const(),
                weights.byte_len(),
                byte_offset,
                x,
                out_rows,
                in_cols,
            )
        }
    }

    /// Execute a quantized matrix-vector multiply `y = W * x` on an AMD
    /// unified-memory APU directly over a zero-copy [`AmdUmaMapping`] at
    /// `byte_offset`.
    pub fn matvec_quant_uma_at_offset(
        &self,
        qtype: GgmlType,
        weights: &AmdUmaMapping,
        byte_offset: usize,
        x: &[f32],
        out_rows: usize,
        in_cols: usize,
    ) -> Result<Vec<f32>> {
        ensure!(
            weights.device_ordinal == self.device_ordinal,
            "AMD UMA mapping belongs to device {}, expected {}",
            weights.device_ordinal,
            self.device_ordinal
        );
        // SAFETY: `weights` is a live `AmdUmaMapping` registered on
        // `self.device_ordinal` with exact mapped length `weights.byte_len()`.
        unsafe {
            self.matvec_quant_device_ptr(
                qtype,
                weights.device_ptr().cast_const(),
                weights.byte_len(),
                byte_offset,
                x,
                out_rows,
                in_cols,
            )
        }
    }

    /// Execute a quantized matrix-vector multiply `y = W * x` on the AMD GPU
    /// using Wave32 (RDNA) or Wave64 (CDNA) dispatch geometry.
    pub fn matvec_quant(
        &self,
        qtype: GgmlType,
        weights: &AmdDeviceBuffer,
        x: &[f32],
        out_rows: usize,
        in_cols: usize,
    ) -> Result<Vec<f32>> {
        self.matvec_quant_at_offset(qtype, weights, 0, x, out_rows, in_cols)
    }

    /// Execute a batched multi-token quantized GEMM `out[t] = W * x[t]` for
    /// `t in 0..batch_size` on the AMD GPU over an arbitrary raw GPU device
    /// pointer (`x` is `[batch_size, in_cols]`, `out` is `[batch_size, out_rows]`).
    ///
    /// # Safety
    /// Same pointer lifetime and bounds requirements as [`Self::matvec_quant_device_ptr`].
    #[allow(clippy::too_many_arguments)]
    pub unsafe fn matvec_quant_multi_token_device_ptr(
        &self,
        qtype: GgmlType,
        weights_dev_ptr: *const c_void,
        weights_total_bytes: usize,
        byte_offset: usize,
        out_rows: usize,
        in_cols: usize,
        batch_size: usize,
        x: &[f32],
        out: &mut [f32],
    ) -> Result<()> {
        ensure!(
            batch_size > 0,
            "matvec_quant_multi_token requires batch_size > 0"
        );
        let expected_x = batch_size
            .checked_mul(in_cols)
            .ok_or_else(|| anyhow!("AMD multi-token x length overflow"))?;
        let expected_out = batch_size
            .checked_mul(out_rows)
            .ok_or_else(|| anyhow!("AMD multi-token out length overflow"))?;
        ensure!(
            x.len() == expected_x,
            "AMD batched x length {} != batch_size({batch_size}) * in_cols({in_cols})",
            x.len()
        );
        ensure!(
            out.len() == expected_out,
            "AMD batched out length {} != batch_size({batch_size}) * out_rows({out_rows})",
            out.len()
        );
        if batch_size == 1 {
            let res = self.matvec_quant_device_ptr(
                qtype,
                weights_dev_ptr,
                weights_total_bytes,
                byte_offset,
                x,
                out_rows,
                in_cols,
            )?;
            out.copy_from_slice(&res);
            return Ok(());
        }

        let (geom, offset_addr, blocks_per_row, count_arg) = self.validate_device_ptr_geometry(
            qtype,
            weights_dev_ptr,
            weights_total_bytes,
            byte_offset,
            out_rows,
            in_cols,
        )?;
        let single_name = Self::single_kernel_name_for_qtype(qtype).ok_or_else(|| {
            anyhow!(
                "AMD direct matvec kernel for {} requires lattice codebook upload or CPU fallback",
                qtype.name()
            )
        })?;
        let batch_u32 = u32::try_from(batch_size)
            .map_err(|_| anyhow!("batch_size={batch_size} exceeds u32::MAX"))?;
        let in_cols_u32 =
            u32::try_from(in_cols).map_err(|_| anyhow!("in_cols={in_cols} exceeds u32::MAX"))?;

        let uses_q8_act = matches!(qtype, GgmlType::Q8_0 | GgmlType::Q4_0);
        let x_stride_bytes = if uses_q8_act {
            blocks_per_row
                .checked_mul(34)
                .ok_or_else(|| anyhow!("AMD Q8_0 activation stride overflow"))?
        } else {
            in_cols
                .checked_mul(std::mem::size_of::<f32>())
                .ok_or_else(|| anyhow!("AMD F32 activation stride overflow"))?
        };
        let total_x_bytes = batch_size
            .checked_mul(x_stride_bytes)
            .ok_or_else(|| anyhow!("AMD multi-token x_scratch byte overflow"))?;
        let out_stride_bytes = out_rows
            .checked_mul(std::mem::size_of::<f32>())
            .ok_or_else(|| anyhow!("AMD output stride overflow"))?;
        let total_out_bytes = batch_size
            .checked_mul(out_stride_bytes)
            .ok_or_else(|| anyhow!("AMD multi-token out_scratch byte overflow"))?;

        let batch_tiles = batch_size.div_ceil(8);
        let mt_func = if batch_tiles <= 65_535 {
            Self::mt_kernel_name_for_qtype(qtype).and_then(|name| self.functions.get(name).copied())
        } else {
            None
        };

        let mut sc = self.scratch.lock().unwrap_or_else(|e| e.into_inner());
        let stream_guard = self
            .stream
            .lock()
            .map_err(|_| anyhow!("AMD HIP stream mutex poisoned"))?;
        let stream = *stream_guard;
        self.bind_device()?;

        if sc
            .x_scratch
            .as_ref()
            .is_none_or(|b| b.byte_len() < total_x_bytes)
        {
            sc.x_scratch = None;
            sc.x_scratch = Some(self.alloc_uninit(total_x_bytes.max(4096))?);
        }
        let p_x_base = sc.x_scratch.as_ref().expect("allocated above").device_ptr();

        if uses_q8_act {
            sc.host_q8_scratch.clear();
            sc.host_q8_scratch.reserve(total_x_bytes);
            for tok in x.chunks_exact(in_cols) {
                quantize_f32_to_q8_0_append(tok, &mut sc.host_q8_scratch);
            }
            check_hip(
                (self.driver.hip_memcpy)(
                    p_x_base,
                    sc.host_q8_scratch.as_ptr().cast(),
                    total_x_bytes,
                    HIP_MEMCPY_HOST_TO_DEVICE,
                ),
                "hipMemcpy(HtoD mt_x_q8)",
            )?;
        } else if cfg!(target_endian = "little") {
            check_hip(
                (self.driver.hip_memcpy)(
                    p_x_base,
                    x.as_ptr().cast(),
                    total_x_bytes,
                    HIP_MEMCPY_HOST_TO_DEVICE,
                ),
                "hipMemcpy(HtoD mt_x_f32)",
            )?;
        } else {
            sc.host_f32_scratch.clear();
            sc.host_f32_scratch.reserve(total_x_bytes);
            for &v in x {
                sc.host_f32_scratch.extend_from_slice(&v.to_le_bytes());
            }
            check_hip(
                (self.driver.hip_memcpy)(
                    p_x_base,
                    sc.host_f32_scratch.as_ptr().cast(),
                    total_x_bytes,
                    HIP_MEMCPY_HOST_TO_DEVICE,
                ),
                "hipMemcpy(HtoD mt_x_f32_be)",
            )?;
        }

        if sc
            .out_scratch
            .as_ref()
            .is_none_or(|b| b.byte_len() < total_out_bytes)
        {
            sc.out_scratch = None;
            sc.out_scratch = Some(self.alloc_uninit(total_out_bytes.max(4096))?);
        }
        let p_out_base = sc
            .out_scratch
            .as_ref()
            .expect("allocated above")
            .device_ptr();

        if let Some(func) = mt_func {
            let x_stride_arg = if uses_q8_act {
                u32::try_from(x_stride_bytes)
                    .map_err(|_| anyhow!("x_stride_bytes={x_stride_bytes} exceeds u32::MAX"))?
            } else {
                in_cols_u32
            };
            let mut p_w: HipDevicePtr = offset_addr as HipDevicePtr;
            let mut p_x = p_x_base;
            let mut p_out = p_out_base;
            let mut p_rows = geom.grid_dim[0];
            let mut p_count = count_arg;
            let mut p_batch = batch_u32;
            let mut p_x_stride = x_stride_arg;
            let mut p_out_stride = geom.grid_dim[0];
            let mut params: [*mut c_void; 8] = [
                (&mut p_w as *mut HipDevicePtr).cast(),
                (&mut p_x as *mut HipDevicePtr).cast(),
                (&mut p_out as *mut HipDevicePtr).cast(),
                (&mut p_rows as *mut u32).cast(),
                (&mut p_count as *mut u32).cast(),
                (&mut p_batch as *mut u32).cast(),
                (&mut p_x_stride as *mut u32).cast(),
                (&mut p_out_stride as *mut u32).cast(),
            ];
            self.launch_async_on_stream(
                stream,
                func,
                [geom.grid_dim[0], batch_tiles as u32, 1],
                geom.block_dim,
                geom.lds_bytes,
                &mut params,
            )?;
        } else {
            let func = self.kernel_fn(single_name)?;
            for t in 0..batch_size {
                let mut p_w: HipDevicePtr = offset_addr as HipDevicePtr;
                let mut p_x = (p_x_base as usize + t * x_stride_bytes) as HipDevicePtr;
                let mut p_out = (p_out_base as usize + t * out_stride_bytes) as HipDevicePtr;
                let mut p_rows = geom.grid_dim[0];
                let mut p_count = count_arg;
                let mut params: [*mut c_void; 5] = [
                    (&mut p_w as *mut HipDevicePtr).cast(),
                    (&mut p_x as *mut HipDevicePtr).cast(),
                    (&mut p_out as *mut HipDevicePtr).cast(),
                    (&mut p_rows as *mut u32).cast(),
                    (&mut p_count as *mut u32).cast(),
                ];
                self.launch_async_on_stream(
                    stream,
                    func,
                    geom.grid_dim,
                    geom.block_dim,
                    geom.lds_bytes,
                    &mut params,
                )?;
            }
        }
        check_hip(
            (self.driver.hip_stream_synchronize)(stream),
            "hipStreamSynchronize",
        )?;

        if cfg!(target_endian = "little") {
            check_hip(
                (self.driver.hip_memcpy)(
                    out.as_mut_ptr().cast(),
                    p_out_base,
                    total_out_bytes,
                    HIP_MEMCPY_DEVICE_TO_HOST,
                ),
                "hipMemcpy(DtoH mt_out)",
            )?;
        } else {
            sc.host_f32_scratch.resize(total_out_bytes, 0);
            check_hip(
                (self.driver.hip_memcpy)(
                    sc.host_f32_scratch.as_mut_ptr().cast(),
                    p_out_base,
                    total_out_bytes,
                    HIP_MEMCPY_DEVICE_TO_HOST,
                ),
                "hipMemcpy(DtoH mt_out_be)",
            )?;
            for (dst, &chunk) in out
                .iter_mut()
                .zip(sc.host_f32_scratch.as_chunks::<4>().0.iter())
            {
                *dst = f32::from_le_bytes(chunk);
            }
        }
        Ok(())
    }

    /// Execute a batched multi-token quantized GEMM on the AMD GPU from an
    /// [`AmdDeviceBuffer`] at `byte_offset`.
    #[allow(clippy::too_many_arguments)]
    pub fn matvec_quant_multi_token_at_offset(
        &self,
        qtype: GgmlType,
        weights: &AmdDeviceBuffer,
        byte_offset: usize,
        out_rows: usize,
        in_cols: usize,
        batch_size: usize,
        x: &[f32],
        out: &mut [f32],
    ) -> Result<()> {
        ensure!(
            weights.device_ordinal == self.device_ordinal,
            "AMD weight buffer belongs to device {}, expected {}",
            weights.device_ordinal,
            self.device_ordinal
        );
        // SAFETY: `weights` is an owned, live `AmdDeviceBuffer` on `self.device_ordinal`.
        unsafe {
            self.matvec_quant_multi_token_device_ptr(
                qtype,
                weights.device_ptr().cast_const(),
                weights.byte_len(),
                byte_offset,
                out_rows,
                in_cols,
                batch_size,
                x,
                out,
            )
        }
    }

    /// Execute a batched multi-token quantized GEMM on an AMD unified-memory APU
    /// directly over a zero-copy [`AmdUmaMapping`] at `byte_offset`.
    #[allow(clippy::too_many_arguments)]
    pub fn matvec_quant_multi_token_uma_at_offset(
        &self,
        qtype: GgmlType,
        weights: &AmdUmaMapping,
        byte_offset: usize,
        out_rows: usize,
        in_cols: usize,
        batch_size: usize,
        x: &[f32],
        out: &mut [f32],
    ) -> Result<()> {
        ensure!(
            weights.device_ordinal == self.device_ordinal,
            "AMD UMA mapping belongs to device {}, expected {}",
            weights.device_ordinal,
            self.device_ordinal
        );
        // SAFETY: `weights` is a live `AmdUmaMapping` on `self.device_ordinal`.
        unsafe {
            self.matvec_quant_multi_token_device_ptr(
                qtype,
                weights.device_ptr().cast_const(),
                weights.byte_len(),
                byte_offset,
                out_rows,
                in_cols,
                batch_size,
                x,
                out,
            )
        }
    }

    /// Execute a batch of independent quantized matvec jobs asynchronously on
    /// `self.stream` with single HtoD staging upload (deduplicating shared `x`
    /// slices), single stream sync, and single DtoH download.
    ///
    /// # Safety
    /// Every job's `weights_dev_ptr` must be a valid device-accessible pointer on
    /// `self.device_ordinal` spanning at least `weights_total_bytes` bytes.
    pub unsafe fn matvec_quant_batch_device_ptrs(
        &self,
        jobs: &mut [AmdMatvecJob<'_>],
    ) -> Result<()> {
        if jobs.is_empty() {
            return Ok(());
        }
        if jobs.len() == 1 {
            let job = &mut jobs[0];
            let res = self.matvec_quant_device_ptr(
                job.qtype,
                job.weights_dev_ptr,
                job.weights_total_bytes,
                job.byte_offset,
                job.x,
                job.out_rows,
                job.in_cols,
            )?;
            job.out.copy_from_slice(&res);
            return Ok(());
        }

        struct PreparedJob {
            geom: AmdDispatchGeometry,
            offset_addr: usize,
            count_arg: u32,
            func: HipFunction,
            x_byte_off: usize,
            out_byte_off: usize,
            out_bytes: usize,
        }

        let mut sc = self.scratch.lock().unwrap_or_else(|e| e.into_inner());
        let stream_guard = self
            .stream
            .lock()
            .map_err(|_| anyhow!("AMD HIP stream mutex poisoned"))?;
        let stream = *stream_guard;
        self.bind_device()?;

        sc.host_q8_scratch.clear();
        let mut x_cache: Vec<(usize, usize, bool, usize)> = Vec::new();
        let mut prepared = Vec::with_capacity(jobs.len());
        let mut total_out_bytes = 0usize;

        for job in jobs.iter() {
            ensure!(
                job.x.len() == job.in_cols,
                "activation vector length {} does not match in_cols={}",
                job.x.len(),
                job.in_cols
            );
            ensure!(
                job.out.len() == job.out_rows,
                "output slice length {} does not match out_rows={}",
                job.out.len(),
                job.out_rows
            );
            let (geom, offset_addr, _blocks_per_row, count_arg) = self
                .validate_device_ptr_geometry(
                    job.qtype,
                    job.weights_dev_ptr,
                    job.weights_total_bytes,
                    job.byte_offset,
                    job.out_rows,
                    job.in_cols,
                )?;
            let kernel_name = Self::single_kernel_name_for_qtype(job.qtype).ok_or_else(|| {
                anyhow!(
                    "AMD direct matvec kernel for {} requires lattice codebook upload or CPU fallback",
                    job.qtype.name()
                )
            })?;
            let func = self.kernel_fn(kernel_name)?;
            let uses_q8_act = matches!(job.qtype, GgmlType::Q8_0 | GgmlType::Q4_0);
            let x_key = (job.x.as_ptr() as usize, job.x.len(), uses_q8_act);
            let x_byte_off = if let Some(&(_, _, _, off)) =
                x_cache.iter().find(|&&(p, l, q, _)| (p, l, q) == x_key)
            {
                off
            } else {
                let aligned = sc.host_q8_scratch.len().div_ceil(16) * 16;
                sc.host_q8_scratch.resize(aligned, 0);
                if uses_q8_act {
                    quantize_f32_to_q8_0_append(job.x, &mut sc.host_q8_scratch);
                } else {
                    for &v in job.x {
                        sc.host_q8_scratch.extend_from_slice(&v.to_le_bytes());
                    }
                }
                x_cache.push((x_key.0, x_key.1, x_key.2, aligned));
                aligned
            };

            let out_bytes = job
                .out_rows
                .checked_mul(std::mem::size_of::<f32>())
                .ok_or_else(|| anyhow!("AMD batch output byte size overflow"))?;
            let out_byte_off = total_out_bytes;
            total_out_bytes = total_out_bytes
                .checked_add(out_bytes)
                .ok_or_else(|| anyhow!("AMD batch total output byte size overflow"))?;

            prepared.push(PreparedJob {
                geom,
                offset_addr,
                count_arg,
                func,
                x_byte_off,
                out_byte_off,
                out_bytes,
            });
        }

        let total_x_bytes = sc.host_q8_scratch.len();
        if sc
            .x_scratch
            .as_ref()
            .is_none_or(|b| b.byte_len() < total_x_bytes)
        {
            sc.x_scratch = None;
            sc.x_scratch = Some(self.alloc_uninit(total_x_bytes.max(4096))?);
        }
        let p_x_base = sc.x_scratch.as_ref().expect("allocated above").device_ptr();
        check_hip(
            (self.driver.hip_memcpy)(
                p_x_base,
                sc.host_q8_scratch.as_ptr().cast(),
                total_x_bytes,
                HIP_MEMCPY_HOST_TO_DEVICE,
            ),
            "hipMemcpy(HtoD batch_x)",
        )?;

        if sc
            .out_scratch
            .as_ref()
            .is_none_or(|b| b.byte_len() < total_out_bytes)
        {
            sc.out_scratch = None;
            sc.out_scratch = Some(self.alloc_uninit(total_out_bytes.max(4096))?);
        }
        let p_out_base = sc
            .out_scratch
            .as_ref()
            .expect("allocated above")
            .device_ptr();

        for p in &prepared {
            let mut p_w: HipDevicePtr = p.offset_addr as HipDevicePtr;
            let mut p_x = (p_x_base as usize + p.x_byte_off) as HipDevicePtr;
            let mut p_out = (p_out_base as usize + p.out_byte_off) as HipDevicePtr;
            let mut p_rows = p.geom.grid_dim[0];
            let mut p_count = p.count_arg;
            let mut params: [*mut c_void; 5] = [
                (&mut p_w as *mut HipDevicePtr).cast(),
                (&mut p_x as *mut HipDevicePtr).cast(),
                (&mut p_out as *mut HipDevicePtr).cast(),
                (&mut p_rows as *mut u32).cast(),
                (&mut p_count as *mut u32).cast(),
            ];
            self.launch_async_on_stream(
                stream,
                p.func,
                p.geom.grid_dim,
                p.geom.block_dim,
                p.geom.lds_bytes,
                &mut params,
            )?;
        }
        check_hip(
            (self.driver.hip_stream_synchronize)(stream),
            "hipStreamSynchronize",
        )?;

        sc.host_f32_scratch.resize(total_out_bytes, 0);
        check_hip(
            (self.driver.hip_memcpy)(
                sc.host_f32_scratch.as_mut_ptr().cast(),
                p_out_base,
                total_out_bytes,
                HIP_MEMCPY_DEVICE_TO_HOST,
            ),
            "hipMemcpy(DtoH batch_out)",
        )?;
        for (job, p) in jobs.iter_mut().zip(prepared.iter()) {
            let slice = &sc.host_f32_scratch[p.out_byte_off..p.out_byte_off + p.out_bytes];
            for (dst, &chunk) in job.out.iter_mut().zip(slice.as_chunks::<4>().0.iter()) {
                *dst = f32::from_le_bytes(chunk);
            }
        }
        Ok(())
    }

    /// Execute RMSNorm on the AMD GPU.
    pub fn rmsnorm(&self, x: &[f32], weight: &[f32], eps: f32) -> Result<Vec<f32>> {
        ensure!(
            !x.is_empty() && x.len() == weight.len(),
            "rmsnorm requires non-empty equal-length slices"
        );
        let dim_u32 = u32::try_from(x.len())
            .map_err(|_| anyhow!("rmsnorm dim={} exceeds u32::MAX", x.len()))?;
        let out_bytes = x
            .len()
            .checked_mul(std::mem::size_of::<f32>())
            .ok_or_else(|| anyhow!("rmsnorm output byte size overflow"))?;
        let func = self.kernel_fn("selfware_rmsnorm_f32")?;
        let x_buf = self.upload_f32(x)?;
        let w_buf = self.upload_f32(weight)?;
        let out_buf = self.alloc_zeroed(out_bytes)?;

        let mut p_x = x_buf.device_ptr();
        let mut p_w = w_buf.device_ptr();
        let mut p_out = out_buf.device_ptr();
        let mut p_dim = dim_u32;
        let mut p_eps = eps;

        let mut params: [*mut c_void; 5] = [
            (&mut p_x as *mut HipDevicePtr).cast(),
            (&mut p_w as *mut HipDevicePtr).cast(),
            (&mut p_out as *mut HipDevicePtr).cast(),
            (&mut p_dim as *mut u32).cast(),
            (&mut p_eps as *mut f32).cast(),
        ];
        // Launch strictly with validated `arch.wavefront_size()` (32 or 64).
        let wave = self.info.arch.wavefront_size();
        self.launch_and_sync(func, [1, 1, 1], [wave, 1, 1], 0, &mut params)?;
        self.download_f32(&out_buf)
    }

    /// Execute fused SwiGLU `out[i] = silu(gate[i]) * up[i]` on the AMD GPU.
    pub fn silu_mul(&self, gate: &[f32], up: &[f32]) -> Result<Vec<f32>> {
        self.run_elementwise_gate("selfware_silu_mul_f32", gate, up)
    }

    /// Execute fused GeGLU `out[i] = gelu_tanh(gate[i]) * up[i]` on the AMD GPU.
    pub fn geglu_mul(&self, gate: &[f32], up: &[f32]) -> Result<Vec<f32>> {
        self.run_elementwise_gate("selfware_geglu_mul_f32", gate, up)
    }

    fn run_elementwise_gate(
        &self,
        kernel_name: &str,
        gate: &[f32],
        up: &[f32],
    ) -> Result<Vec<f32>> {
        ensure!(
            !gate.is_empty() && gate.len() == up.len(),
            "{kernel_name} requires non-empty equal-length slices"
        );
        let dim_u32 = u32::try_from(gate.len())
            .map_err(|_| anyhow!("{kernel_name} dim={} exceeds u32::MAX", gate.len()))?;
        let threads = 256u32;
        let blocks = dim_u32.div_ceil(threads);
        ensure!(
            blocks <= self.info.max_grid_dim_x,
            "{kernel_name} grid blocks={blocks} exceeds AMD device max_grid_dim_x={}",
            self.info.max_grid_dim_x
        );
        let out_bytes = gate
            .len()
            .checked_mul(std::mem::size_of::<f32>())
            .ok_or_else(|| anyhow!("{kernel_name} output byte size overflow"))?;

        let func = self.kernel_fn(kernel_name)?;
        let g_buf = self.upload_f32(gate)?;
        let u_buf = self.upload_f32(up)?;
        let out_buf = self.alloc_zeroed(out_bytes)?;

        let mut p_g = g_buf.device_ptr();
        let mut p_u = u_buf.device_ptr();
        let mut p_out = out_buf.device_ptr();
        let mut p_dim = dim_u32;
        let mut p_block_size = threads;

        if self.compile_path == AmdCompilePath::HiprtcRuntimeJit {
            let mut params: [*mut c_void; 4] = [
                (&mut p_g as *mut HipDevicePtr).cast(),
                (&mut p_u as *mut HipDevicePtr).cast(),
                (&mut p_out as *mut HipDevicePtr).cast(),
                (&mut p_dim as *mut u32).cast(),
            ];
            self.launch_and_sync(func, [blocks, 1, 1], [threads, 1, 1], 0, &mut params)?;
        } else {
            let mut params: [*mut c_void; 5] = [
                (&mut p_g as *mut HipDevicePtr).cast(),
                (&mut p_u as *mut HipDevicePtr).cast(),
                (&mut p_out as *mut HipDevicePtr).cast(),
                (&mut p_dim as *mut u32).cast(),
                (&mut p_block_size as *mut u32).cast(),
            ];
            self.launch_and_sync(func, [blocks, 1, 1], [threads, 1, 1], 0, &mut params)?;
        }
        self.download_f32(&out_buf)
    }

    fn upload_f32(&self, values: &[f32]) -> Result<AmdDeviceBuffer> {
        let byte_len = values
            .len()
            .checked_mul(std::mem::size_of::<f32>())
            .ok_or_else(|| anyhow!("AMD upload_f32 byte size overflow"))?;
        let mut bytes = Vec::with_capacity(byte_len);
        for &v in values {
            bytes.extend_from_slice(&v.to_le_bytes());
        }
        self.upload_bytes(&bytes)
    }

    fn download_f32(&self, buf: &AmdDeviceBuffer) -> Result<Vec<f32>> {
        let bytes = self.download_bytes(buf)?;
        ensure!(
            bytes.len().is_multiple_of(4),
            "downloaded f32 buffer length {} not divisible by 4",
            bytes.len()
        );
        Ok(bytes
            .as_chunks::<4>()
            .0
            .iter()
            .map(|&c| f32::from_le_bytes(c))
            .collect())
    }
}

fn quantize_f32_to_q8_0_append(values: &[f32], out: &mut Vec<u8>) {
    let n_blocks = values.len() / 32;
    out.reserve(n_blocks * 34);
    for chunk in values.as_chunks::<32>().0 {
        let amax = chunk.iter().fold(0.0f32, |m, &v| m.max(v.abs()));
        let d = amax / 127.0;
        let inv_d = if d > 0.0 { 1.0 / d } else { 0.0 };
        out.extend_from_slice(&f32_to_f16_bits(d).to_le_bytes());
        for &v in chunk {
            let q = (v * inv_d).round().clamp(-127.0, 127.0) as i8;
            out.push(q as u8);
        }
    }
}

#[allow(dead_code)]
fn quantize_f32_to_q8_0_bytes(values: &[f32]) -> Vec<u8> {
    let mut out = Vec::with_capacity((values.len() / 32) * 34);
    quantize_f32_to_q8_0_append(values, &mut out);
    out
}

fn f32_to_f16_bits(val: f32) -> u16 {
    crate::engine::quant_kernels::f32_to_f16(val)
}

// ============================================================================
// Unit Tests
// ============================================================================

#[cfg(test)]
mod tests {
    use super::amdgcn_llvm_emitter::emit_amdgcn_llvm_ir;
    use super::mlir_emitter::{emit_mlir_module, validate_mlir};
    use super::*;

    #[test]
    fn amd_arch_capabilities_match_cdna_and_rdna_specs() {
        // CDNA2 & CDNA3: Wave64, MFMA, sdot4, discrete VRAM
        for cdna in [AmdGpuArch::Gfx90a, AmdGpuArch::Gfx942] {
            assert_eq!(cdna.wavefront_size(), 64);
            assert!(cdna.supports_mfma());
            assert!(!cdna.supports_wmma());
            assert!(cdna.supports_sdot4());
            assert!(!cdna.is_unified_memory_apu());
        }

        // RDNA2: Wave32, sdot4, no MFMA, no WMMA
        assert_eq!(AmdGpuArch::Gfx1030.wavefront_size(), 32);
        assert!(!AmdGpuArch::Gfx1030.supports_mfma());
        assert!(!AmdGpuArch::Gfx1030.supports_wmma());
        assert!(AmdGpuArch::Gfx1030.supports_sdot4());
        assert!(!AmdGpuArch::Gfx1030.is_unified_memory_apu());

        // RDNA3, RDNA3.5 Strix Halo, RDNA4: Wave32, WMMA, sdot4
        for rdna3plus in [
            AmdGpuArch::Gfx1100,
            AmdGpuArch::Gfx1151,
            AmdGpuArch::Gfx1200,
        ] {
            assert_eq!(rdna3plus.wavefront_size(), 32);
            assert!(!rdna3plus.supports_mfma());
            assert!(rdna3plus.supports_wmma());
            assert!(rdna3plus.supports_sdot4());
        }
        assert!(!AmdGpuArch::Gfx1100.is_unified_memory_apu());
        assert!(AmdGpuArch::Gfx1151.is_unified_memory_apu());
        assert!(!AmdGpuArch::Gfx1200.is_unified_memory_apu());

        // gcnArchName parsing with ROCm feature suffixes
        assert_eq!(
            AmdGpuArch::from_gcn_arch_name("gfx942:sramecc+:xnack-"),
            Some(AmdGpuArch::Gfx942)
        );
        assert_eq!(
            AmdGpuArch::from_gcn_arch_name("gfx1151"),
            Some(AmdGpuArch::Gfx1151)
        );
        assert_eq!(
            AmdGpuArch::from_gcn_arch_name("gfx1200:xnack-"),
            Some(AmdGpuArch::Gfx1200)
        );
        assert_eq!(AmdGpuArch::from_gcn_arch_name("sm_89"), None);
    }

    #[test]
    fn mlir_emitter_validates_for_all_six_amd_architectures() {
        for arch in AmdGpuArch::ALL {
            let mlir = emit_mlir_module(arch);
            let report = validate_mlir(&mlir).unwrap_or_else(|e| {
                panic!("MLIR validation failed for {}: {e}", arch.gcn_arch_name())
            });
            assert_eq!(report.target_chip, arch.gcn_arch_name());
            assert_eq!(report.subgroup_reduce_count, 7);
            assert_eq!(report.sdot4_count, 5);
            assert!(report.scf_for_count >= 10);
            for expected in [
                "matvec_f32",
                "matvec_q8_0",
                "matvec_q4_0",
                "matvec_q4_k",
                "matvec_q6_k",
                "matvec_ptq1_0",
                "rmsnorm_f32",
                "silu_mul_f32",
                "geglu_mul_f32",
            ] {
                assert!(
                    report.kernel_names.iter().any(|k| k == expected),
                    "MLIR for {} missing kernel `{expected}`",
                    arch.gcn_arch_name()
                );
            }
            if arch.supports_mfma() {
                assert_eq!(report.mfma_count, 1);
                assert!(report
                    .kernel_names
                    .iter()
                    .any(|k| k == "matvec_mfma_f16_tile"));
            } else {
                assert_eq!(report.mfma_count, 0);
            }
        }
    }

    #[test]
    fn amdgcn_llvm_ir_emitter_contains_wavefront_intrinsics_and_kernels() {
        let ir_rdna = emit_amdgcn_llvm_ir(AmdGpuArch::Gfx1100);
        assert!(ir_rdna.contains("target triple = \"amdgcn-amd-amdhsa\""));
        assert!(ir_rdna.contains("@llvm.amdgcn.ds.swizzle"));
        assert!(ir_rdna.contains("@llvm.amdgcn.sdot4"));
        assert!(ir_rdna.contains("add i32 %col, 32"));
        assert!(!ir_rdna.contains("readlane(i32 %b5, i32 32)"));

        let ir_cdna = emit_amdgcn_llvm_ir(AmdGpuArch::Gfx942);
        assert!(ir_cdna.contains("add i32 %col, 64"));
        assert!(ir_cdna.contains("readlane(i32 %b5, i32 32)"));

        for sym in [
            "@selfware_matvec_f32",
            "@selfware_matvec_q8_0",
            "@selfware_matvec_q4_0",
            "@selfware_matvec_ptq1_0",
            "@selfware_rmsnorm_f32",
            "@selfware_silu_mul_f32",
            "@selfware_geglu_mul_f32",
        ] {
            assert!(ir_rdna.contains(sym), "RDNA LLVM IR missing {sym}");
            assert!(ir_cdna.contains(sym), "CDNA LLVM IR missing {sym}");
        }
    }

    #[test]
    fn wave32_vs_wave64_dispatch_geometry_matches_arch() {
        let g_cdna = AmdGpuArch::Gfx942.dispatch_geometry(4096);
        assert_eq!(g_cdna.wavefront_size, 64);
        assert_eq!(g_cdna.block_dim, [64, 1, 1]);
        assert_eq!(g_cdna.grid_dim, [4096, 1, 1]);

        let g_rdna = AmdGpuArch::Gfx1151.dispatch_geometry(4096);
        assert_eq!(g_rdna.wavefront_size, 32);
        assert_eq!(g_rdna.block_dim, [32, 1, 1]);
        assert_eq!(g_rdna.grid_dim, [4096, 1, 1]);
    }

    #[test]
    fn strix_halo_uma_planner_selects_zero_copy_on_gfx1151_and_vram_on_discrete() {
        let gib = 1024u64 * 1024 * 1024;
        // Strix Halo with 128 GiB unified RAM running 27B Bonsai (~6 GiB)
        let uma_plan =
            plan_uma_residency(AmdGpuArch::Gfx1151, 6 * gib, 128 * gib, 512 * 1024 * 1024);
        assert!(uma_plan.use_zero_copy_host_mapping);
        assert_eq!(uma_plan.zero_copy_mapped_bytes, 6 * gib);
        assert_eq!(uma_plan.discrete_vram_bytes, 0);
        assert!(uma_plan.headroom_bytes >= 110 * gib);

        // Discrete MI300X (192 GiB HBM3) uses discrete VRAM residency
        let cdna_plan = plan_uma_residency(AmdGpuArch::Gfx942, 16 * gib, 512 * gib, 192 * gib);
        assert!(!cdna_plan.use_zero_copy_host_mapping);
        assert_eq!(cdna_plan.zero_copy_mapped_bytes, 0);
        assert_eq!(cdna_plan.discrete_vram_bytes, 16 * gib);

        // Discrete RX 7900 XTX (24 GiB) when model exceeds VRAM flags partial offload honestly
        let overflow_plan = plan_uma_residency(AmdGpuArch::Gfx1100, 40 * gib, 64 * gib, 24 * gib);
        assert!(!overflow_plan.use_zero_copy_host_mapping);
        assert_eq!(overflow_plan.headroom_bytes, 0);
        assert!(overflow_plan.rationale.contains("partial offload"));
    }

    #[test]
    fn embedded_hip_suite_covers_all_21_plus_ggml_formats_with_zero_includes() {
        for kernel in [
            "selfware_matvec_f32",
            "selfware_matvec_f16",
            "selfware_matvec_bf16",
            "selfware_matvec_q4_0",
            "selfware_matvec_q4_1",
            "selfware_matvec_q5_0",
            "selfware_matvec_q5_1",
            "selfware_matvec_q8_0",
            "selfware_matvec_q2_k",
            "selfware_matvec_q3_k",
            "selfware_matvec_q4_k",
            "selfware_matvec_q5_k",
            "selfware_matvec_q6_k",
            "selfware_matvec_iq4_nl",
            "selfware_matvec_iq4_xs",
            "selfware_matvec_iq3_s",
            "selfware_matvec_iq3_xxs",
            "selfware_matvec_iq2_xxs",
            "selfware_matvec_iq2_xs",
            "selfware_matvec_iq2_s",
            "selfware_matvec_iq1_s",
            "selfware_matvec_iq1_m",
            "selfware_matvec_q2_0",
            "selfware_matvec_ptq1_0",
            "selfware_rmsnorm_f32",
            "selfware_silu_mul_f32",
            "selfware_geglu_mul_f32",
            "selfware_rope_neox_f32",
            "selfware_prism_hadamard_128",
        ] {
            assert!(
                AMD_HIP_QUANT_KERNELS.contains(kernel),
                "AMD_HIP_QUANT_KERNELS missing `{kernel}`"
            );
        }
        assert!(!AMD_HIP_QUANT_KERNELS.contains("#include"));
    }

    #[test]
    fn probe_and_try_new_are_honest_on_hosts_without_amd_gpu() {
        let status = AmdMlirComputeBackend::probe();
        match &status {
            AmdMlirProbeStatus::Available { devices, .. } => {
                assert!(!devices.is_empty());
                assert!(status.is_gpu_available());
            }
            AmdMlirProbeStatus::CompilerOnly {
                available_paths,
                reason,
            } => {
                assert!(!available_paths.is_empty());
                assert!(!reason.is_empty());
                assert!(!status.is_gpu_available());
                assert!(AmdMlirComputeBackend::try_new(0).is_err());
            }
            AmdMlirProbeStatus::Unavailable(reason) => {
                assert!(!reason.is_empty());
                assert!(!status.is_gpu_available());
                assert!(AmdMlirComputeBackend::try_new(0).is_err());
            }
        }
    }

    #[test]
    fn mlir_validator_rejects_broken_ir() {
        assert!(validate_mlir("module {}").is_err());
        assert!(validate_mlir(
            "module attributes {gpu.container_module} { gpu.module @selfware_amd_kernels [#rocdl.target<chip = \"gfx1100\">] { "
        )
        .is_err());
    }

    #[test]
    fn scan_gfx_arch_token_extracts_rocm_arch_strings() {
        let mut buf = [0u8; 64];
        let tag = b"gfx1151:sramecc-:xnack-";
        buf[12..12 + tag.len()].copy_from_slice(tag);
        assert_eq!(
            scan_gfx_arch_token(&buf).as_deref(),
            Some("gfx1151:sramecc-:xnack-")
        );

        let mut buf_plus = [0u8; 64];
        let tag_plus = b"gfx942:sramecc+:xnack-";
        buf_plus[8..8 + tag_plus.len()].copy_from_slice(tag_plus);
        assert_eq!(
            scan_gfx_arch_token(&buf_plus).as_deref(),
            Some("gfx942:sramecc+:xnack-")
        );
    }

    #[test]
    fn hip_q2_0_kernel_formula_matches_host_dequantize_q2_0_block() {
        use crate::engine::quant_kernels::{
            dequantize_q2_0_block, f16_to_f32, pack_q2_0_block, QK_Q2_0,
        };

        // Construct asymmetric 2-bit codes in {-1, 0, +1, +2} with distinct
        // non-periodic patterns so swapping element order or zero-point fails.
        let mut vals = [0i8; QK_Q2_0];
        for (idx, slot) in vals.iter_mut().enumerate() {
            *slot = match (idx * 7 + (idx / 4) * 3) % 4 {
                0 => -1,
                1 => 0,
                2 => 1,
                _ => 2,
            };
        }
        let block = pack_q2_0_block(&vals, 0.375);

        let mut x = [0.0f32; QK_Q2_0];
        for (idx, slot) in x.iter_mut().enumerate() {
            *slot = ((idx as f32) * 0.13 - 3.7).sin() + (idx as f32) * 0.05;
        }

        let mut deq = [0.0f32; QK_Q2_0];
        dequantize_q2_0_block(&block, &mut deq);
        let host_dot: f32 = deq.iter().zip(x.iter()).map(|(w, a)| w * a).sum();

        // Exact mirror of `selfware_matvec_q2_0` HIP kernel loop on one 18-byte block.
        let d = f16_to_f32(u16::from_le_bytes([block[0], block[1]]));
        let qs = &block[2..18];
        let mut bsum = 0.0f32;
        for (i, &byte_v) in qs.iter().enumerate() {
            for s in 0..4usize {
                let q = i32::from((byte_v >> (2 * s)) & 3) - 1;
                bsum = (q as f32).mul_add(x[i * 4 + s], bsum);
            }
        }
        let hip_dot = bsum * d;

        assert!(
            (hip_dot - host_dot).abs() < 1e-4,
            "Q2_0 HIP formula mismatch: hip_dot={hip_dot}, host_dot={host_dot}"
        );

        // Verify the embedded HIP kernel source uses the exact fixed formula.
        let q2_0_src = AMD_HIP_QUANT_KERNELS
            .split("__global__ void selfware_matvec_q2_0")
            .nth(1)
            .and_then(|s| s.split("__global__ void selfware_matvec_ptq1_0").next())
            .expect("selfware_matvec_q2_0 body");
        assert!(q2_0_src.contains("((byte_v >> (2u * s)) & 3u) - 1"));
        assert!(q2_0_src.contains("xb[i * 4u + s]"));
        assert!(!q2_0_src.contains("xb[s * 16u + i]"));
        assert!(!q2_0_src.contains("- 2;"));
    }

    #[test]
    fn hip_iq1_m_super_scale_matches_host_iq_lowbit() {
        use crate::engine::iq_lowbit::{dequantize_iq1_m_block, BYTES_IQ1_M, QK_IQ1_M};
        use crate::engine::quant_kernels::{f16_to_f32, f32_to_f16};

        let mut block = [0u8; BYTES_IQ1_M];
        for (i, b) in block[0..48].iter_mut().enumerate() {
            *b = ((i * 37 + 11) & 0xFF) as u8;
        }
        // Encode a distinct f16 scale across the top nibbles of the 4 u16 scale words
        // while placing DIFFERENT bits in the low bytes so reading `sc[0..4]` fails.
        let d_bits = f32_to_f16(1.75);
        let sc_words: [u16; 4] = [
            0x02A5 | ((d_bits & 0x000F) << 12),
            0x03B7 | ((d_bits & 0x00F0) << 8),
            0x05C9 | ((d_bits & 0x0F00) << 4),
            0x07DB | (d_bits & 0xF000),
        ];
        for (i, w) in sc_words.iter().enumerate() {
            block[48 + i * 2..48 + i * 2 + 2].copy_from_slice(&w.to_le_bytes());
        }

        let sc = &block[48..56];
        let sc0 = u16::from_le_bytes([sc[0], sc[1]]);
        let sc1 = u16::from_le_bytes([sc[2], sc[3]]);
        let sc2 = u16::from_le_bytes([sc[4], sc[5]]);
        let sc3 = u16::from_le_bytes([sc[6], sc[7]]);
        let gpu_d_bits =
            (sc0 >> 12) | ((sc1 >> 8) & 0x00F0) | ((sc2 >> 4) & 0x0F00) | (sc3 & 0xF000);
        assert_eq!(gpu_d_bits, d_bits);
        assert_eq!(f16_to_f32(gpu_d_bits), f16_to_f32(d_bits));

        let mut host_out = [0.0f32; QK_IQ1_M];
        dequantize_iq1_m_block(&block, &mut host_out);
        assert!(host_out.iter().all(|v| v.is_finite()));
        assert!(AMD_HIP_QUANT_KERNELS.contains(
            "(sc0 >> 12) | ((sc1 >> 8) & 0x00F0u) | ((sc2 >> 4) & 0x0F00u) | (sc3 & 0xF000u)"
        ));
    }

    #[test]
    fn mlir_q4_k_q6_k_and_ptq1_0_emit_exact_superblock_layouts() {
        let mlir = emit_mlir_module(AmdGpuArch::Gfx1151);

        let q4k_section = mlir
            .split("gpu.func @matvec_q4_k")
            .nth(1)
            .and_then(|s| s.split("gpu.func @matvec_q6_k").next())
            .expect("matvec_q4_k MLIR body");
        assert!(q4k_section.contains("%dmin"));
        assert!(q4k_section.contains("%mask63"));
        assert!(q4k_section.contains("arith.bitcast %d_bits : i16 to f16"));
        assert!(q4k_section.contains("arith.muli %j, %c64"));
        assert!(q4k_section.contains("arith.addi %xi0, %c32"));
        assert!(!q4k_section.contains("arith.addi %xi0, %c128"));

        let q6k_section = mlir
            .split("gpu.func @matvec_q6_k")
            .nth(1)
            .and_then(|s| s.split("gpu.func @matvec_ptq1_0").next())
            .expect("matvec_q6_k MLIR body");
        assert!(q6k_section.contains("%c208"));
        assert!(q6k_section.contains("%c209"));
        assert!(q6k_section.contains("arith.bitcast %d_bits : i16 to f16"));
        assert!(q6k_section.contains("scf.for %half = %c0 to %c2"));
        assert!(q6k_section.contains("%q4_s"));
        assert!(q6k_section.contains("%xi4 = arith.addi %xi1, %c96"));
        assert!(!q6k_section.contains("%qh_idx = arith.shrui %l, %c1"));

        let ptq_section = mlir
            .split("gpu.func @matvec_ptq1_0")
            .nth(1)
            .and_then(|s| s.split("gpu.func @rmsnorm_f32").next())
            .expect("matvec_ptq1_0 MLIR body");
        assert!(ptq_section.contains("%c80"));
        assert!(ptq_section.contains("%c120"));
    }

    #[test]
    fn amd_runtime_paths_exclude_mlir_and_fail_closed_on_missing_symbols() {
        // Offline-only llc without lld has NO runtime executable path.
        let llc_only = AmdToolchainProbe {
            mlir_opt: Some(PathBuf::from("/usr/bin/mlir-opt")),
            mlir_translate: Some(PathBuf::from("/usr/bin/mlir-translate")),
            llc: Some(PathBuf::from("/usr/bin/llc")),
            llc_llvm_major: Some(18),
            lld: None,
            hiprtc_available: false,
        };
        assert!(llc_only.runtime_executable_paths().is_empty());

        // Full MLIR + LLVM toolchain exposes DirectLlvmAmdgcn (NOT MlirToolchain) for runtime.
        let mlir_and_llvm = AmdToolchainProbe {
            lld: Some(PathBuf::from("/usr/bin/ld.lld")),
            ..llc_only
        };
        assert_eq!(
            mlir_and_llvm.runtime_executable_paths(),
            vec![AmdCompilePath::DirectLlvmAmdgcn]
        );
        assert!(mlir_and_llvm
            .available_paths()
            .contains(&AmdCompilePath::MlirToolchain));

        // Every required HIPRTC symbol exists in AMD_HIP_QUANT_KERNELS.
        for &sym in required_amd_kernel_symbols(AmdCompilePath::HiprtcRuntimeJit) {
            assert!(
                AMD_HIP_QUANT_KERNELS.contains(&format!("__global__ void {sym}(")),
                "AMD_HIP_QUANT_KERNELS missing required runtime symbol {sym}"
            );
        }
        // Every required DirectLlvmAmdgcn symbol exists in emitted LLVM IR.
        let llvm_ir = emit_amdgcn_llvm_ir(AmdGpuArch::Gfx1100);
        for &sym in required_amd_kernel_symbols(AmdCompilePath::DirectLlvmAmdgcn) {
            assert!(
                llvm_ir.contains(&format!("define amdgpu_kernel void @{sym}(")),
                "AMDGCN LLVM IR missing required runtime symbol {sym}"
            );
        }

        // Fail-closed validation checks: empty, partial, and MlirToolchain all fail.
        let empty = std::collections::HashSet::new();
        assert!(
            validate_resolved_amd_kernel_set(AmdCompilePath::HiprtcRuntimeJit, &empty).is_err()
        );
        assert!(
            validate_resolved_amd_kernel_set(AmdCompilePath::DirectLlvmAmdgcn, &empty).is_err()
        );
        assert!(validate_resolved_amd_kernel_set(AmdCompilePath::MlirToolchain, &empty).is_err());

        let all_llvm: std::collections::HashSet<&str> =
            required_amd_kernel_symbols(AmdCompilePath::DirectLlvmAmdgcn)
                .iter()
                .copied()
                .collect();
        assert!(
            validate_resolved_amd_kernel_set(AmdCompilePath::DirectLlvmAmdgcn, &all_llvm).is_ok()
        );
        let mut missing_one = all_llvm.clone();
        missing_one.remove("selfware_rmsnorm_f32");
        assert!(
            validate_resolved_amd_kernel_set(AmdCompilePath::DirectLlvmAmdgcn, &missing_one)
                .is_err()
        );

        // Probe status with empty active_compile_paths is never reported available.
        let mut dev = AmdDeviceInfo {
            ordinal: 0,
            name: "Test GPU".into(),
            gcn_arch_name: "gfx1100".into(),
            arch: AmdGpuArch::Gfx1100,
            total_mem_bytes: 16 * 1024 * 1024 * 1024,
            free_mem_bytes: 12 * 1024 * 1024 * 1024,
            free_mem_measured: true,
            compute_units: 60,
            wavefront_size: 32,
            max_threads_per_block: 1024,
            max_grid_dim_x: 65535,
            can_map_host_memory: false,
        };
        assert_eq!(dev.usable_vram_bytes(), 12 * 1024 * 1024 * 1024);
        dev.free_mem_measured = false;
        assert_eq!(dev.usable_vram_bytes(), 0);
        let bogus_status = AmdMlirProbeStatus::Available {
            devices: vec![dev],
            active_compile_paths: vec![],
        };
        assert!(!bogus_status.is_gpu_available());
    }

    #[test]
    fn hip_prop_parser_reads_r0600_r0000_offsets_and_refuses_unknown_arch() {
        let mut r0600 = vec![0u8; 4096];
        let tag = b"gfx942:sramecc+:xnack-";
        r0600[HIP_PROP_R0600_GCN_ARCH_NAME_OFFSET..HIP_PROP_R0600_GCN_ARCH_NAME_OFFSET + tag.len()]
            .copy_from_slice(tag);
        let (raw, arch) = parse_gcn_arch_from_prop_bytes(&r0600, HipDevicePropAbi::R0600).unwrap();
        assert_eq!(raw, "gfx942:sramecc+:xnack-");
        assert_eq!(arch, AmdGpuArch::Gfx942);
        assert_eq!(arch.wavefront_size(), 64);

        let mut r0000 = vec![0u8; 4096];
        let tag5 = b"gfx1151";
        r0000
            [HIP_PROP_R0000_GCN_ARCH_NAME_OFFSET..HIP_PROP_R0000_GCN_ARCH_NAME_OFFSET + tag5.len()]
            .copy_from_slice(tag5);
        let (raw5, arch5) =
            parse_gcn_arch_from_prop_bytes(&r0000, HipDevicePropAbi::R0000).unwrap();
        assert_eq!(raw5, "gfx1151");
        assert_eq!(arch5, AmdGpuArch::Gfx1151);
        assert_eq!(arch5.wavefront_size(), 32);

        // Missing or unrecognized arch must be refused (never fall back to a guess).
        let empty = vec![0u8; 4096];
        assert!(parse_gcn_arch_from_prop_bytes(&empty, HipDevicePropAbi::R0600).is_err());
        let mut unknown = vec![0u8; 4096];
        let bad = b"gfx9999";
        unknown
            [HIP_PROP_R0600_GCN_ARCH_NAME_OFFSET..HIP_PROP_R0600_GCN_ARCH_NAME_OFFSET + bad.len()]
            .copy_from_slice(bad);
        assert!(parse_gcn_arch_from_prop_bytes(&unknown, HipDevicePropAbi::R0600).is_err());
    }

    #[test]
    fn hip_hadamard_barrier_and_dispatch_bounds_and_send_are_sound() {
        use crate::engine::quant_kernels::fwht_normalized_inplace;

        let had_src = AMD_HIP_QUANT_KERNELS
            .split("__global__ void selfware_prism_hadamard_128")
            .nth(1)
            .expect("selfware_prism_hadamard_128 body");
        assert!(had_src.contains("if (blk >= n_blocks) return;"));
        assert!(!had_src.contains("tid >= 128u) return;"));
        assert!(had_src.contains("if (tid < 128u)"));

        // Simulate `selfware_prism_hadamard_128` across a full 256-thread workgroup:
        // EVERY thread 0..256 must hit the exact same 15 `__syncthreads()` barriers,
        // and the transformed 128-element output must match `fwht_normalized_inplace`.
        let mut cpu_ref: [f32; 128] = std::array::from_fn(|i| ((i as f32) * 0.17 - 4.1).cos());
        let mut smem = cpu_ref;
        fwht_normalized_inplace(&mut cpu_ref, 128).unwrap();

        let mut barrier_hits = [0usize; 256];
        for hits in &mut barrier_hits {
            // Initial load + __syncthreads()
            *hits += 1;
        }
        let mut step = 1usize;
        while step < 128 {
            let mut v_reg = [0.0f32; 256];
            for tid in 0..256usize {
                if tid < 128 {
                    let partner = tid ^ step;
                    let a = smem[tid];
                    let b = smem[partner];
                    v_reg[tid] = if tid < partner { a + b } else { b - a };
                }
                barrier_hits[tid] += 1;
            }
            for tid in 0..256usize {
                if tid < 128 {
                    smem[tid] = v_reg[tid];
                }
                barrier_hits[tid] += 1;
            }
            step <<= 1;
        }
        assert!(barrier_hits.iter().all(|&c| c == 15));
        for i in 0..128 {
            let got = smem[i] * 0.088_388_35_f32;
            assert!(
                (got - cpu_ref[i]).abs() < 1e-5,
                "hadamard_128[{i}] got={got} cpu={}",
                cpu_ref[i]
            );
        }

        // Verify 16 KiB property buffer constant and NUL-termination requirement in `scan_gfx_arch_token`.
        assert_eq!(
            HIP_DEVICE_PROP_BUF_U64_WORDS * std::mem::size_of::<u64>(),
            16_384
        );
        let mut unterminated = [b'x'; 16];
        unterminated[0..7].copy_from_slice(b"gfx1151");
        assert_eq!(scan_gfx_arch_token(&unterminated), None);

        // Checked dispatch geometry rejects 0 and > max_grid_dim_x.
        assert!(AmdGpuArch::Gfx1151.try_dispatch_geometry(0, 65535).is_err());
        assert!(AmdGpuArch::Gfx1151
            .try_dispatch_geometry(70000, 65535)
            .is_err());
        let g = AmdGpuArch::Gfx942
            .try_dispatch_geometry(4096, 65535)
            .unwrap();
        assert_eq!(g.grid_dim, [4096, 1, 1]);
        assert_eq!(g.block_dim, [64, 1, 1]);

        fn assert_send_sync<T: Send + Sync>() {}
        assert_send_sync::<AmdMlirComputeBackend>();
        assert_send_sync::<AmdDeviceBuffer>();
        assert_send_sync::<AmdUmaMapping>();
    }

    #[test]
    fn mlir_q4_k_and_q6_k_superblock_formulas_match_host_dequantize() {
        use crate::engine::k_quants::{dequantize_q4_k_block, BYTES_Q4_K};
        use crate::engine::quant_kernels::{
            dequantize_q6_k_block, f16_to_f32, f32_to_f16, BYTES_Q6_K,
        };

        let x: [f32; 256] = std::array::from_fn(|i| ((i as f32) * 0.07 - 2.3).sin());

        // 1. Q4_K (144 bytes / 256 weights)
        let mut q4k = [0u8; BYTES_Q4_K];
        q4k[0..2].copy_from_slice(&f32_to_f16(0.25).to_le_bytes());
        q4k[2..4].copy_from_slice(&f32_to_f16(0.125).to_le_bytes());
        for (i, b) in q4k[4..].iter_mut().enumerate() {
            *b = ((i * 53 + 19) & 0xFF) as u8;
        }
        let mut host_q4k = [0.0f32; 256];
        dequantize_q4_k_block(&q4k, &mut host_q4k);
        let host_dot_q4k: f32 = host_q4k.iter().zip(x.iter()).map(|(w, a)| w * a).sum();

        // Exact mirror of `emit_mlir_matvec_q4_k` arithmetic & offsets
        let d = f16_to_f32(u16::from_le_bytes([q4k[0], q4k[1]]));
        let dmin = f16_to_f32(u16::from_le_bytes([q4k[2], q4k[3]]));
        let mut mlir_dot_q4k = 0.0f32;
        for j in 0..4usize {
            let is0 = j * 2;
            let is1 = is0 + 1;
            let (s0, m0, s1, m1) = if j < 2 {
                (
                    u32::from(q4k[is0 + 4] & 63),
                    u32::from(q4k[is0 + 8] & 63),
                    u32::from(q4k[is1 + 4] & 63),
                    u32::from(q4k[is1 + 8] & 63),
                )
            } else {
                let hs0 = u32::from(q4k[is0]);
                let hs1 = u32::from(q4k[is1]);
                let hm0 = u32::from(q4k[is0 + 4]);
                let hm1 = u32::from(q4k[is1 + 4]);
                let lo0 = u32::from(q4k[is0 + 8]);
                let lo1 = u32::from(q4k[is1 + 8]);
                (
                    (lo0 & 15) | ((hs0 >> 6) << 4),
                    (lo0 >> 4) | ((hm0 >> 6) << 4),
                    (lo1 & 15) | ((hs1 >> 6) << 4),
                    (lo1 >> 4) | ((hm1 >> 6) << 4),
                )
            };
            let (d0, dm0) = (d * (s0 as f32), dmin * (m0 as f32));
            let (d1, dm1) = (d * (s1 as f32), dmin * (m1 as f32));
            let q_base = 16 + j * 32;
            let x_grp = j * 64;
            for l in 0..32usize {
                let qb = q4k[q_base + l];
                let w0 = d0 * f32::from(qb & 15) - dm0;
                let w1 = d1 * f32::from(qb >> 4) - dm1;
                mlir_dot_q4k = w0.mul_add(x[x_grp + l], mlir_dot_q4k);
                mlir_dot_q4k = w1.mul_add(x[x_grp + l + 32], mlir_dot_q4k);
            }
        }
        assert!(
            (mlir_dot_q4k - host_dot_q4k).abs() < 1e-3,
            "MLIR Q4_K dot mismatch: mlir={mlir_dot_q4k} host={host_dot_q4k}"
        );

        // 2. Q6_K (210 bytes / 256 weights)
        let mut q6k = [0u8; BYTES_Q6_K];
        for (i, b) in q6k[..208].iter_mut().enumerate() {
            *b = ((i * 41 + 7) & 0xFF) as u8;
        }
        q6k[208..210].copy_from_slice(&f32_to_f16(0.0625).to_le_bytes());
        let mut host_q6k = [0.0f32; 256];
        dequantize_q6_k_block(&q6k, &mut host_q6k);
        let host_dot_q6k: f32 = host_q6k.iter().zip(x.iter()).map(|(w, a)| w * a).sum();

        let d6 = f16_to_f32(u16::from_le_bytes([q6k[208], q6k[209]]));
        let mut mlir_dot_q6k = 0.0f32;
        for half in 0..2usize {
            let ql_base = half * 64;
            let qh_base = 128 + half * 32;
            let sc_base = 192 + half * 8;
            let x_half = half * 128;
            for l in 0..32usize {
                let is = l / 16;
                let ql0 = i32::from(q6k[ql_base + l]);
                let ql1 = i32::from(q6k[ql_base + l + 32]);
                let qh = i32::from(q6k[qh_base + l]);
                let q1 = ((ql0 & 15) | ((qh & 3) << 4)) - 32;
                let q2 = ((ql1 & 15) | (((qh >> 2) & 3) << 4)) - 32;
                let q3 = ((ql0 >> 4) | (((qh >> 4) & 3) << 4)) - 32;
                let q4 = ((ql1 >> 4) | (((qh >> 6) & 3) << 4)) - 32;
                let w1 = d6 * f32::from(q6k[sc_base + is] as i8) * (q1 as f32);
                let w2 = d6 * f32::from(q6k[sc_base + is + 2] as i8) * (q2 as f32);
                let w3 = d6 * f32::from(q6k[sc_base + is + 4] as i8) * (q3 as f32);
                let w4 = d6 * f32::from(q6k[sc_base + is + 6] as i8) * (q4 as f32);
                mlir_dot_q6k = w1.mul_add(x[x_half + l], mlir_dot_q6k);
                mlir_dot_q6k = w2.mul_add(x[x_half + l + 32], mlir_dot_q6k);
                mlir_dot_q6k = w3.mul_add(x[x_half + l + 64], mlir_dot_q6k);
                mlir_dot_q6k = w4.mul_add(x[x_half + l + 96], mlir_dot_q6k);
            }
        }
        assert!(
            (mlir_dot_q6k - host_dot_q6k).abs() < 1e-3,
            "MLIR Q6_K dot mismatch: mlir={mlir_dot_q6k} host={host_dot_q6k}"
        );
    }

    #[test]
    fn amd_hip_flash_attn_and_q4_rot_kv_kernels_present_and_wave_agnostic() {
        for sym in [
            "selfware_kv_write_compressed",
            "selfware_flash_attn_decode_compressed",
            "selfware_kv_write_q4_rot",
            "selfware_flash_attn_decode_f16",
            "selfware_flash_attn_decode_q4_rot",
        ] {
            assert!(
                AMD_HIP_QUANT_KERNELS.contains(&format!("__global__ void {sym}(")),
                "AMD_HIP_QUANT_KERNELS missing FlashAttention/compressed-KV kernel `{sym}`"
            );
        }
        assert!(AMD_HIP_QUANT_KERNELS.contains("selfware_dequant_q2_0_lloyd_elem"));
        assert!(AMD_HIP_QUANT_KERNELS.contains("42u"));
        assert!(!AMD_HIP_QUANT_KERNELS.contains("#include"));

        let kv_src = AMD_HIP_QUANT_KERNELS
            .split("__global__ void selfware_kv_write_q4_rot(")
            .nth(1)
            .and_then(|s| {
                s.split("__global__ void selfware_flash_attn_decode_f16(")
                    .next()
            })
            .expect("HIP selfware_kv_write_q4_rot body");
        assert!(kv_src.contains("pos % kv_capacity"));
        assert!(kv_src.contains("18u"));
        assert!(kv_src.contains("selfware_smem_fwht_inplace"));
        assert!(kv_src.contains("selfware_f32_to_f16"));

        let fa_f16_src = AMD_HIP_QUANT_KERNELS
            .split("__global__ void selfware_flash_attn_decode_f16(")
            .nth(1)
            .and_then(|s| {
                s.split("__global__ void selfware_flash_attn_decode_q4_rot(")
                    .next()
            })
            .expect("HIP selfware_flash_attn_decode_f16 body");
        assert!(fa_f16_src.contains("warpSize"));
        assert!(fa_f16_src.contains("t % kv_capacity"));
        assert!(fa_f16_src.contains("logit_softcap"));
        assert!(fa_f16_src.contains("tanhf("));

        let fa_q4_src = AMD_HIP_QUANT_KERNELS
            .split("__global__ void selfware_flash_attn_decode_q4_rot(")
            .nth(1)
            .expect("HIP selfware_flash_attn_decode_q4_rot body");
        assert!(fa_q4_src.contains("warpSize"));
        assert!(fa_q4_src.contains("t % kv_capacity"));
        assert!(fa_q4_src.contains("18u"));
        assert!(fa_q4_src.contains("selfware_dequant_q4_0_elem"));
        // Exactly two O(1) FWHT calls (once on Q before KV loop, once on merged output).
        assert_eq!(fa_q4_src.matches("selfware_smem_fwht_inplace(").count(), 2);
    }

    #[test]
    fn amd_hip_multi_token_kernels_cover_12_formats_and_wave_tile_indexing() {
        let mt_syms = [
            "selfware_matvec_mt_f32",
            "selfware_matvec_mt_f16",
            "selfware_matvec_mt_bf16",
            "selfware_matvec_mt_q8_0",
            "selfware_matvec_mt_q4_0",
            "selfware_matvec_mt_q4_k",
            "selfware_matvec_mt_q5_k",
            "selfware_matvec_mt_q6_k",
            "selfware_matvec_mt_iq4_nl",
            "selfware_matvec_mt_iq4_xs",
            "selfware_matvec_mt_q2_0",
            "selfware_matvec_mt_ptq1_0",
        ];
        let req = required_amd_kernel_symbols(AmdCompilePath::HiprtcRuntimeJit);
        for sym in mt_syms {
            assert!(
                req.contains(&sym),
                "required_amd_kernel_symbols missing `{sym}`"
            );
            assert!(
                AMD_HIP_QUANT_KERNELS.contains(&format!("__global__ void {sym}(")),
                "AMD_HIP_QUANT_KERNELS missing `{sym}`"
            );
            let body = AMD_HIP_QUANT_KERNELS
                .split(&format!("__global__ void {sym}("))
                .nth(1)
                .unwrap();
            assert!(body.contains("hipBlockIdx_y * 8u"));
            assert!(body.contains("(u32)warpSize"));
            assert!(body.contains("out_batch[(u64)(t_base + t) * out_stride + row]"));
        }
        for qt in [
            GgmlType::F32,
            GgmlType::F16,
            GgmlType::Bf16,
            GgmlType::Q8_0,
            GgmlType::Q4_0,
            GgmlType::Q4K,
            GgmlType::Q5K,
            GgmlType::Q6K,
            GgmlType::Iq4Nl,
            GgmlType::Iq4Xs,
            GgmlType::Q2_0,
            GgmlType::Ptq1_0,
        ] {
            let mt_name = AmdMlirComputeBackend::mt_kernel_name_for_qtype(qt)
                .expect("mt_kernel_name_for_qtype must cover 12 formats");
            assert!(req.contains(&mt_name));
        }
    }
}
