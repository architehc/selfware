//! Signed/SHA-256-verified multi-backend runtime catalog, cohort execution
//! planner, live `/health` endpoint verifier, and native Rust Strata `--serve`
//! stdin/stdout IPC codec.
//!
//! Every archive URL, byte size, and SHA-256 digest in this module comes
//! directly from official GitHub Release metadata:
//! - Upstream `ggml-org/llama.cpp` `b12859` (supports `gemma3`, `lfm3`, `inkling2_loop`,
//!   `Q2_0` + `prism.hadamard`, and fixes the `b12828`–`b12843` CUDA loop bug)
//! - `PrismML-Eng/llama.cpp` `prism-b12232-f702476` (supports custom `PTQ1_0` ID `143`
//!   for `Ternary-Bonsai-2.5-27B-PTQ1_0.gguf` across ARM/x86/Metal/CUDA/ROCm/Vulkan)
//! - `Niko1221/Strata` `v0.2.23` (`strata-inkling`, MIT, CUDA/HIP/Metal/SYCL high-speed
//!   MoE accelerator for `Inkling-2-Mini`)

use std::collections::HashSet;
use std::io::{Read, Write};
use std::net::{SocketAddr, TcpStream};
use std::path::{Path, PathBuf};
use std::time::Duration;

use anyhow::{bail, ensure, Context, Result};
use serde::{Deserialize, Serialize};

use super::compute_backend::ComputeBackendKind;
use super::gguf_preflight::{GgufPreflight, KvCacheDtype};
use super::hardware_probe::{AcceleratorBackend, HardwareProfile};
use super::{EngineKind, EngineStatusReport};

/// Minimum recommended upstream `llama.cpp` build number (`b12859`) required for
/// `inkling2_loop`, `lfm3`, `Q2_0` + `prism.hadamard`, and CUDA loop stability.
pub const MIN_RECOMMENDED_LLAMA_BUILD: u32 = 12_859;

/// Runtime binary family managed by Selfware's component manager.
#[derive(Debug, Clone, Copy, PartialEq, Eq, Hash, Serialize, Deserialize)]
pub enum RuntimeFamily {
    /// Upstream `ggml-org/llama.cpp` (`b12859`): FunctionGemma, LFM3, Inkling-2-Mini.
    LlamaUpstream,
    /// `PrismML-Eng/llama.cpp` (`prism-b12232-f702476`): Ternary-Bonsai `PTQ1_0` (`143`).
    LlamaPrism,
    /// MIT `Niko1221/Strata` `strata-inkling` (`v0.2.23`): Inkling-2-Mini high-speed MoE IPC.
    StrataInkling,
}

impl RuntimeFamily {
    pub fn as_str(self) -> &'static str {
        match self {
            Self::LlamaUpstream => "llama-upstream",
            Self::LlamaPrism => "llama-prism",
            Self::StrataInkling => "strata-inkling",
        }
    }

    pub fn install_subdir(self) -> &'static str {
        match self {
            Self::LlamaUpstream => "engines/llama-upstream/bin",
            Self::LlamaPrism => "engines/llama-prism/bin",
            Self::StrataInkling => "engines/strata-inkling/bin",
        }
    }

    pub fn binary_name(self, os: &str) -> &'static str {
        match (self, os) {
            (Self::StrataInkling, "windows") => "strata-inkling.exe",
            (Self::StrataInkling, _) => "strata-inkling",
            (_, "windows") => "llama-server.exe",
            _ => "llama-server",
        }
    }
}

/// Pinned, SHA-256-verified runtime archive pack for a specific `(family, os, arch, backend)`.
#[derive(Debug, Clone, Copy, PartialEq, Eq, Serialize)]
pub struct RuntimePackSpec {
    pub family: RuntimeFamily,
    pub version: &'static str,
    pub os: &'static str,
    pub arch: &'static str,
    pub backend: AcceleratorBackend,
    pub archive_name: &'static str,
    pub url: &'static str,
    pub sha256: &'static str,
    pub size_bytes: u64,
}

impl RuntimePackSpec {
    /// Backend-isolated extraction directory relative to `boot_dir` (e.g.
    /// `engines/llama-upstream-cuda/bin`) so an older CPU-only `llama-server`
    /// never shadows downloading a CUDA/ROCm/Vulkan/Metal or newer `b12859` pack.
    pub fn install_subdir(&self) -> String {
        format!(
            "engines/{}-{}/bin",
            self.family.as_str(),
            self.backend.as_str()
        )
    }
}

/// Verified cross-platform runtime pack catalog (ARM64, x86_64, Apple Metal,
/// NVIDIA CUDA, AMD ROCm/HIP, and Vulkan).
pub const RUNTIME_PACKS: &[RuntimePackSpec] = &[
    // ========================================================================
    // 1. Upstream ggml-org/llama.cpp b12859 (FunctionGemma, LFM3, Inkling-2-Mini)
    // ========================================================================
    RuntimePackSpec {
        family: RuntimeFamily::LlamaUpstream,
        version: "b12859",
        os: "macos",
        arch: "aarch64",
        backend: AcceleratorBackend::AppleMetal,
        archive_name: "llama-b12859-bin-macos-arm64.tar.gz",
        url: "https://github.com/ggml-org/llama.cpp/releases/download/b12859/llama-b12859-bin-macos-arm64.tar.gz",
        sha256: "9b707737264d11dc6dac579734dc69549a893783a478f0e18f799dc79a4be6c4",
        size_bytes: 16_968_100,
    },
    RuntimePackSpec {
        family: RuntimeFamily::LlamaUpstream,
        version: "b12859",
        os: "macos",
        arch: "x86_64",
        backend: AcceleratorBackend::CpuX86Avx2,
        archive_name: "llama-b12859-bin-macos-x64.tar.gz",
        url: "https://github.com/ggml-org/llama.cpp/releases/download/b12859/llama-b12859-bin-macos-x64.tar.gz",
        sha256: "57a4c7863db018f51340f5e23ec59dfc47c9faf36ba096eae7c6208d272e6799",
        size_bytes: 12_700_544,
    },
    RuntimePackSpec {
        family: RuntimeFamily::LlamaUpstream,
        version: "b12859",
        os: "linux",
        arch: "x86_64",
        backend: AcceleratorBackend::CpuX86Avx2,
        archive_name: "llama-b12859-bin-ubuntu-x64.tar.gz",
        url: "https://github.com/ggml-org/llama.cpp/releases/download/b12859/llama-b12859-bin-ubuntu-x64.tar.gz",
        sha256: "a004673e64cf0a3233051fecad49189ae41d4448f47d80058aed58a675e63e84",
        size_bytes: 23_597_407,
    },
    RuntimePackSpec {
        family: RuntimeFamily::LlamaUpstream,
        version: "b12859",
        os: "linux",
        arch: "aarch64",
        backend: AcceleratorBackend::CpuArm64Neon,
        archive_name: "llama-b12859-bin-ubuntu-arm64.tar.gz",
        url: "https://github.com/ggml-org/llama.cpp/releases/download/b12859/llama-b12859-bin-ubuntu-arm64.tar.gz",
        sha256: "648f6f3b93323196db82eacd9739a323e85663f97fb5989d004589da1003477a",
        size_bytes: 19_137_544,
    },
    RuntimePackSpec {
        family: RuntimeFamily::LlamaUpstream,
        version: "b12859",
        os: "linux",
        arch: "x86_64",
        backend: AcceleratorBackend::NvidiaCuda,
        archive_name: "llama-b12859-bin-ubuntu-cuda-12.8-x64.tar.gz",
        url: "https://github.com/ggml-org/llama.cpp/releases/download/b12859/llama-b12859-bin-ubuntu-cuda-12.8-x64.tar.gz",
        sha256: "36599fab9de7b16e9c651be6c4611d2955ddc94a4e55ddd75368aa63f2da97e1",
        size_bytes: 227_420_819,
    },
    RuntimePackSpec {
        family: RuntimeFamily::LlamaUpstream,
        version: "b12859",
        os: "linux",
        arch: "aarch64",
        backend: AcceleratorBackend::NvidiaCuda,
        archive_name: "llama-b12859-bin-ubuntu-cuda-13.5-arm64.tar.gz",
        url: "https://github.com/ggml-org/llama.cpp/releases/download/b12859/llama-b12859-bin-ubuntu-cuda-13.5-arm64.tar.gz",
        sha256: "d8a99f96aaac305ecd4ce3f4ebb50b9cf9f6ebee9873a4c1f2d4a16777e7cc4d",
        size_bytes: 226_499_364,
    },
    RuntimePackSpec {
        family: RuntimeFamily::LlamaUpstream,
        version: "b12859",
        os: "linux",
        arch: "x86_64",
        backend: AcceleratorBackend::AmdRocmHip,
        archive_name: "llama-b12859-bin-ubuntu-rocm-10.0-x64.tar.gz",
        url: "https://github.com/ggml-org/llama.cpp/releases/download/b12859/llama-b12859-bin-ubuntu-rocm-10.0-x64.tar.gz",
        sha256: "817a5d9c218160777964b4696eebd1c07ce2784bfc8a358feb8df6901823571c",
        size_bytes: 290_295_241,
    },
    RuntimePackSpec {
        family: RuntimeFamily::LlamaUpstream,
        version: "b12859",
        os: "linux",
        arch: "x86_64",
        backend: AcceleratorBackend::Vulkan,
        archive_name: "llama-b12859-bin-ubuntu-vulkan-x64.tar.gz",
        url: "https://github.com/ggml-org/llama.cpp/releases/download/b12859/llama-b12859-bin-ubuntu-vulkan-x64.tar.gz",
        sha256: "3486e6b227017df03a2f1978de61f849c5a3de137244f121a9a5b6a2b6674464",
        size_bytes: 37_437_863,
    },
    RuntimePackSpec {
        family: RuntimeFamily::LlamaUpstream,
        version: "b12859",
        os: "linux",
        arch: "aarch64",
        backend: AcceleratorBackend::Vulkan,
        archive_name: "llama-b12859-bin-ubuntu-vulkan-arm64.tar.gz",
        url: "https://github.com/ggml-org/llama.cpp/releases/download/b12859/llama-b12859-bin-ubuntu-vulkan-arm64.tar.gz",
        sha256: "415885ef28ad1c53eac2b56f6f0de8617746fabe92982599e33b20e9ef65379a",
        size_bytes: 30_303_482,
    },
    RuntimePackSpec {
        family: RuntimeFamily::LlamaUpstream,
        version: "b12859",
        os: "windows",
        arch: "x86_64",
        backend: AcceleratorBackend::CpuX86Avx2,
        archive_name: "llama-b12859-bin-win-cpu-x64.zip",
        url: "https://github.com/ggml-org/llama.cpp/releases/download/b12859/llama-b12859-bin-win-cpu-x64.zip",
        sha256: "d62318c961794b46b690470490a856397d242f65d1a9122ace0a1dcbc82b8cc4",
        size_bytes: 25_420_861,
    },
    RuntimePackSpec {
        family: RuntimeFamily::LlamaUpstream,
        version: "b12859",
        os: "windows",
        arch: "aarch64",
        backend: AcceleratorBackend::CpuArm64Neon,
        archive_name: "llama-b12859-bin-win-cpu-arm64.zip",
        url: "https://github.com/ggml-org/llama.cpp/releases/download/b12859/llama-b12859-bin-win-cpu-arm64.zip",
        sha256: "764db5f7d44f7a3e65f499cee8b0b81f519c274ea87da2fc18ef28c78bce8bc9",
        size_bytes: 13_445_418,
    },
    RuntimePackSpec {
        family: RuntimeFamily::LlamaUpstream,
        version: "b12859",
        os: "windows",
        arch: "x86_64",
        backend: AcceleratorBackend::NvidiaCuda,
        archive_name: "llama-b12859-bin-win-cuda-12.4-x64.zip",
        url: "https://github.com/ggml-org/llama.cpp/releases/download/b12859/llama-b12859-bin-win-cuda-12.4-x64.zip",
        sha256: "ec1863fd2340f3998114864ca8a445af255602408e7e038548bf738cac6b18b0",
        size_bytes: 371_682_703,
    },
    RuntimePackSpec {
        family: RuntimeFamily::LlamaUpstream,
        version: "b12859",
        os: "windows",
        arch: "x86_64",
        backend: AcceleratorBackend::AmdRocmHip,
        archive_name: "llama-b12859-bin-win-rocm-10.0-x64.zip",
        url: "https://github.com/ggml-org/llama.cpp/releases/download/b12859/llama-b12859-bin-win-rocm-10.0-x64.zip",
        sha256: "69509847f88f973160356d6bf482da4fe11907e5daa25fec48c978fe6866908f",
        size_bytes: 298_644_398,
    },
    RuntimePackSpec {
        family: RuntimeFamily::LlamaUpstream,
        version: "b12859",
        os: "windows",
        arch: "x86_64",
        backend: AcceleratorBackend::Vulkan,
        archive_name: "llama-b12859-bin-win-vulkan-x64.zip",
        url: "https://github.com/ggml-org/llama.cpp/releases/download/b12859/llama-b12859-bin-win-vulkan-x64.zip",
        sha256: "e62e0150c1ff7120edc891e47b496b1df34d10fc351d81b811ef7ef02c82d3a0",
        size_bytes: 39_436_629,
    },
    RuntimePackSpec {
        family: RuntimeFamily::LlamaUpstream,
        version: "b12859",
        os: "windows",
        arch: "aarch64",
        backend: AcceleratorBackend::Vulkan,
        archive_name: "llama-b12859-bin-win-vulkan-arm64.zip",
        url: "https://github.com/ggml-org/llama.cpp/releases/download/b12859/llama-b12859-bin-win-vulkan-arm64.zip",
        sha256: "e3f8d1bd9458964b4a922880fa3fc87b91e8a9d9bfbf382310f85786558495a8",
        size_bytes: 27_022_490,
    },
    // ========================================================================
    // 2. PrismML-Eng/llama.cpp prism-b12232-f702476 (Ternary-Bonsai-2.5-27B PTQ1_0)
    // ========================================================================
    RuntimePackSpec {
        family: RuntimeFamily::LlamaPrism,
        version: "prism-b12232-f702476",
        os: "macos",
        arch: "aarch64",
        backend: AcceleratorBackend::AppleMetal,
        archive_name: "llama-prism-b12232-f702476-bin-macos-arm64.tar.gz",
        url: "https://github.com/PrismML-Eng/llama.cpp/releases/download/prism-b12232-f702476/llama-prism-b12232-f702476-bin-macos-arm64.tar.gz",
        sha256: "d39332891793dfcaf690ed86a783bd3eda30c5a855c453c179a197236243e19d",
        size_bytes: 13_217_281,
    },
    RuntimePackSpec {
        family: RuntimeFamily::LlamaPrism,
        version: "prism-b12232-f702476",
        os: "macos",
        arch: "x86_64",
        backend: AcceleratorBackend::CpuX86Avx2,
        archive_name: "llama-prism-b12232-f702476-bin-macos-x64.tar.gz",
        url: "https://github.com/PrismML-Eng/llama.cpp/releases/download/prism-b12232-f702476/llama-prism-b12232-f702476-bin-macos-x64.tar.gz",
        sha256: "cd690318a3cc0418f723ceb31d162307835433d028cac371aaebebf16a2d9a58",
        size_bytes: 12_636_129,
    },
    RuntimePackSpec {
        family: RuntimeFamily::LlamaPrism,
        version: "prism-b12232-f702476",
        os: "linux",
        arch: "x86_64",
        backend: AcceleratorBackend::CpuX86Avx2,
        archive_name: "llama-prism-b12232-f702476-bin-ubuntu-x64.tar.gz",
        url: "https://github.com/PrismML-Eng/llama.cpp/releases/download/prism-b12232-f702476/llama-prism-b12232-f702476-bin-ubuntu-x64.tar.gz",
        sha256: "c768a086d35baebcd836c68d4eeecf12c5221b6c6123aeed3c8d9b15e9dedbea",
        size_bytes: 19_834_002,
    },
    RuntimePackSpec {
        family: RuntimeFamily::LlamaPrism,
        version: "prism-b12232-f702476",
        os: "linux",
        arch: "aarch64",
        backend: AcceleratorBackend::CpuArm64Neon,
        archive_name: "llama-prism-b12232-f702476-bin-ubuntu-arm64.tar.gz",
        url: "https://github.com/PrismML-Eng/llama.cpp/releases/download/prism-b12232-f702476/llama-prism-b12232-f702476-bin-ubuntu-arm64.tar.gz",
        sha256: "fd96b0a238c8efe51abfe1f27d025d83db80583761efa860c2ac3faab5f0b3de",
        size_bytes: 15_091_998,
    },
    RuntimePackSpec {
        family: RuntimeFamily::LlamaPrism,
        version: "prism-b12232-f702476",
        os: "linux",
        arch: "x86_64",
        backend: AcceleratorBackend::AmdRocmHip,
        archive_name: "llama-prism-b12232-f702476-bin-ubuntu-rocm-7.2-x64.tar.gz",
        url: "https://github.com/PrismML-Eng/llama.cpp/releases/download/prism-b12232-f702476/llama-prism-b12232-f702476-bin-ubuntu-rocm-7.2-x64.tar.gz",
        sha256: "ed844aa3c0842e7b4db102256d24c8c25fe8c6f52e3826a353ed3812eadf8385",
        size_bytes: 206_404_062,
    },
    RuntimePackSpec {
        family: RuntimeFamily::LlamaPrism,
        version: "prism-b12232-f702476",
        os: "linux",
        arch: "x86_64",
        backend: AcceleratorBackend::Vulkan,
        archive_name: "llama-prism-b12232-f702476-bin-ubuntu-vulkan-x64.tar.gz",
        url: "https://github.com/PrismML-Eng/llama.cpp/releases/download/prism-b12232-f702476/llama-prism-b12232-f702476-bin-ubuntu-vulkan-x64.tar.gz",
        sha256: "c65f0134336b8c60cf18998cfd5ac0dd863340e756bcf9ed255c3e463d64f263",
        size_bytes: 34_017_697,
    },
    RuntimePackSpec {
        family: RuntimeFamily::LlamaPrism,
        version: "prism-b12232-f702476",
        os: "linux",
        arch: "aarch64",
        backend: AcceleratorBackend::Vulkan,
        archive_name: "llama-prism-b12232-f702476-bin-ubuntu-vulkan-arm64.tar.gz",
        url: "https://github.com/PrismML-Eng/llama.cpp/releases/download/prism-b12232-f702476/llama-prism-b12232-f702476-bin-ubuntu-vulkan-arm64.tar.gz",
        sha256: "4d5f0f3610fc6373990949a804a97bd6f44c01a2fd19c59f13738fecf9fcf028",
        size_bytes: 26_235_315,
    },
    RuntimePackSpec {
        family: RuntimeFamily::LlamaPrism,
        version: "prism-b12232-f702476",
        os: "windows",
        arch: "x86_64",
        backend: AcceleratorBackend::CpuX86Avx2,
        archive_name: "llama-prism-b12232-f702476-bin-win-cpu-x64.zip",
        url: "https://github.com/PrismML-Eng/llama.cpp/releases/download/prism-b12232-f702476/llama-prism-b12232-f702476-bin-win-cpu-x64.zip",
        sha256: "0d130c303efab5a3703695357ba92946024f97df91701616c56879fe7f50c022",
        size_bytes: 21_709_114,
    },
    RuntimePackSpec {
        family: RuntimeFamily::LlamaPrism,
        version: "prism-b12232-f702476",
        os: "windows",
        arch: "aarch64",
        backend: AcceleratorBackend::CpuArm64Neon,
        archive_name: "llama-prism-b12232-f702476-bin-win-cpu-arm64.zip",
        url: "https://github.com/PrismML-Eng/llama.cpp/releases/download/prism-b12232-f702476/llama-prism-b12232-f702476-bin-win-cpu-arm64.zip",
        sha256: "b3a0d5ccc6ec11d1cd1cfec5f2ee9738660ae6a7bf5d4d8e54557f779ac3d970",
        size_bytes: 13_517_237,
    },
    RuntimePackSpec {
        family: RuntimeFamily::LlamaPrism,
        version: "prism-b12232-f702476",
        os: "windows",
        arch: "x86_64",
        backend: AcceleratorBackend::NvidiaCuda,
        archive_name: "llama-prism-b12232-f702476-bin-win-cuda-12.4-x64.zip",
        url: "https://github.com/PrismML-Eng/llama.cpp/releases/download/prism-b12232-f702476/llama-prism-b12232-f702476-bin-win-cuda-12.4-x64.zip",
        sha256: "b8fc8ed66a77b946792c03d388df1f935acd292d59c8568468ea38d1f457b499",
        size_bytes: 345_008_231,
    },
    RuntimePackSpec {
        family: RuntimeFamily::LlamaPrism,
        version: "prism-b12232-f702476",
        os: "windows",
        arch: "x86_64",
        backend: AcceleratorBackend::AmdRocmHip,
        archive_name: "llama-prism-b12232-f702476-bin-win-hip-radeon-x64.zip",
        url: "https://github.com/PrismML-Eng/llama.cpp/releases/download/prism-b12232-f702476/llama-prism-b12232-f702476-bin-win-hip-radeon-x64.zip",
        sha256: "c897c13c16884129a4d89583adf8ef609d45fdc32b023b0392623ae3f5df1ddf",
        size_bytes: 387_893_302,
    },
    RuntimePackSpec {
        family: RuntimeFamily::LlamaPrism,
        version: "prism-b12232-f702476",
        os: "windows",
        arch: "x86_64",
        backend: AcceleratorBackend::Vulkan,
        archive_name: "llama-prism-b12232-f702476-bin-win-vulkan-x64.zip",
        url: "https://github.com/PrismML-Eng/llama.cpp/releases/download/prism-b12232-f702476/llama-prism-b12232-f702476-bin-win-vulkan-x64.zip",
        sha256: "9c9799c56a5290079fe0b40be79278eb54ba2c07392a33e1f67dd3df6f3ffcfc",
        size_bytes: 28_904_782,
    },
    // ========================================================================
    // 3. MIT Niko1221/Strata strata-inkling v0.2.23 (High-speed Inkling-2-Mini)
    // ========================================================================
    RuntimePackSpec {
        family: RuntimeFamily::StrataInkling,
        version: "0.1.70",
        os: "macos",
        arch: "aarch64",
        backend: AcceleratorBackend::AppleMetal,
        archive_name: "strata-inkling-0.1.70-macos-arm64-metal.tar.gz",
        url: "https://github.com/Niko1221/Strata/releases/download/v0.2.23/strata-inkling-0.1.70-macos-arm64-metal.tar.gz",
        sha256: "11d603ca351d04a2b88ae36e53e1b377ee3a661c1bfb75cdf8e4baf87d2f4900",
        size_bytes: 1_019_281,
    },
    RuntimePackSpec {
        family: RuntimeFamily::StrataInkling,
        version: "0.1.71",
        os: "linux",
        arch: "x86_64",
        backend: AcceleratorBackend::NvidiaCuda,
        archive_name: "strata-inkling-0.1.71-linux-x86_64-cuda-cuda12.tar.gz",
        url: "https://github.com/Niko1221/Strata/releases/download/v0.2.23/strata-inkling-0.1.71-linux-x86_64-cuda-cuda12.tar.gz",
        sha256: "8b728c05677bd04169f5ff48a46b2938c15c7b76d8dba666ade3b18c52f9f2ba",
        size_bytes: 663_455_746,
    },
    RuntimePackSpec {
        family: RuntimeFamily::StrataInkling,
        version: "0.1.71",
        os: "linux",
        arch: "aarch64",
        backend: AcceleratorBackend::NvidiaCuda,
        archive_name: "strata-inkling-0.1.71-linux-aarch64-cuda-cuda13.tar.gz",
        url: "https://github.com/Niko1221/Strata/releases/download/v0.2.23/strata-inkling-0.1.71-linux-aarch64-cuda-cuda13.tar.gz",
        sha256: "4e1a7e17e7f900a3170efa017f07a98cd4262a3a06d8063d58fa3be4c6280c50",
        size_bytes: 547_023_324,
    },
    RuntimePackSpec {
        family: RuntimeFamily::StrataInkling,
        version: "0.1.70",
        os: "linux",
        arch: "x86_64",
        backend: AcceleratorBackend::AmdRocmHip,
        archive_name: "strata-inkling-0.1.70-linux-x86_64-hip-rx9070.tar.gz",
        url: "https://github.com/Niko1221/Strata/releases/download/v0.2.23/strata-inkling-0.1.70-linux-x86_64-hip-rx9070.tar.gz",
        sha256: "83d2e864533592dafa50915bf7115211d731be1463810a66495a83f3310bf01f",
        size_bytes: 95_133_994,
    },
    RuntimePackSpec {
        family: RuntimeFamily::StrataInkling,
        version: "0.1.71",
        os: "windows",
        arch: "x86_64",
        backend: AcceleratorBackend::NvidiaCuda,
        archive_name: "strata-inkling-0.1.71-windows-x86_64-cuda-cuda12.tar.gz",
        url: "https://github.com/Niko1221/Strata/releases/download/v0.2.23/strata-inkling-0.1.71-windows-x86_64-cuda-cuda12.tar.gz",
        sha256: "e29f37f3ce3ca2a38cbb6f19f988de63e30246961b1df46ca5211d444ab5605e",
        size_bytes: 636_148_879,
    },
    RuntimePackSpec {
        family: RuntimeFamily::StrataInkling,
        version: "0.1.70",
        os: "windows",
        arch: "x86_64",
        backend: AcceleratorBackend::AmdRocmHip,
        archive_name: "strata-inkling-0.1.70-windows-x86_64-hip-rx9070.tar.gz",
        url: "https://github.com/Niko1221/Strata/releases/download/v0.2.23/strata-inkling-0.1.70-windows-x86_64-hip-rx9070.tar.gz",
        sha256: "bb2736b23499293ac12e64f81fbb18d72273a5878427fd037b0c9d30af31af9e",
        size_bytes: 52_825_157,
    },
];

/// Find the best matching [`RuntimePackSpec`] for `(family, os, arch, preferred)`,
/// allowing a Vulkan fallback ONLY when `vulkan_available` is true (so headless
/// CUDA/ROCm containers without `libvulkan` fall back cleanly to CPU instead of
/// crashing on startup).
pub fn select_runtime_pack_with_vulkan(
    family: RuntimeFamily,
    os: &str,
    arch: &str,
    preferred: AcceleratorBackend,
    vulkan_available: bool,
) -> Option<&'static RuntimePackSpec> {
    if let Some(exact) = RUNTIME_PACKS.iter().find(|p| {
        p.family == family
            && p.os.eq_ignore_ascii_case(os)
            && p.arch.eq_ignore_ascii_case(arch)
            && p.backend == preferred
    }) {
        return Some(exact);
    }
    if preferred.is_gpu() && vulkan_available {
        if let Some(vk) = RUNTIME_PACKS.iter().find(|p| {
            p.family == family
                && p.os.eq_ignore_ascii_case(os)
                && p.arch.eq_ignore_ascii_case(arch)
                && p.backend == AcceleratorBackend::Vulkan
        }) {
            return Some(vk);
        }
    }
    RUNTIME_PACKS.iter().find(|p| {
        p.family == family
            && p.os.eq_ignore_ascii_case(os)
            && p.arch.eq_ignore_ascii_case(arch)
            && !p.backend.is_gpu()
    })
}

/// Find the best matching [`RuntimePackSpec`] for `(family, os, arch, preferred)`.
/// Without a [`HardwareProfile`], Vulkan is only selected when `preferred` is
/// already [`AcceleratorBackend::Vulkan`]; use [`select_runtime_pack_with_vulkan`]
/// when `hw.vulkan_available` is known, or [`select_runtime_pack_for_hardware`]
/// when `hw.cuda_driver_version` is also available.
pub fn select_runtime_pack(
    family: RuntimeFamily,
    os: &str,
    arch: &str,
    preferred: AcceleratorBackend,
) -> Option<&'static RuntimePackSpec> {
    select_runtime_pack_with_vulkan(
        family,
        os,
        arch,
        preferred,
        preferred == AcceleratorBackend::Vulkan,
    )
}

fn parse_cuda_minor_after_major(lower: &str, major: u32) -> Option<(u32, u32)> {
    for prefix in [format!("cuda-{major}."), format!("cuda{major}.")] {
        if let Some((_, rest)) = lower.split_once(&prefix) {
            let digits: String = rest.chars().take_while(|c| c.is_ascii_digit()).collect();
            if let Ok(min) = digits.parse::<u32>() {
                return Some((major, min));
            }
        }
    }
    None
}

/// Parse the minimum required NVIDIA CUDA driver version `(major, minor)` for a
/// prebuilt [`AcceleratorBackend::NvidiaCuda`] runtime pack (`None` for non-CUDA packs).
pub fn min_cuda_version_for_pack(pack: &RuntimePackSpec) -> Option<(u32, u32)> {
    if pack.backend != AcceleratorBackend::NvidiaCuda {
        return None;
    }
    let lower = pack.archive_name.to_ascii_lowercase();
    if lower.contains("cuda-13.5") || lower.contains("cuda13.5") {
        Some((13, 5))
    } else if let Some(ver) = parse_cuda_minor_after_major(&lower, 13) {
        Some(ver)
    } else if lower.contains("cuda-13") || lower.contains("cuda13") {
        Some((13, 0))
    } else if lower.contains("cuda-12.8") || lower.contains("cuda12.8") {
        Some((12, 8))
    } else if lower.contains("cuda-12.4") || lower.contains("cuda12.4") {
        Some((12, 4))
    } else if let Some(ver) = parse_cuda_minor_after_major(&lower, 12) {
        Some(ver)
    } else {
        Some((12, 0))
    }
}

/// Select the best [`RuntimePackSpec`] for `(family, hw, preferred)`, guarding
/// against CUDA driver version mismatches (`CUDA driver version is insufficient`).
///
/// When `preferred == AcceleratorBackend::NvidiaCuda` and `hw.cuda_driver_version`
/// is unmeasured (`None`) or older than `min_cuda_version_for_pack(pack)`, refuses
/// the prebuilt CUDA archive and routes cleanly to `Vulkan` (when
/// `hw.vulkan_available`) or the host CPU pack, returning an honest diagnostic note
/// alongside the selected pack.
pub fn select_runtime_pack_for_hardware(
    family: RuntimeFamily,
    hw: &HardwareProfile,
    preferred: AcceleratorBackend,
) -> (Option<&'static RuntimePackSpec>, Option<String>) {
    if preferred == AcceleratorBackend::NvidiaCuda {
        let cuda_candidates: Vec<&'static RuntimePackSpec> = RUNTIME_PACKS
            .iter()
            .filter(|p| {
                p.family == family
                    && p.os.eq_ignore_ascii_case(&hw.os)
                    && p.arch.eq_ignore_ascii_case(&hw.arch)
                    && p.backend == AcceleratorBackend::NvidiaCuda
            })
            .collect();

        if !cuda_candidates.is_empty() {
            if let Some(driver_ver) = hw.cuda_driver_version {
                if let Some(&compat) = cuda_candidates
                    .iter()
                    .find(|p| min_cuda_version_for_pack(p).is_none_or(|req| driver_ver >= req))
                {
                    return (Some(compat), None);
                }

                let incompat = cuda_candidates[0];
                let (req_maj, req_min) = min_cuda_version_for_pack(incompat).unwrap_or((12, 0));
                if hw.vulkan_available {
                    if let Some(vk) = RUNTIME_PACKS.iter().find(|p| {
                        p.family == family
                            && p.os.eq_ignore_ascii_case(&hw.os)
                            && p.arch.eq_ignore_ascii_case(&hw.arch)
                            && p.backend == AcceleratorBackend::Vulkan
                    }) {
                        let note = format!(
                            "CUDA driver {}.{} is older than prebuilt pack requirement CUDA {}.{}; routing to {} ({})",
                            driver_ver.0,
                            driver_ver.1,
                            req_maj,
                            req_min,
                            vk.backend.as_str(),
                            incompat.archive_name,
                        );
                        return (Some(vk), Some(note));
                    }
                }

                let cpu_pack = RUNTIME_PACKS.iter().find(|p| {
                    p.family == family
                        && p.os.eq_ignore_ascii_case(&hw.os)
                        && p.arch.eq_ignore_ascii_case(&hw.arch)
                        && !p.backend.is_gpu()
                });
                let fallback_label = cpu_pack
                    .map(|p| p.backend.as_str())
                    .unwrap_or(match family {
                        RuntimeFamily::StrataInkling => "llama-upstream",
                        _ => hw.cpu_backend().as_str(),
                    });
                let note = format!(
                    "CUDA driver {}.{} is older than prebuilt pack requirement CUDA {}.{}; routing to {} ({})",
                    driver_ver.0,
                    driver_ver.1,
                    req_maj,
                    req_min,
                    fallback_label,
                    incompat.archive_name,
                );
                return (cpu_pack, Some(note));
            }

            let skipped = cuda_candidates[0];
            let (req_maj, req_min) = min_cuda_version_for_pack(skipped).unwrap_or((12, 0));
            if hw.vulkan_available {
                if let Some(vk) = RUNTIME_PACKS.iter().find(|p| {
                    p.family == family
                        && p.os.eq_ignore_ascii_case(&hw.os)
                        && p.arch.eq_ignore_ascii_case(&hw.arch)
                        && p.backend == AcceleratorBackend::Vulkan
                }) {
                    let note = format!(
                        "CUDA driver version is unmeasured (None); refusing prebuilt CUDA {}.{} pack ({}) and routing to {}",
                        req_maj,
                        req_min,
                        skipped.archive_name,
                        vk.backend.as_str(),
                    );
                    return (Some(vk), Some(note));
                }
            }
            let cpu_pack = RUNTIME_PACKS.iter().find(|p| {
                p.family == family
                    && p.os.eq_ignore_ascii_case(&hw.os)
                    && p.arch.eq_ignore_ascii_case(&hw.arch)
                    && !p.backend.is_gpu()
            });
            let fallback_label = cpu_pack
                .map(|p| p.backend.as_str())
                .unwrap_or(match family {
                    RuntimeFamily::StrataInkling => "llama-upstream",
                    _ => hw.cpu_backend().as_str(),
                });
            let note = format!(
                "CUDA driver version is unmeasured (None); refusing prebuilt CUDA {}.{} pack ({}) and routing to {}",
                req_maj,
                req_min,
                skipped.archive_name,
                fallback_label,
            );
            return (cpu_pack, Some(note));
        }
    }

    (
        select_runtime_pack_with_vulkan(family, &hw.os, &hw.arch, preferred, hw.vulkan_available),
        None,
    )
}

/// Parse a `(major, minor)` CUDA Toolkit version from an env var name such as
/// `CUDA_PATH_V12_8` or a toolkit directory path (`v12.4`, `cuda-12.8`, `cuda12`).
pub(crate) fn parse_cuda_toolkit_version_hint(
    var_name: Option<&str>,
    toolkit_root: &Path,
) -> Option<(u32, u32)> {
    if let Some(name) = var_name {
        let upper = name.trim().to_ascii_uppercase();
        if let Some(rest) = upper.strip_prefix("CUDA_PATH_V") {
            let mut parts = rest.split('_');
            if let Some(maj) = parts.next().and_then(|s| s.parse::<u32>().ok()) {
                let min = parts
                    .next()
                    .and_then(|s| s.parse::<u32>().ok())
                    .unwrap_or(0);
                return Some((maj, min));
            }
        }
    }

    for candidate_path in [
        Some(toolkit_root.to_path_buf()),
        std::fs::canonicalize(toolkit_root).ok(),
    ]
    .into_iter()
    .flatten()
    {
        for comp in candidate_path.components().rev() {
            let raw = comp.as_os_str().to_string_lossy().to_ascii_lowercase();
            let ver_tail = raw
                .strip_prefix("cuda-")
                .or_else(|| raw.strip_prefix("cuda"))
                .or_else(|| raw.strip_prefix('v'));
            if let Some(tail) = ver_tail.filter(|t| t.starts_with(|c: char| c.is_ascii_digit())) {
                let mut parts = tail.split(['.', '_', '-']);
                if let Some(maj) = parts.next().and_then(|s| s.parse::<u32>().ok()) {
                    if (8..=30).contains(&maj) {
                        let min = parts
                            .next()
                            .and_then(|s| s.parse::<u32>().ok())
                            .unwrap_or(0);
                        return Some((maj, min));
                    }
                }
            }
        }
    }
    None
}

fn dir_contains_cudart_for_major(dir: &Path, req_major: u32) -> bool {
    let Ok(entries) = std::fs::read_dir(dir) else {
        return false;
    };
    let win_prefix = format!("cudart64_{req_major}");
    let unix_exact = format!("libcudart.so.{req_major}");
    let unix_prefix = format!("libcudart.so.{req_major}.");
    for entry in entries.flatten() {
        let fname = entry.file_name().to_string_lossy().to_ascii_lowercase();
        if (fname.starts_with(&win_prefix) && fname.ends_with(".dll"))
            || fname == unix_exact
            || fname.starts_with(&unix_prefix)
        {
            return true;
        }
    }
    false
}

fn toolkit_runtime_subdirs(target_os: &str, root: &Path) -> Vec<PathBuf> {
    let mut out = Vec::new();
    if target_os.eq_ignore_ascii_case("windows") {
        if root
            .file_name()
            .and_then(|n| n.to_str())
            .is_some_and(|n| n.eq_ignore_ascii_case("bin"))
            && root.is_dir()
        {
            out.push(root.to_path_buf());
            let x64 = root.join("x64");
            if x64.is_dir() {
                out.push(x64);
            }
        } else {
            let bin = root.join("bin");
            if bin.is_dir() {
                out.push(bin.clone());
                let x64 = bin.join("x64");
                if x64.is_dir() {
                    out.push(x64);
                }
            }
        }
    } else {
        for rel in [
            "lib64",
            "targets/x86_64-linux/lib",
            "targets/sbsa-linux/lib",
            "targets/aarch64-linux/lib",
            "lib",
        ] {
            let sub = root.join(rel);
            if sub.is_dir() {
                out.push(sub);
            }
        }
    }
    out
}

pub(crate) fn discover_cuda_toolkit_lib_dirs_from_sources(
    target_os: &str,
    min_major: Option<u32>,
    env_roots: &[(String, PathBuf)],
    standard_parent_dirs: &[PathBuf],
) -> Vec<PathBuf> {
    let mut candidate_roots: Vec<(Option<String>, PathBuf)> = env_roots
        .iter()
        .map(|(k, p)| (Some(k.clone()), p.clone()))
        .collect();

    let is_win = target_os.eq_ignore_ascii_case("windows");
    for parent in standard_parent_dirs {
        let Ok(entries) = std::fs::read_dir(parent) else {
            continue;
        };
        for entry in entries.flatten() {
            let path = entry.path();
            if !path.is_dir() {
                continue;
            }
            let lower = entry.file_name().to_string_lossy().to_ascii_lowercase();
            let looks_like_cuda = if is_win {
                lower.starts_with('v') || lower.starts_with("cuda")
            } else {
                lower == "cuda" || lower.starts_with("cuda-") || lower.starts_with("cuda1")
            };
            if looks_like_cuda {
                candidate_roots.push((None, path));
            }
        }
    }

    // Score each existing runtime lib/bin dir as `((major, minor, from_env_priority), PathBuf)`.
    let mut scored: Vec<((u32, u32, u8), PathBuf)> = Vec::new();
    for (idx, (var_name, root)) in candidate_roots.into_iter().enumerate() {
        let ver_hint = parse_cuda_toolkit_version_hint(var_name.as_deref(), &root);
        let env_prio = u8::from(var_name.is_some());
        let subdirs = toolkit_runtime_subdirs(target_os, &root);
        for lib_dir in subdirs {
            if !lib_dir.is_absolute() {
                continue;
            }
            match (min_major, ver_hint) {
                (Some(req_maj), Some((maj, min))) => {
                    if maj == req_maj {
                        scored.push(((maj, min, env_prio), lib_dir));
                    }
                }
                (Some(req_maj), None) => {
                    if dir_contains_cudart_for_major(&lib_dir, req_maj) {
                        scored.push(((req_maj, 0, env_prio), lib_dir));
                    }
                }
                (None, Some((maj, min))) => {
                    scored.push(((maj, min, env_prio), lib_dir));
                }
                (None, None) => {
                    let _ = idx;
                    scored.push(((0, 0, env_prio), lib_dir));
                }
            }
        }
    }

    scored.sort_by_key(|entry| std::cmp::Reverse(entry.0));

    let mut deduped = Vec::new();
    let mut seen = HashSet::new();
    for (_, path) in scored {
        let key = if is_win {
            path.to_string_lossy().to_ascii_lowercase()
        } else {
            path.to_string_lossy().into_owned()
        };
        if seen.insert(key) {
            deduped.push(path);
        }
    }
    deduped
}

/// Discover installed NVIDIA CUDA Toolkit runtime library directories (`bin` on
/// Windows, `lib64`/`targets/*/lib` on Linux) matching `min_major` (e.g. `Some(12)`
/// for `cuda-12.*` packs) across `CUDA_PATH`, `CUDA_HOME`, `CUDA_PATH_V*`,
/// `C:\Program Files\NVIDIA GPU Computing Toolkit\CUDA\v*`, and `/usr/local/cuda*`.
pub fn discover_cuda_toolkit_lib_dirs(min_major: Option<u32>) -> Vec<PathBuf> {
    let mut env_roots: Vec<(String, PathBuf)> = Vec::new();
    for key in ["CUDA_PATH", "CUDA_HOME"] {
        if let Some(val) = std::env::var_os(key) {
            let trimmed = val.to_string_lossy().trim().to_string();
            if !trimmed.is_empty() {
                env_roots.push((key.to_string(), PathBuf::from(trimmed)));
            }
        }
    }
    let mut versioned_vars: Vec<(String, PathBuf)> = std::env::vars_os()
        .filter_map(|(k, v)| {
            let ks = k.to_string_lossy().into_owned();
            if ks.to_ascii_uppercase().starts_with("CUDA_PATH_V") {
                let vs = v.to_string_lossy().trim().to_string();
                if !vs.is_empty() {
                    return Some((ks, PathBuf::from(vs)));
                }
            }
            None
        })
        .collect();
    versioned_vars.sort_by(|a, b| a.0.cmp(&b.0));
    env_roots.extend(versioned_vars);

    let mut standard_parents: Vec<PathBuf> = Vec::new();
    if cfg!(windows) {
        if let Some(pf) = std::env::var_os("ProgramFiles") {
            standard_parents.push(
                PathBuf::from(pf)
                    .join("NVIDIA GPU Computing Toolkit")
                    .join("CUDA"),
            );
        }
        let default_win = PathBuf::from(r"C:\Program Files\NVIDIA GPU Computing Toolkit\CUDA");
        if !standard_parents.contains(&default_win) {
            standard_parents.push(default_win);
        }
    } else if cfg!(target_os = "linux") {
        standard_parents.push(PathBuf::from("/usr/local"));
    }

    discover_cuda_toolkit_lib_dirs_from_sources(
        std::env::consts::OS,
        min_major,
        &env_roots,
        &standard_parents,
    )
}

fn is_abs_path_for_sep(path: &Path, sep: char) -> bool {
    if sep == ':' {
        return path.to_string_lossy().starts_with('/');
    }
    if path.is_absolute() {
        return true;
    }
    if sep == ';' {
        let b = path.to_string_lossy();
        let bytes = b.as_bytes();
        return bytes.len() >= 3
            && bytes[0].is_ascii_alphabetic()
            && bytes[1] == b':'
            && (bytes[2] == b'\\' || bytes[2] == b'/');
    }
    false
}

/// Safely append discovered absolute library/bin directories to an existing
/// `PATH` (`;`) or `LD_LIBRARY_PATH` (`:`) value, stripping empty segments so
/// Linux `ld.so` never interprets a leading/trailing `:` as `.` (CWD).
pub(crate) fn append_env_search_paths(
    existing: Option<&str>,
    extra_dirs: &[PathBuf],
    sep: char,
) -> Option<String> {
    if extra_dirs.is_empty() {
        return None;
    }
    let mut parts: Vec<String> = Vec::new();
    let mut seen: HashSet<String> = HashSet::new();

    if let Some(raw) = existing {
        for seg in raw.split(sep) {
            let trimmed = seg.trim();
            if trimmed.is_empty() {
                continue;
            }
            let key = if sep == ';' {
                trimmed.to_ascii_lowercase()
            } else {
                trimmed.to_string()
            };
            if seen.insert(key) {
                parts.push(trimmed.to_string());
            }
        }
    }

    let before_len = parts.len();
    for dir in extra_dirs {
        if !is_abs_path_for_sep(dir, sep) {
            continue;
        }
        let s = dir.to_string_lossy();
        let trimmed = s.trim();
        if trimmed.is_empty() || trimmed.contains(sep) {
            continue;
        }
        let key = if sep == ';' {
            trimmed.to_ascii_lowercase()
        } else {
            trimmed.to_string()
        };
        if seen.insert(key) {
            parts.push(trimmed.to_string());
        }
    }

    if parts.len() == before_len {
        return None;
    }
    let mut sep_buf = [0u8; 4];
    Some(parts.join(sep.encode_utf8(&mut sep_buf)))
}

/// Complete execution plan produced by Selfware's engine router before spawning
/// any local inference backend.
#[derive(Debug, Clone, PartialEq, Eq, Serialize)]
pub struct EngineExecutionPlan {
    pub model_id: String,
    pub family: RuntimeFamily,
    pub backend: AcceleratorBackend,
    pub runtime_pack: Option<RuntimePackSpec>,
    pub context_length: usize,
    pub kv_dtype: KvCacheDtype,
    pub gpu_layers: u32,
    pub swa_full: bool,
    pub server_args: Vec<String>,
    pub extra_env: Vec<(String, String)>,
    pub notes: Vec<String>,
}

/// Choose the exact runtime family (`LlamaUpstream`, `LlamaPrism`, or optional
/// `StrataInkling`), accelerator pack, CLI flags, and env vars for a cohort
/// model and host [`HardwareProfile`].
pub fn plan_cohort_execution(
    model_id: &str,
    model_path: &Path,
    port: u16,
    ctx_size: usize,
    hw: &HardwareProfile,
    preflight: Option<&GgufPreflight>,
    prefer_strata_ipc: bool,
) -> Result<EngineExecutionPlan> {
    let lower = model_id.trim().to_ascii_lowercase();
    let is_bonsai = lower.contains("bonsai")
        || lower.contains("ptq1")
        || preflight.is_some_and(GgufPreflight::requires_prism_runtime);
    let is_inkling =
        lower.contains("inkling") || preflight.is_some_and(GgufPreflight::is_inkling2_loop);

    if ctx_size == 0 {
        bail!(
            "cannot plan cohort execution for `{model_id}` with zero context window (`ctx_size == 0`)"
        );
    }
    let effective_ctx = ctx_size;

    let kv_dtype = if is_bonsai {
        if effective_ctx > 32_768 {
            KvCacheDtype::Q4_0
        } else if effective_ctx > 16_384 {
            KvCacheDtype::Q8_0
        } else {
            KvCacheDtype::F16
        }
    } else if is_inkling {
        if effective_ctx > 65_536 {
            KvCacheDtype::Q4_0
        } else {
            KvCacheDtype::Q8_0
        }
    } else if effective_ctx > 131_072 {
        KvCacheDtype::Q4_0
    } else {
        KvCacheDtype::Q8_0
    };

    let tight_vram = hw
        .primary_gpu()
        .is_some_and(|g| !g.unified_memory && g.vram_total_mb <= 12_500);
    let ubatch_for_budget = if is_bonsai {
        512
    } else if is_inkling {
        if tight_vram {
            96
        } else {
            512
        }
    } else {
        128
    };
    let swa_full = !is_inkling;

    let spec_req_mb = crate::boot::model::find_boot_model_spec(model_id)
        .map(|spec| crate::boot::model::required_ram_mb_for_spec(spec, effective_ctx));
    let pf_req_mb = preflight.map(|pf| {
        pf.estimate_memory_budget(effective_ctx, kv_dtype, 1, swa_full, ubatch_for_budget)
            .gpu_vram_mib()
    });
    let required_accel_mb = match (spec_req_mb, pf_req_mb) {
        (Some(s), Some(p)) => s.max(p),
        (Some(s), None) => s,
        (None, Some(p)) => p,
        (None, None) if is_inkling => 10_900,
        (None, None) if is_bonsai => 7_600,
        (None, None) => 1_580,
    };

    let preferred_backend = hw.preferred_backend();
    let gpu_offload_fits = hw.can_offload_gpu_memory(required_accel_mb);
    let mut notes = Vec::new();

    let family = if is_bonsai {
        RuntimeFamily::LlamaPrism
    } else if is_inkling && prefer_strata_ipc && gpu_offload_fits {
        let (strata_pack, strata_note) =
            select_runtime_pack_for_hardware(RuntimeFamily::StrataInkling, hw, preferred_backend);
        if strata_pack.is_some() {
            if let Some(note) = strata_note {
                notes.push(note);
            }
            RuntimeFamily::StrataInkling
        } else {
            if let Some(note) = strata_note {
                notes.push(note);
            }
            RuntimeFamily::LlamaUpstream
        }
    } else {
        RuntimeFamily::LlamaUpstream
    };

    let (pack, effective_backend, gpu_layers) = if gpu_offload_fits {
        let (selected_ref, pack_note) =
            select_runtime_pack_for_hardware(family, hw, preferred_backend);
        let cuda_rejected = pack_note.is_some();
        if family != RuntimeFamily::StrataInkling {
            if let Some(note) = pack_note {
                notes.push(note);
            }
        }
        let selected = selected_ref.copied();
        let backend = selected.map(|p| p.backend).unwrap_or_else(|| {
            if cuda_rejected {
                hw.cpu_backend()
            } else {
                preferred_backend
            }
        });
        let layers = if backend.is_gpu() { 99 } else { 0 };
        (selected, backend, layers)
    } else {
        let cpu_backend = hw.cpu_backend();
        let cpu_pack =
            select_runtime_pack_with_vulkan(family, &hw.os, &hw.arch, cpu_backend, false).copied();
        let selected = cpu_pack.or_else(|| {
            select_runtime_pack_for_hardware(family, hw, preferred_backend)
                .0
                .copied()
        });
        let backend = cpu_pack.map(|p| p.backend).unwrap_or(cpu_backend);
        if preferred_backend.is_gpu() {
            let accel_mem_mb = hw.effective_accelerator_memory_mb();
            notes.push(format!(
                "Accelerator memory ({accel_mem_mb} MiB usable) is below {required_accel_mb} MiB required for full GPU offload of `{model_id}` at {effective_ctx} ctx; routing to CPU execution (gpu_layers=0)"
            ));
        }
        (selected, backend, 0)
    };

    let mut extra_env = Vec::new();
    let mut args = Vec::new();

    if effective_backend == AcceleratorBackend::NvidiaCuda
        && hw.os.eq_ignore_ascii_case(std::env::consts::OS)
    {
        let req_major = pack
            .as_ref()
            .and_then(min_cuda_version_for_pack)
            .map(|(maj, _)| maj);
        let toolkit_dirs = discover_cuda_toolkit_lib_dirs(req_major);
        if !toolkit_dirs.is_empty() {
            if hw.os.eq_ignore_ascii_case("windows") {
                let existing = std::env::var("PATH").ok();
                if let Some(merged) =
                    append_env_search_paths(existing.as_deref(), &toolkit_dirs, ';')
                {
                    extra_env.push(("PATH".into(), merged));
                    notes.push(format!(
                        "Appended {} CUDA Toolkit runtime bin dir(s) to PATH for side-by-side CUDA compatibility",
                        toolkit_dirs.len()
                    ));
                }
            } else if hw.os.eq_ignore_ascii_case("linux") {
                let existing = std::env::var("LD_LIBRARY_PATH").ok();
                if let Some(merged) =
                    append_env_search_paths(existing.as_deref(), &toolkit_dirs, ':')
                {
                    extra_env.push(("LD_LIBRARY_PATH".into(), merged));
                    notes.push(format!(
                        "Appended {} CUDA Toolkit runtime lib dir(s) to LD_LIBRARY_PATH for side-by-side CUDA compatibility",
                        toolkit_dirs.len()
                    ));
                }
            }
        }
    }

    if family == RuntimeFamily::StrataInkling {
        let kv_mode = if effective_backend == AcceleratorBackend::AppleMetal {
            // Live-verified on `strata-inkling 0.1.70` macOS Metal: `--kv k8v4`/`k8v8`
            // exits 1 (`not supported on the Metal backend; use --kv fp8 or fp16`).
            match kv_dtype {
                KvCacheDtype::F16 => "fp16",
                KvCacheDtype::Q8_0 | KvCacheDtype::Q4_0 => "fp8",
            }
        } else {
            match kv_dtype {
                KvCacheDtype::F16 => "fp16",
                KvCacheDtype::Q8_0 => "k8v8",
                KvCacheDtype::Q4_0 => "k8v4",
            }
        };
        args.extend([
            "--serve".into(),
            "--native".into(),
            model_path.to_string_lossy().into_owned(),
            "--max-context".into(),
            effective_ctx.to_string(),
            "--kv".into(),
            kv_mode.into(),
        ]);
        if effective_backend == AcceleratorBackend::NvidiaCuda
            && hw.nvidia_gpus_indexed().len() >= 2
        {
            if let Some(best_ord) = hw.best_single_nvidia_gpu_for(required_accel_mb) {
                if best_ord > 0 {
                    extra_env.push(("CUDA_VISIBLE_DEVICES".into(), best_ord.to_string()));
                    notes.push(format!(
                        "Multi-GPU CUDA host: pinning Strata IPC onto CUDA device #{best_ord} via CUDA_VISIBLE_DEVICES={best_ord}"
                    ));
                }
            }
        }
        notes.push(
            "Using MIT Strata `strata-inkling --serve` stdin/stdout IPC (3-tier MoE cache)".into(),
        );
    } else {
        args.extend([
            "-m".into(),
            model_path.to_string_lossy().into_owned(),
            "--alias".into(),
            model_id.to_string(),
            "--host".into(),
            "127.0.0.1".into(),
            "--port".into(),
            port.to_string(),
            "-np".into(),
            "1".into(),
            "-fa".into(),
            "on".into(),
            "-c".into(),
            effective_ctx.to_string(),
            "-ctk".into(),
            kv_dtype.as_llama_flag().into(),
            "-ctv".into(),
            kv_dtype.as_llama_flag().into(),
            "--jinja".into(),
        ]);

        if gpu_layers > 0 {
            args.push("-ngl".into());
            args.push(gpu_layers.to_string());

            let nvidia_gpus = hw.nvidia_gpus_indexed();
            let can_use_nvidia_ordinals = effective_backend == AcceleratorBackend::NvidiaCuda
                || (preferred_backend == AcceleratorBackend::NvidiaCuda
                    && effective_backend == AcceleratorBackend::Vulkan
                    && hw.gpus.len() == nvidia_gpus.len());
            if can_use_nvidia_ordinals && nvidia_gpus.len() >= 2 {
                if let Some(best_ord) = hw.best_single_nvidia_gpu_for(required_accel_mb) {
                    let best_name = nvidia_gpus
                        .iter()
                        .find(|&&(ord, _)| ord == best_ord)
                        .map(|(_, g)| g.name.as_str())
                        .unwrap_or("NVIDIA GPU");
                    args.extend([
                        "--main-gpu".into(),
                        best_ord.to_string(),
                        "--split-mode".into(),
                        "none".into(),
                    ]);
                    notes.push(format!(
                        "Multi-GPU host ({} NVIDIA GPUs): single GPU #{best_ord} (`{best_name}`) fits {required_accel_mb} MiB; pinning `--main-gpu {best_ord} --split-mode none`",
                        nvidia_gpus.len()
                    ));
                } else {
                    let (main_ord, main_gpu) = nvidia_gpus
                        .iter()
                        .copied()
                        .max_by_key(|&(ord, g)| {
                            (
                                g.usable_discrete_vram_mb(),
                                g.vram_total_mb,
                                std::cmp::Reverse(ord),
                            )
                        })
                        .expect("nvidia_gpus has >= 2 entries");
                    let mut weights: Vec<u64> = nvidia_gpus
                        .iter()
                        .map(|(_, g)| {
                            if g.vram_total_mb < 2_048 {
                                0
                            } else {
                                g.usable_discrete_vram_mb()
                            }
                        })
                        .collect();
                    if weights.iter().all(|&w| w == 0) {
                        weights = nvidia_gpus.iter().map(|(_, g)| g.vram_total_mb).collect();
                    }
                    let split_csv = weights
                        .iter()
                        .map(u64::to_string)
                        .collect::<Vec<_>>()
                        .join(",");
                    args.extend([
                        "--main-gpu".into(),
                        main_ord.to_string(),
                        "--split-mode".into(),
                        "layer".into(),
                        "--tensor-split".into(),
                        split_csv.clone(),
                    ]);
                    notes.push(format!(
                        "Multi-GPU pooled split across {} NVIDIA GPUs (`--main-gpu {main_ord} --split-mode layer --tensor-split {split_csv}`, main GPU `{}`)",
                        nvidia_gpus.len(),
                        main_gpu.name
                    ));
                }
            }
        } else {
            args.push("--no-repack".into());
        }

        if is_bonsai {
            // Bonsai 2.5 27B: GGUF embeds min_p=0.05; PrismML requires --min-p 0 and -np 1.
            // `--cache-ram 0` disables prompt-cache SSM checkpoints (150-460 MiB/prompt on
            // Qwen3.5 GDN), keeping multi-prompt peak RSS at 6.82 GiB (<8 GiB) instead of 15.0 GiB.
            args.extend([
                "-b".into(),
                "512".into(),
                "-ub".into(),
                "512".into(),
                "--cache-ram".into(),
                "0".into(),
                "--min-p".into(),
                "0".into(),
                "--temp".into(),
                "1.0".into(),
                "--top-p".into(),
                "0.95".into(),
                "--top-k".into(),
                "20".into(),
            ]);
            notes.push(
                "Ternary-Bonsai-2.5-27B PTQ1_0: enforces -np 1 --cache-ram 0 --min-p 0 + PrismML llama.cpp fork (type ID 143)"
                    .into(),
            );
            if hw.metal_tensor_disable_quirk {
                extra_env.push(("GGML_METAL_TENSOR_DISABLE".into(), "1".into()));
                notes.push(
                    "Apple M5 macOS quirk detected: exporting GGML_METAL_TENSOR_DISABLE=1".into(),
                );
            }
        } else if is_inkling {
            // Inkling-2-Mini: bounded SWA cache (`LLAMA_ARG_SWA_FULL=0`, default in llama.cpp b12859;
            // note `--no-swa-full` is rejected by b12859 CLI) keeps 40 SWA slots bounded (~5x smaller KV),
            // and `--cache-ram 0` prevents multi-prompt host-RAM cache accumulation.
            let ub = if tight_vram && gpu_layers > 0 {
                "96"
            } else {
                "512"
            };
            args.extend([
                "-b".into(),
                "512".into(),
                "-ub".into(),
                ub.into(),
                "--cache-ram".into(),
                "0".into(),
                "--temp".into(),
                "1.0".into(),
                "--top-p".into(),
                "1.0".into(),
                "--top-k".into(),
                "0".into(),
                "--min-p".into(),
                "0.0".into(),
            ]);
            extra_env.push(("LLAMA_ARG_SWA_FULL".into(), "0".into()));
            notes.push(
                "Inkling-2-Mini GSQ-RCO Q2_K_XL: enforces bounded SWA (LLAMA_ARG_SWA_FULL=0) + -np 1 --cache-ram 0 (5x smaller KV cache)"
                    .into(),
            );
        } else {
            // Tier 1 (FunctionGemma) & Tier 2 (LFM3): ultra-low < 2 GiB RAM footprint.
            args.extend([
                "-b".into(),
                "256".into(),
                "-ub".into(),
                "128".into(),
                "--reasoning".into(),
                "off".into(),
                "--reasoning-budget".into(),
                "0".into(),
            ]);
        }
    }

    if let Some(pf) = preflight {
        if pf.requires_prism_runtime() && family != RuntimeFamily::LlamaPrism {
            bail!(
                "GGUF file contains Prism-private tensor type (PTQ1_0/PQ2_0) which requires `llama-prism`, not `{}`",
                family.as_str()
            );
        }
        if pf.is_inkling2_loop() && family == RuntimeFamily::LlamaPrism {
            bail!(
                "GGUF architecture `inkling2_loop` is unsupported on `llama-prism` (forked from b11889); use `llama-upstream` (b12859+) or `strata-inkling`"
            );
        }
    }

    Ok(EngineExecutionPlan {
        model_id: model_id.to_string(),
        family,
        backend: effective_backend,
        runtime_pack: pack,
        context_length: effective_ctx,
        kv_dtype,
        gpu_layers,
        swa_full,
        server_args: args,
        extra_env,
        notes,
    })
}

const PACK_SHA256_MARKER_FILE: &str = ".pack-sha256";

/// Structured integrity marker stored in `<bin_dir>/.pack-sha256`, pinning both
/// the downloaded archive digest AND the extracted runtime executable's exact
/// byte size, relative path, and SHA-256 digest (`AGENTS.md` Rule 3).
#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
pub(crate) struct VerifiedPackMarker {
    pub pack_sha256: String,
    pub binary_sha256: String,
    pub binary_size: u64,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub binary_rel_path: Option<String>,
}

fn relative_binary_path_key(bin_dir: &Path, bin_path: &Path) -> Option<String> {
    let rel = bin_path.strip_prefix(bin_dir).ok()?;
    if rel.components().any(|c| {
        matches!(
            c,
            std::path::Component::ParentDir
                | std::path::Component::RootDir
                | std::path::Component::Prefix(_)
        )
    }) {
        return None;
    }
    let norm = rel.to_string_lossy().replace('\\', "/");
    (!norm.is_empty()).then_some(norm)
}

pub(crate) fn write_verified_pack_marker(
    bin_dir: &Path,
    expected_pack_sha256: &str,
    bin_path: &Path,
) -> Result<VerifiedPackMarker> {
    use crate::boot::model::{sha256_file, validate_safe_host_target_path};

    validate_safe_host_target_path(bin_dir)?;
    let dir_meta = std::fs::symlink_metadata(bin_dir)
        .with_context(|| format!("stat runtime pack dir {}", bin_dir.display()))?;
    ensure!(
        !dir_meta.file_type().is_symlink() && dir_meta.file_type().is_dir(),
        "runtime pack directory {} must be a regular non-symlink directory",
        bin_dir.display()
    );

    let meta = std::fs::symlink_metadata(bin_path)
        .with_context(|| format!("stat extracted runtime binary {}", bin_path.display()))?;
    ensure!(
        !meta.file_type().is_symlink() && meta.file_type().is_file(),
        "extracted runtime binary {} must be a regular file",
        bin_path.display()
    );
    let binary_size = meta.len();
    ensure!(
        binary_size > 0,
        "extracted runtime binary {} is empty (0 bytes)",
        bin_path.display()
    );
    let binary_sha256 = sha256_file(bin_path)?;
    let binary_rel_path = relative_binary_path_key(bin_dir, bin_path);
    let marker = VerifiedPackMarker {
        pack_sha256: expected_pack_sha256.trim().to_ascii_lowercase(),
        binary_sha256,
        binary_size,
        binary_rel_path,
    };
    let marker_path = bin_dir.join(PACK_SHA256_MARKER_FILE);
    validate_safe_host_target_path(&marker_path)?;
    match std::fs::symlink_metadata(&marker_path) {
        Ok(m) if m.file_type().is_symlink() || !m.file_type().is_file() => {
            bail!(
                "refusing symlinked or non-regular .pack-sha256 marker at {}",
                marker_path.display()
            );
        }
        Ok(_) => {}
        Err(e) if e.kind() == std::io::ErrorKind::NotFound => {}
        Err(e) => {
            return Err(e)
                .with_context(|| format!("inspecting .pack-sha256 in {}", bin_dir.display()));
        }
    }
    let serialized = format!("{}\n", serde_json::to_string_pretty(&marker)?);
    crate::session::checkpoint::write_bytes_atomically(&marker_path, serialized.as_bytes(), 0o600)
        .with_context(|| format!("writing .pack-sha256 marker in {}", bin_dir.display()))?;
    Ok(marker)
}

/// Verify `.pack-sha256` structured metadata AND re-verify the resolved on-disk
/// executable's regular-file status, byte size, and SHA-256 digest before
/// accepting a cached runtime pack hit. Legacy plain-text markers or tampered
/// executables return `None` so `ensure_runtime_pack` re-installs cleanly.
pub(crate) fn verify_cached_runtime_pack(
    bin_dir: &Path,
    pack: &RuntimePackSpec,
) -> Option<PathBuf> {
    use std::io::Read;

    use crate::boot::model::{sha256_file, validate_safe_host_target_path};

    validate_safe_host_target_path(bin_dir).ok()?;
    let dir_meta = std::fs::symlink_metadata(bin_dir).ok()?;
    if dir_meta.file_type().is_symlink() || !dir_meta.file_type().is_dir() {
        return None;
    }
    let marker_path = bin_dir.join(PACK_SHA256_MARKER_FILE);
    let marker_meta = std::fs::symlink_metadata(&marker_path).ok()?;
    if marker_meta.file_type().is_symlink()
        || !marker_meta.file_type().is_file()
        || marker_meta.len() > 64 * 1024
    {
        return None;
    }
    let mut opts = std::fs::OpenOptions::new();
    opts.read(true);
    #[cfg(unix)]
    {
        use std::os::unix::fs::OpenOptionsExt;
        opts.custom_flags(libc::O_NOFOLLOW | libc::O_CLOEXEC);
    }
    let file = opts.open(&marker_path).ok()?;
    if !file.metadata().ok()?.file_type().is_file() {
        return None;
    }
    let mut raw = String::new();
    file.take(64 * 1024).read_to_string(&mut raw).ok()?;
    let marker: VerifiedPackMarker = serde_json::from_str(&raw).ok()?;
    if !marker
        .pack_sha256
        .trim()
        .eq_ignore_ascii_case(pack.sha256.trim())
    {
        return None;
    }
    if marker.binary_size == 0
        || marker.binary_sha256.len() != 64
        || !marker.binary_sha256.chars().all(|c| c.is_ascii_hexdigit())
    {
        return None;
    }

    let bin_name = pack.family.binary_name(pack.os);
    let found = find_extracted_runtime_binary(bin_dir, bin_name)?;
    if let Some(expected_rel) = marker.binary_rel_path.as_deref() {
        let actual_rel = relative_binary_path_key(bin_dir, &found)?;
        if actual_rel != expected_rel {
            return None;
        }
    }

    let meta = std::fs::symlink_metadata(&found).ok()?;
    if meta.file_type().is_symlink() || !meta.file_type().is_file() {
        return None;
    }
    if meta.len() != marker.binary_size {
        return None;
    }
    let actual_sha = sha256_file(&found).ok()?;
    if !actual_sha.eq_ignore_ascii_case(&marker.binary_sha256) {
        return None;
    }

    let mut search_dir_opt = Some(bin_dir);
    let mut archive_verified = false;
    for _ in 0..4 {
        let Some(search_dir) = search_dir_opt else {
            break;
        };
        let archive_candidate = search_dir.join(pack.archive_name);
        if archive_backs_binary_digest(&archive_candidate, pack, &actual_sha) {
            archive_verified = true;
            break;
        }
        search_dir_opt = search_dir.parent();
    }
    if !archive_verified {
        return None;
    }
    Some(found)
}

/// Recursively reject any symlink entry inside `dir` (including `dir` itself)
/// before promoting a staged runtime directory into place.
pub(crate) fn reject_symlinks_in_tree(dir: &Path) -> Result<()> {
    let meta = std::fs::symlink_metadata(dir)
        .with_context(|| format!("inspecting staged path {}", dir.display()))?;
    if meta.file_type().is_symlink() {
        bail!(
            "refusing symlink inside staged runtime tree ({})",
            dir.display()
        );
    }
    if meta.file_type().is_dir() {
        for entry in std::fs::read_dir(dir)
            .with_context(|| format!("reading staged runtime dir {}", dir.display()))?
        {
            let entry = entry?;
            let path = entry.path();
            let ft = entry
                .file_type()
                .with_context(|| format!("inspecting staged entry {}", path.display()))?;
            if ft.is_symlink() {
                bail!(
                    "refusing symlink entry in staged runtime tree ({})",
                    path.display()
                );
            }
            if ft.is_dir() {
                reject_symlinks_in_tree(&path)?;
            } else if !ft.is_file() {
                bail!(
                    "refusing non-regular entry in staged runtime tree ({})",
                    path.display()
                );
            }
        }
    }
    Ok(())
}

fn ensure_staged_binary_executable_and_valid(staged_bin: &Path) -> Result<()> {
    let meta = std::fs::symlink_metadata(staged_bin)
        .with_context(|| format!("inspecting staged binary {}", staged_bin.display()))?;
    if meta.file_type().is_symlink() || !meta.file_type().is_file() || meta.len() == 0 {
        bail!(
            "staged runtime binary {} is empty, symlinked, or non-regular",
            staged_bin.display()
        );
    }
    #[cfg(unix)]
    {
        use std::os::unix::fs::PermissionsExt;
        let mode = meta.permissions().mode();
        if mode & 0o111 == 0 {
            let mut perms = meta.permissions();
            perms.set_mode(0o755);
            std::fs::set_permissions(staged_bin, perms).with_context(|| {
                format!(
                    "setting executable permissions on staged binary {}",
                    staged_bin.display()
                )
            })?;
        }
        let refreshed = std::fs::symlink_metadata(staged_bin)?;
        if refreshed.file_type().is_symlink() || refreshed.permissions().mode() & 0o111 == 0 {
            bail!(
                "staged runtime binary {} is not executable after permission check",
                staged_bin.display()
            );
        }
    }
    Ok(())
}

fn verify_staged_runtime_pack(
    staging_dir: &Path,
    staged_archive: &Path,
    pack: &RuntimePackSpec,
) -> Result<PathBuf> {
    use crate::boot::model::sha256_file;

    reject_symlinks_in_tree(staging_dir)?;
    let bin_name = pack.family.binary_name(pack.os);
    let Some(found) = find_extracted_runtime_binary(staging_dir, bin_name) else {
        bail!(
            "staged runtime pack {} in {} missing executable {}",
            pack.archive_name,
            staging_dir.display(),
            bin_name
        );
    };
    ensure_staged_binary_executable_and_valid(&found)?;

    let marker_path = staging_dir.join(PACK_SHA256_MARKER_FILE);
    let marker_meta = std::fs::symlink_metadata(&marker_path)
        .with_context(|| format!("inspecting staged marker {}", marker_path.display()))?;
    if marker_meta.file_type().is_symlink() || !marker_meta.file_type().is_file() {
        bail!(
            "staged .pack-sha256 marker at {} is invalid",
            marker_path.display()
        );
    }
    let raw = std::fs::read_to_string(&marker_path)?;
    let marker: VerifiedPackMarker =
        serde_json::from_str(&raw).context("parsing staged .pack-sha256 marker")?;
    if !marker
        .pack_sha256
        .trim()
        .eq_ignore_ascii_case(pack.sha256.trim())
    {
        bail!("staged .pack-sha256 pack digest mismatch");
    }
    let actual_rel = relative_binary_path_key(staging_dir, &found)
        .ok_or_else(|| anyhow::anyhow!("resolving relative staged binary path"))?;
    if marker.binary_rel_path.as_deref() != Some(actual_rel.as_str()) {
        bail!("staged .pack-sha256 binary relative path mismatch");
    }
    let bin_meta = std::fs::symlink_metadata(&found)?;
    if bin_meta.len() != marker.binary_size || marker.binary_size == 0 {
        bail!("staged .pack-sha256 binary size mismatch");
    }
    let actual_bin_sha = sha256_file(&found)?;
    if !actual_bin_sha.eq_ignore_ascii_case(&marker.binary_sha256) {
        bail!("staged .pack-sha256 binary SHA-256 mismatch");
    }
    if !archive_backs_binary_digest(staged_archive, pack, &actual_bin_sha) {
        bail!(
            "staged runtime archive {} does not back staged binary SHA-256",
            staged_archive.display()
        );
    }
    Ok(found)
}

#[cfg(any(target_os = "macos", target_os = "linux"))]
fn try_atomic_exchange_dirs(staging_dir: &Path, live_dir: &Path) -> std::io::Result<()> {
    use std::ffi::CString;
    use std::os::unix::ffi::OsStrExt;

    let c_staging = CString::new(staging_dir.as_os_str().as_bytes()).map_err(|_| {
        std::io::Error::new(
            std::io::ErrorKind::InvalidInput,
            "path contains interior NUL byte",
        )
    })?;
    let c_live = CString::new(live_dir.as_os_str().as_bytes()).map_err(|_| {
        std::io::Error::new(
            std::io::ErrorKind::InvalidInput,
            "path contains interior NUL byte",
        )
    })?;

    #[cfg(target_os = "macos")]
    {
        // SAFETY: `c_staging` and `c_live` are valid NUL-terminated C strings.
        let rc =
            unsafe { libc::renamex_np(c_staging.as_ptr(), c_live.as_ptr(), libc::RENAME_SWAP) };
        if rc == 0 {
            Ok(())
        } else {
            Err(std::io::Error::last_os_error())
        }
    }

    #[cfg(target_os = "linux")]
    {
        const RENAME_EXCHANGE_FLAG: libc::c_uint = 2;
        // SAFETY: `c_staging` and `c_live` are valid NUL-terminated C strings passed to `renameat2`.
        let rc = unsafe {
            libc::syscall(
                libc::SYS_renameat2,
                libc::AT_FDCWD,
                c_staging.as_ptr(),
                libc::AT_FDCWD,
                c_live.as_ptr(),
                RENAME_EXCHANGE_FLAG,
            )
        };
        if rc == 0 {
            Ok(())
        } else {
            Err(std::io::Error::last_os_error())
        }
    }
}

#[cfg(windows)]
fn rename_dir_same_volume(src: &Path, dst: &Path) -> std::io::Result<()> {
    use std::os::windows::ffi::OsStrExt;
    use windows_sys::Win32::Storage::FileSystem::{MoveFileExW, MOVEFILE_WRITE_THROUGH};

    let src_wide: Vec<u16> = src
        .as_os_str()
        .encode_wide()
        .chain(std::iter::once(0))
        .collect();
    let dst_wide: Vec<u16> = dst
        .as_os_str()
        .encode_wide()
        .chain(std::iter::once(0))
        .collect();
    // SAFETY: `src_wide` and `dst_wide` are valid NUL-terminated UTF-16 path buffers.
    let ok = unsafe { MoveFileExW(src_wide.as_ptr(), dst_wide.as_ptr(), MOVEFILE_WRITE_THROUGH) };
    if ok != 0 {
        Ok(())
    } else {
        Err(std::io::Error::last_os_error())
    }
}

#[cfg(not(windows))]
fn rename_dir_same_volume(src: &Path, dst: &Path) -> std::io::Result<()> {
    std::fs::rename(src, dst)
}

/// Atomically promote a fully validated `staging_dir` onto `live_dir` inside the
/// SAME parent directory on the same filesystem.
///
/// - When `live_dir` does not yet exist, atomically renames `staging_dir` to `live_dir`
///   and returns `Ok(None)`.
/// - When `live_dir` exists, uses OS-atomic directory exchange (`renamex_np(RENAME_SWAP)`
///   on macOS, `renameat2(RENAME_EXCHANGE)` on Linux) so `live_dir` is NEVER absent for
///   even a single microsecond, returning `Ok(Some(displaced_old_dir))` (which is now at
///   `staging_dir`). Falls back to same-parent rename + immediate rollback only when the
///   filesystem does not support atomic exchange or on Windows.
pub(crate) fn promote_staged_runtime_directory(
    staging_dir: &Path,
    live_dir: &Path,
) -> Result<Option<PathBuf>> {
    use std::sync::atomic::{AtomicU64, Ordering};

    static FALLBACK_SEQ: AtomicU64 = AtomicU64::new(0);

    let staging_parent = staging_dir.parent().ok_or_else(|| {
        anyhow::anyhow!(
            "staging runtime dir {} has no parent",
            staging_dir.display()
        )
    })?;
    let live_parent = live_dir
        .parent()
        .ok_or_else(|| anyhow::anyhow!("live runtime dir {} has no parent", live_dir.display()))?;
    if staging_parent != live_parent {
        bail!(
            "refusing cross-directory runtime promotion: staging {} and live {} must share parent {}",
            staging_dir.display(),
            live_dir.display(),
            live_parent.display()
        );
    }
    let staging_meta = std::fs::symlink_metadata(staging_dir)
        .with_context(|| format!("inspecting staging dir {}", staging_dir.display()))?;
    if staging_meta.file_type().is_symlink() || !staging_meta.file_type().is_dir() {
        bail!(
            "staging runtime path {} must be a real non-symlink directory",
            staging_dir.display()
        );
    }
    reject_symlinks_in_tree(staging_dir)?;

    match std::fs::symlink_metadata(live_dir) {
        Ok(meta) => {
            if meta.file_type().is_symlink() {
                bail!(
                    "refusing to replace symlink runtime dir {}",
                    live_dir.display()
                );
            }
            if !meta.file_type().is_dir() {
                bail!(
                    "refusing to replace non-directory runtime path {}",
                    live_dir.display()
                );
            }

            #[cfg(any(target_os = "macos", target_os = "linux"))]
            {
                match try_atomic_exchange_dirs(staging_dir, live_dir) {
                    Ok(()) => return Ok(Some(staging_dir.to_path_buf())),
                    Err(err)
                        if matches!(
                            err.raw_os_error(),
                            Some(libc::ENOTSUP | libc::EINVAL | libc::ENOSYS)
                        ) => {}
                    Err(err) => {
                        return Err(err).with_context(|| {
                            format!(
                                "atomically exchanging staged runtime dir {} with {}",
                                staging_dir.display(),
                                live_dir.display()
                            )
                        });
                    }
                }
            }

            let seq = FALLBACK_SEQ.fetch_add(1, Ordering::Relaxed);
            let live_name = live_dir
                .file_name()
                .and_then(|n| n.to_str())
                .unwrap_or("bin");
            let backup_dir = live_dir
                .with_file_name(format!(".{live_name}.backup.{}.{seq}", std::process::id()));
            if std::fs::symlink_metadata(&backup_dir).is_ok() {
                let _ = std::fs::remove_dir_all(&backup_dir);
            }
            rename_dir_same_volume(live_dir, &backup_dir).with_context(|| {
                format!(
                    "moving existing runtime dir {} to backup {}",
                    live_dir.display(),
                    backup_dir.display()
                )
            })?;
            if let Err(err) = rename_dir_same_volume(staging_dir, live_dir) {
                let ctx = format!(
                    "promoting verified staging dir {} to {}",
                    staging_dir.display(),
                    live_dir.display()
                );
                let restore = rename_dir_same_volume(&backup_dir, live_dir);
                return Err(match restore {
                    Ok(()) => anyhow::Error::new(err).context(ctx),
                    Err(restore_err) => anyhow::Error::new(err).context(format!(
                        "{ctx}, and restoring {} from backup {} failed: {restore_err}",
                        live_dir.display(),
                        backup_dir.display()
                    )),
                });
            }
            Ok(Some(backup_dir))
        }
        Err(err) if err.kind() == std::io::ErrorKind::NotFound => {
            rename_dir_same_volume(staging_dir, live_dir).with_context(|| {
                format!(
                    "promoting verified staging dir {} to {}",
                    staging_dir.display(),
                    live_dir.display()
                )
            })?;
            Ok(None)
        }
        Err(err) => {
            Err(err).with_context(|| format!("inspecting runtime dir {}", live_dir.display()))
        }
    }
}

/// Roll back a promoted runtime directory onto `live_dir`.
///
/// Uses the OS-atomic directory exchange when available, so `live_dir` is never
/// absent. When the exchange is unavailable or fails, the non-atomic fallback
/// removes `live_dir` *before* renaming the displaced directory back into place,
/// so a failed rename leaves `live_dir` absent with the previous runtime stranded
/// in `displaced_old_dir`.
///
/// Returns `Err` when the rollback could not restore `live_dir`, so callers can
/// surface the failure instead of reporting an optimistic success.
pub(crate) fn rollback_swapped_runtime_directory(
    displaced_old_dir: Option<&Path>,
    live_dir: &Path,
) -> Result<()> {
    match displaced_old_dir {
        Some(old_dir) => {
            #[cfg(any(target_os = "macos", target_os = "linux"))]
            {
                if try_atomic_exchange_dirs(old_dir, live_dir).is_ok() {
                    let _ = remove_dir_all_tolerating_missing(old_dir);
                    return Ok(());
                }
            }
            // Non-atomic fallback: `live_dir` is removed before the displaced
            // directory is renamed back into place, so a failed rename leaves
            // `live_dir` absent with the previous runtime stranded in `old_dir`.
            remove_dir_all_tolerating_missing(live_dir)?;
            rename_dir_same_volume(old_dir, live_dir).with_context(|| {
                format!(
                    "rolling back {} onto {} left {} without a runtime directory",
                    old_dir.display(),
                    live_dir.display(),
                    live_dir.display()
                )
            })?;
            Ok(())
        }
        None => remove_dir_all_tolerating_missing(live_dir),
    }
}

/// `remove_dir_all` that treats an already-absent directory as success.
fn remove_dir_all_tolerating_missing(path: &Path) -> Result<()> {
    match std::fs::remove_dir_all(path) {
        Ok(()) => Ok(()),
        Err(err) if err.kind() == std::io::ErrorKind::NotFound => Ok(()),
        Err(err) => Err(err).with_context(|| format!("removing {}", path.display())),
    }
}

fn reject_symlink_path(path: &Path, label: &str) -> Result<()> {
    match std::fs::symlink_metadata(path) {
        Ok(meta) => {
            if meta.file_type().is_symlink() {
                bail!("refusing symlink at {label} ({})", path.display());
            }
            Ok(())
        }
        Err(err) if err.kind() == std::io::ErrorKind::NotFound => Ok(()),
        Err(err) => Err(err).with_context(|| format!("inspecting {label} {}", path.display())),
    }
}

fn validate_runtime_pack_dir_tree(boot_dir: &Path, bin_dir: &Path) -> Result<()> {
    if crate::config::trust::has_user_symlink_ancestor(boot_dir, true)
        .with_context(|| format!("inspecting ancestors of {}", boot_dir.display()))?
    {
        bail!(
            "refusing symlinked or traversal ancestor for boot_dir ({})",
            boot_dir.display()
        );
    }
    crate::boot::model::validate_safe_host_target_path(boot_dir)?;
    reject_symlink_path(boot_dir, "boot_dir")?;
    if let Ok(rel) = bin_dir.strip_prefix(boot_dir) {
        let mut cur = boot_dir.to_path_buf();
        for comp in rel.components() {
            cur.push(comp);
            reject_symlink_path(&cur, "runtime pack path")?;
        }
    } else {
        if let Some(parent) = bin_dir.parent() {
            reject_symlink_path(parent, "bin_dir parent")?;
        }
        reject_symlink_path(bin_dir, "bin_dir")?;
    }
    Ok(())
}

/// Download, SHA-256 verify, and extract a pinned [`RuntimePackSpec`] under
/// `boot_dir/engines/<family>-<backend>/bin/` with a structured `.pack-sha256`
/// marker verifying both the archive digest and the extracted binary's size +
/// SHA-256 so a modified, replaced, or older binary never short-circuits install.
pub async fn ensure_runtime_pack(boot_dir: &Path, pack: &RuntimePackSpec) -> Result<PathBuf> {
    ensure_runtime_pack_with_offline(boot_dir, pack, false).await
}

/// Download, SHA-256 verify, and extract a pinned [`RuntimePackSpec`], failing closed
/// with [`crate::boot::offline_fallback::OfflineEgressBlockedError`] whenever either
/// `config_offline` or process-wide `--offline` / `SELFWARE_OFFLINE` / `HF_HUB_OFFLINE`
/// is active and the pack is not already verified in local cache (`A-P2-21`).
pub async fn ensure_runtime_pack_with_offline(
    boot_dir: &Path,
    pack: &RuntimePackSpec,
    config_offline: bool,
) -> Result<PathBuf> {
    use std::sync::atomic::{AtomicU64, Ordering};

    use futures::StreamExt;

    use crate::boot::model::{check_download_complete, check_download_progress, sha256_file};

    static STAGING_SEQ: AtomicU64 = AtomicU64::new(0);

    let bin_dir = boot_dir.join(pack.install_subdir());
    validate_runtime_pack_dir_tree(boot_dir, &bin_dir)?;
    let bin_name = pack.family.binary_name(pack.os);
    if let Some(verified) = verify_cached_runtime_pack(&bin_dir, pack) {
        return Ok(verified);
    }
    let trimmed_url = pack.url.trim();
    let offline_active = config_offline
        || crate::boot::offline_fallback::is_process_offline_mode()
        || crate::boot::offline_fallback::env_flag_truthy("SELFWARE_OFFLINE")
        || crate::boot::hf_hub::is_hf_offline_env();
    if offline_active
        && !(cfg!(test) && crate::boot::offline_fallback::is_offline_loopback_url(trimmed_url))
    {
        return Err(crate::boot::offline_fallback::offline_egress_blocked_error(
            "runtime_pack_download",
            trimmed_url,
            format!(
                "Refusing outbound runtime pack download for `{}` while offline mode is active",
                pack.archive_name
            ),
        ));
    }
    let expected_bin = bin_dir.join(bin_name);

    std::fs::create_dir_all(boot_dir)
        .with_context(|| format!("creating {}", boot_dir.display()))?;
    if let Some(parent) = bin_dir.parent() {
        std::fs::create_dir_all(parent)
            .with_context(|| format!("creating {}", parent.display()))?;
    }
    validate_runtime_pack_dir_tree(boot_dir, &bin_dir)?;
    let archive_path = boot_dir.join(pack.archive_name);

    let mut client_builder =
        reqwest::Client::builder().timeout(std::time::Duration::from_secs(900));
    if pack
        .url
        .trim_start()
        .to_ascii_lowercase()
        .starts_with("https://")
    {
        client_builder = client_builder.https_only(true);
    } else if pack.url.starts_with("http://127.0.0.1:") || pack.url.starts_with("http://localhost:")
    {
        client_builder = client_builder.no_proxy();
    }
    let client = client_builder.build()?;
    let resp = client
        .get(pack.url)
        .send()
        .await
        .with_context(|| format!("downloading runtime pack {}", pack.archive_name))?;
    if !resp.status().is_success() {
        bail!(
            "runtime pack {} download returned HTTP {}",
            pack.archive_name,
            resp.status()
        );
    }

    let (partial, mut file) =
        crate::session::checkpoint::create_atomic_temp_file(&archive_path, 0o600)?;
    let dl_res = async {
        let mut stream = resp.bytes_stream();
        let mut downloaded = 0u64;
        while let Some(chunk) = stream.next().await {
            let chunk = chunk.context("reading runtime pack stream")?;
            downloaded = check_download_progress(downloaded, chunk.len(), pack.size_bytes)?;
            file.write_all(&chunk)?;
        }
        check_download_complete(downloaded, pack.size_bytes)?;
        file.sync_all()?;
        Ok::<(), anyhow::Error>(())
    }
    .await;
    drop(file);
    if let Err(err) = dl_res {
        let _ = std::fs::remove_file(&partial);
        return Err(err);
    }

    let actual_sha = sha256_file(&partial)?;
    if !actual_sha.eq_ignore_ascii_case(pack.sha256) {
        let _ = std::fs::remove_file(&partial);
        bail!(
            "runtime pack {} failed sha256 verification (expected {}, got {})",
            pack.archive_name,
            pack.sha256,
            actual_sha
        );
    }

    let seq = STAGING_SEQ.fetch_add(1, Ordering::Relaxed);
    let staged_archive = boot_dir.join(format!(
        ".staging.{}.{seq}.{}",
        std::process::id(),
        pack.archive_name
    ));
    if let Err(err) = crate::session::checkpoint::replace_atomically(&partial, &staged_archive) {
        let _ = std::fs::remove_file(&partial);
        let _ = std::fs::remove_file(&staged_archive);
        return Err(err.into());
    }

    let staging_dir = bin_dir.with_file_name(format!("bin.staging.{}.{seq}", std::process::id()));
    if staging_dir.exists() {
        let _ = std::fs::remove_dir_all(&staging_dir);
    }
    if let Err(err) = std::fs::create_dir_all(&staging_dir)
        .with_context(|| format!("creating staging dir {}", staging_dir.display()))
    {
        let _ = std::fs::remove_file(&staged_archive);
        return Err(err);
    }

    let strip_hint = matches!(
        pack.family,
        RuntimeFamily::LlamaUpstream | RuntimeFamily::LlamaPrism
    );
    let extract_res =
        extract_runtime_archive(&staged_archive, pack.archive_name, &staging_dir, strip_hint);
    if let Err(err) = extract_res {
        let _ = std::fs::remove_file(&staged_archive);
        let _ = std::fs::remove_dir_all(&staging_dir);
        return Err(err);
    }

    let Some(staged_bin) = find_extracted_runtime_binary(&staging_dir, bin_name) else {
        let _ = std::fs::remove_file(&staged_archive);
        let _ = std::fs::remove_dir_all(&staging_dir);
        bail!(
            "extracted {} into {} but {} was not found",
            pack.archive_name,
            staging_dir.display(),
            expected_bin.display()
        );
    };

    if let Err(err) = ensure_staged_binary_executable_and_valid(&staged_bin) {
        let _ = std::fs::remove_file(&staged_archive);
        let _ = std::fs::remove_dir_all(&staging_dir);
        return Err(err);
    }

    if let Err(err) = write_verified_pack_marker(&staging_dir, pack.sha256, &staged_bin) {
        let _ = std::fs::remove_file(&staged_archive);
        let _ = std::fs::remove_dir_all(&staging_dir);
        return Err(err);
    }

    if let Err(err) = verify_staged_runtime_pack(&staging_dir, &staged_archive, pack) {
        let _ = std::fs::remove_file(&staged_archive);
        let _ = std::fs::remove_dir_all(&staging_dir);
        return Err(err);
    }

    if let Err(err) = validate_runtime_pack_dir_tree(boot_dir, &bin_dir) {
        let _ = std::fs::remove_file(&staged_archive);
        let _ = std::fs::remove_dir_all(&staging_dir);
        return Err(err);
    }
    if let Err(err) = reject_symlink_path(&archive_path, "runtime pack archive") {
        let _ = std::fs::remove_file(&staged_archive);
        let _ = std::fs::remove_dir_all(&staging_dir);
        return Err(err);
    }
    match std::fs::symlink_metadata(&bin_dir) {
        Ok(meta) => {
            if meta.file_type().is_symlink() {
                let _ = std::fs::remove_file(&staged_archive);
                let _ = std::fs::remove_dir_all(&staging_dir);
                bail!(
                    "refusing to replace symlink runtime dir {}",
                    bin_dir.display()
                );
            }
            if !meta.file_type().is_dir() {
                let _ = std::fs::remove_file(&staged_archive);
                let _ = std::fs::remove_dir_all(&staging_dir);
                bail!(
                    "refusing to replace non-directory runtime path {}",
                    bin_dir.display()
                );
            }
        }
        Err(err) if err.kind() == std::io::ErrorKind::NotFound => {}
        Err(err) => {
            let _ = std::fs::remove_file(&staged_archive);
            let _ = std::fs::remove_dir_all(&staging_dir);
            return Err(err)
                .with_context(|| format!("inspecting runtime dir {}", bin_dir.display()));
        }
    }

    let backup_archive = boot_dir.join(format!(
        ".backup.{}.{seq}.{}",
        std::process::id(),
        pack.archive_name
    ));
    let _ = std::fs::remove_file(&backup_archive);
    let had_existing_archive = match std::fs::symlink_metadata(&archive_path) {
        Ok(meta) if meta.file_type().is_file() => {
            // Preserve `archive_path` in-place via hardlink (or copy fallback) rather
            // than renaming it away so `archive_path` never disappears before atomic
            // replacement (`replace_atomically`).
            let linked = std::fs::hard_link(&archive_path, &backup_archive)
                .or_else(|_| std::fs::copy(&archive_path, &backup_archive).map(|_| ()));
            if let Err(err) = linked {
                let _ = std::fs::remove_file(&backup_archive);
                let _ = std::fs::remove_file(&staged_archive);
                let _ = std::fs::remove_dir_all(&staging_dir);
                return Err(err).with_context(|| {
                    format!(
                        "snapshot existing runtime archive {} to backup {}",
                        archive_path.display(),
                        backup_archive.display()
                    )
                });
            }
            true
        }
        Ok(_) => {
            let _ = std::fs::remove_file(&staged_archive);
            let _ = std::fs::remove_dir_all(&staging_dir);
            bail!(
                "refusing non-regular runtime archive path {}",
                archive_path.display()
            );
        }
        Err(err) if err.kind() == std::io::ErrorKind::NotFound => false,
        Err(err) => {
            let _ = std::fs::remove_file(&staged_archive);
            let _ = std::fs::remove_dir_all(&staging_dir);
            return Err(err)
                .with_context(|| format!("inspecting runtime archive {}", archive_path.display()));
        }
    };

    if let Err(err) = crate::session::checkpoint::replace_atomically(&staged_archive, &archive_path)
    {
        let _ = std::fs::remove_file(&staged_archive);
        let _ = std::fs::remove_dir_all(&staging_dir);
        let _ = std::fs::remove_file(&backup_archive);
        return Err(err.into());
    }

    let displaced_old_dir = match promote_staged_runtime_directory(&staging_dir, &bin_dir) {
        Ok(old_dir) => old_dir,
        Err(err) => {
            let _ = std::fs::remove_dir_all(&staging_dir);
            if had_existing_archive {
                let _ =
                    crate::session::checkpoint::replace_atomically(&backup_archive, &archive_path);
            } else {
                let _ = std::fs::remove_file(&archive_path);
            }
            let _ = std::fs::remove_file(&backup_archive);
            return Err(err);
        }
    };

    match verify_cached_runtime_pack(&bin_dir, pack) {
        Some(verified) => {
            if let Some(old_dir) = displaced_old_dir {
                let _ = std::fs::remove_dir_all(&old_dir);
            }
            if had_existing_archive {
                let _ = std::fs::remove_file(&backup_archive);
            }
            Ok(verified)
        }
        None => {
            let rollback_res =
                rollback_swapped_runtime_directory(displaced_old_dir.as_deref(), &bin_dir);
            if had_existing_archive {
                let _ =
                    crate::session::checkpoint::replace_atomically(&backup_archive, &archive_path);
            } else {
                let _ = std::fs::remove_file(&archive_path);
            }
            let _ = std::fs::remove_file(&backup_archive);
            match rollback_res {
                Ok(()) => bail!(
                    "installed runtime pack {} into {} failed post-promotion binary verification",
                    pack.archive_name,
                    bin_dir.display()
                ),
                Err(err) => Err(err).with_context(|| {
                    format!(
                        "installed runtime pack {} into {} failed post-promotion binary verification, and rolling it back failed",
                        pack.archive_name,
                        bin_dir.display()
                    )
                }),
            }
        }
    }
}

/// Resolve the preferred `tar` executable for runtime archive extraction.
///
/// On Windows, prefers `%SystemRoot%\System32\tar.exe` (Windows' built-in
/// `bsdtar`, which extracts both `.tar.gz` and `.zip` natively) so an earlier
/// Git-for-Windows GNU `tar` on `PATH` does not fail on `.zip` packs.
pub(crate) fn preferred_tar_executable() -> PathBuf {
    #[cfg(windows)]
    {
        if let Some(root) = std::env::var_os("SystemRoot").or_else(|| std::env::var_os("WINDIR")) {
            let sys_tar = PathBuf::from(root).join("System32").join("tar.exe");
            if sys_tar.is_file() {
                return sys_tar;
            }
        }
    }
    PathBuf::from("tar")
}

/// Pure helper inspecting `tar -tzf` stdout: returns `true` iff every non-empty
/// entry lives beneath a single shared top-level directory (so `--strip-components=1`
/// will NOT drop flat root files like `strata-inkling` or `libcudart.so.12`).
pub(crate) fn tar_listing_has_single_top_dir(listing: &str) -> bool {
    let mut top_dirs: HashSet<&str> = HashSet::new();
    let mut has_nested_entry = false;

    for raw_line in listing.lines() {
        let trimmed = raw_line.trim_end_matches('\r').trim();
        let cleaned = trimmed.trim_start_matches("./");
        if cleaned.is_empty() || cleaned == "." || cleaned == "/" {
            continue;
        }
        if let Some((first, rest)) = cleaned.split_once('/') {
            if first.is_empty() || first == ".." {
                return false;
            }
            top_dirs.insert(first);
            if !rest.trim_matches('/').is_empty() {
                has_nested_entry = true;
            }
        } else {
            // Entry at archive root with no trailing `/` -> root-level file!
            return false;
        }
    }

    top_dirs.len() == 1 && has_nested_entry
}

/// Extract a downloaded `.tar.gz` or `.zip` runtime archive into `dest_dir`
/// using a sanitized environment.
///
/// Lists `.tar.gz` entries via `tar -tzf` first and passes `--strip-components=1`
/// ONLY when all entries share a single top-level directory (`tar_listing_has_single_top_dir`),
/// falling back to `strip_top_dir` only if `tar -tzf` could not inspect the archive.
pub(crate) fn extract_runtime_archive(
    archive_path: &Path,
    archive_name: &str,
    dest_dir: &Path,
    strip_top_dir: bool,
) -> Result<()> {
    use std::process::Command;

    use crate::safety::process_env::SanitizedEnvExt;

    let tar_bin = preferred_tar_executable();
    if archive_name.ends_with(".tar.gz") || archive_name.ends_with(".tgz") {
        let mut list_cmd = Command::new(&tar_bin);
        list_cmd.sanitized_env().arg("-tzf").arg(archive_path);
        let should_strip = match crate::tools::process_guard::std_output_bounded_in_process_group(
            &mut list_cmd,
            Duration::from_secs(30),
            2 * 1024 * 1024,
        ) {
            Ok(out) if out.status.success() => {
                tar_listing_has_single_top_dir(&String::from_utf8_lossy(&out.stdout))
            }
            _ => strip_top_dir,
        };

        let mut cmd = Command::new(&tar_bin);
        cmd.sanitized_env().arg("-xzf").arg(archive_path);
        if should_strip {
            cmd.arg("--strip-components=1");
        }
        let status = cmd.arg("-C").arg(dest_dir).status().with_context(|| {
            format!(
                "extracting .tar.gz runtime archive with {}",
                tar_bin.display()
            )
        })?;
        if !status.success() {
            bail!("extracting {archive_name} exited with {status}");
        }
        return Ok(());
    }

    let tar_status = Command::new(&tar_bin)
        .sanitized_env()
        .arg("-xf")
        .arg(archive_path)
        .arg("-C")
        .arg(dest_dir)
        .status();

    match tar_status {
        Ok(status) if status.success() => Ok(()),
        #[cfg(windows)]
        _ => {
            let ps_status = Command::new("powershell.exe")
                .sanitized_env()
                .env("SELFWARE_ARCHIVE_SRC", archive_path)
                .env("SELFWARE_ARCHIVE_DST", dest_dir)
                .args([
                    "-NoProfile",
                    "-NonInteractive",
                    "-Command",
                    "Expand-Archive -LiteralPath $env:SELFWARE_ARCHIVE_SRC -DestinationPath $env:SELFWARE_ARCHIVE_DST -Force",
                ])
                .status()
                .context("extracting .zip runtime archive with PowerShell Expand-Archive")?;
            if !ps_status.success() {
                bail!("extracting {archive_name} via Expand-Archive exited with {ps_status}");
            }
            Ok(())
        }
        #[cfg(not(windows))]
        Ok(status) => {
            bail!("extracting {archive_name} exited with {status}");
        }
        #[cfg(not(windows))]
        Err(err) => Err(err)
            .with_context(|| format!("extracting .zip runtime archive with {}", tar_bin.display())),
    }
}

/// Locate an extracted runtime executable in `bin_dir`, `bin_dir/bin/`, or a
/// single nested release subdirectory (`bin_dir/<subdir>/`).
pub(crate) fn find_extracted_runtime_binary(bin_dir: &Path, bin_name: &str) -> Option<PathBuf> {
    let direct = bin_dir.join(bin_name);
    if direct.is_file() {
        return Some(direct);
    }
    let nested_bin = bin_dir.join("bin").join(bin_name);
    if nested_bin.is_file() {
        return Some(nested_bin);
    }
    if let Ok(entries) = std::fs::read_dir(bin_dir) {
        for entry in entries.flatten() {
            let path = entry.path();
            if path.is_dir() {
                let candidate = path.join(bin_name);
                if candidate.is_file() {
                    return Some(candidate);
                }
            }
        }
    }
    None
}

// ============================================================================
// Honest Synchronous Local Engine `/health` Probe & Binary Build Inspector
// (`AGENTS.md` Rule 3: never claim neural_inference=true without live verification)
// ============================================================================

/// Live `/health` inspection result from `127.0.0.1:<port>`.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct LivePortHealth {
    pub port: u16,
    pub is_stub: bool,
    pub is_in_process_rust: bool,
    pub engine_kind: Option<EngineKind>,
    pub model_id: Option<String>,
    pub engine_label: Option<String>,
    /// Active per-request context window reported by `/props` (`n_ctx`), `/v1/models`
    /// (`max_model_len`, `context_length`, `meta.n_ctx`), or `/health` (`max_context`, `n_ctx`).
    /// Always `None` (unmeasured) when omitted by the server — never synthesized as `32768`
    /// or copied from `meta.n_ctx_train` (`AGENTS.md` Rule 4).
    pub context_length: Option<usize>,
    pub compute_backend: Option<ComputeBackendKind>,
    pub accelerator_backend: Option<AcceleratorBackend>,
}

pub(crate) fn parse_health_compute_backend_kind(raw: &str) -> Option<ComputeBackendKind> {
    match raw.trim().to_ascii_lowercase().as_str() {
        "cpu-simd" | "cpu_simd" | "cpu" | "cpu-arm64-neon" | "cpu-x86-avx512" | "cpu-x86-avx2"
        | "cpu-portable" => Some(ComputeBackendKind::CpuSimd),
        "apple-metal" | "apple_metal" | "metal" => Some(ComputeBackendKind::AppleMetal),
        "nvidia-cuda" | "nvidia_cuda" | "cuda" => Some(ComputeBackendKind::NvidiaCuda),
        "amd-mlir-hip" | "amd_mlir_hip" | "amd-mlir" | "amd-rocm" | "amd_rocm" | "rocm-hip"
        | "rocm" | "hip" => Some(ComputeBackendKind::AmdMlirHip),
        _ => None,
    }
}

pub(crate) fn parse_health_accelerator_backend(raw: &str) -> Option<AcceleratorBackend> {
    match raw.trim().to_ascii_lowercase().as_str() {
        "cpu-simd" | "cpu_simd" | "cpu" => Some(AcceleratorBackend::CpuSimd),
        "cpu-arm64-neon" => Some(AcceleratorBackend::CpuArm64Neon),
        "cpu-x86-avx512" => Some(AcceleratorBackend::CpuX86Avx512),
        "cpu-x86-avx2" => Some(AcceleratorBackend::CpuX86Avx2),
        "cpu-portable" => Some(AcceleratorBackend::CpuPortable),
        "apple-metal" | "apple_metal" | "metal" => Some(AcceleratorBackend::AppleMetal),
        "nvidia-cuda" | "nvidia_cuda" | "cuda" => Some(AcceleratorBackend::NvidiaCuda),
        "amd-mlir-hip" | "amd_mlir_hip" | "amd-mlir" | "amd-rocm" | "amd_rocm" | "rocm-hip"
        | "rocm" | "hip" => Some(AcceleratorBackend::AmdRocmHip),
        "vulkan" | "vulkan-wgpu" | "vulkan_wgpu" | "wgpu" => Some(AcceleratorBackend::Vulkan),
        _ => None,
    }
}

enum LoopbackHttpResponse {
    Ok(String),
    NonOkStatus,
    InvalidHttp,
    Unreachable,
}

fn decode_chunked_bytes(mut raw: &[u8]) -> Option<Vec<u8>> {
    let mut out = Vec::new();
    loop {
        let crlf = raw.windows(2).position(|w| w == b"\r\n")?;
        let size_line = std::str::from_utf8(&raw[..crlf]).ok()?;
        let size_hex = size_line.split(';').next()?.trim();
        let size = usize::from_str_radix(size_hex, 16).ok()?;
        raw = &raw[crlf + 2..];
        if size == 0 {
            return Some(out);
        }
        let next_offset = size.checked_add(2)?;
        if raw.len() < next_offset || &raw[size..next_offset] != b"\r\n" {
            return None;
        }
        out.extend_from_slice(&raw[..size]);
        raw = &raw[next_offset..];
    }
}

fn http_get_loopback(port: u16, path: &str, timeout: Duration) -> LoopbackHttpResponse {
    let addr = SocketAddr::from(([127, 0, 0, 1], port));
    let Ok(mut stream) = TcpStream::connect_timeout(&addr, timeout) else {
        return LoopbackHttpResponse::Unreachable;
    };
    let _ = stream.set_read_timeout(Some(timeout));
    let _ = stream.set_write_timeout(Some(timeout));
    let req = format!("GET {path} HTTP/1.1\r\nHost: 127.0.0.1\r\nConnection: close\r\n\r\n");
    if stream.write_all(req.as_bytes()).is_err() {
        return LoopbackHttpResponse::Unreachable;
    }

    let mut buf = Vec::with_capacity(4096);
    let mut chunk = [0u8; 2048];
    loop {
        match stream.read(&mut chunk) {
            Ok(0) => break,
            Ok(n) => {
                buf.extend_from_slice(&chunk[..n]);
                if buf.len() >= 32 * 1024 {
                    break;
                }
            }
            Err(_) => break,
        }
    }
    if buf.is_empty() {
        return LoopbackHttpResponse::Unreachable;
    }

    let (header_bytes, body_bytes) =
        if let Some(pos) = buf.windows(4).position(|w| w == b"\r\n\r\n") {
            (&buf[..pos], &buf[pos + 4..])
        } else if let Some(pos) = buf.windows(2).position(|w| w == b"\n\n") {
            (&buf[..pos], &buf[pos + 2..])
        } else {
            return LoopbackHttpResponse::InvalidHttp;
        };

    let headers = String::from_utf8_lossy(header_bytes);
    let Some(status_line) = headers.lines().next() else {
        return LoopbackHttpResponse::InvalidHttp;
    };
    let mut status_parts = status_line.split_whitespace();
    let is_http = status_parts
        .next()
        .is_some_and(|proto| proto.starts_with("HTTP/"));
    let Some(status_code) = status_parts
        .next()
        .and_then(|code| code.parse::<u16>().ok())
    else {
        return LoopbackHttpResponse::InvalidHttp;
    };
    if !is_http {
        return LoopbackHttpResponse::InvalidHttp;
    }
    if status_code != 200 {
        return LoopbackHttpResponse::NonOkStatus;
    }

    let is_chunked = headers.lines().skip(1).any(|line| {
        line.split_once(':').is_some_and(|(name, value)| {
            name.trim().eq_ignore_ascii_case("transfer-encoding")
                && value
                    .split(',')
                    .any(|v| v.trim().eq_ignore_ascii_case("chunked"))
        })
    });
    let body = if is_chunked {
        let Some(decoded) = decode_chunked_bytes(body_bytes) else {
            return LoopbackHttpResponse::InvalidHttp;
        };
        String::from_utf8_lossy(&decoded).trim().to_string()
    } else {
        String::from_utf8_lossy(body_bytes).trim().to_string()
    };
    LoopbackHttpResponse::Ok(body)
}

fn label_indicates_stub(label: &str) -> bool {
    let lower = label.to_ascii_lowercase();
    lower.contains("harness") || lower.contains("stub")
}

fn json_object_indicates_stub(v: &serde_json::Value) -> bool {
    crate::boot::model::is_stub_json_value(v)
        || ["engine", "engine_kind", "owned_by"].iter().any(|key| {
            v.get(*key)
                .and_then(|s| s.as_str())
                .is_some_and(label_indicates_stub)
        })
}

fn json_indicates_stub(v: &serde_json::Value) -> bool {
    json_object_indicates_stub(v)
        || v.get("data")
            .and_then(|d| d.as_array())
            .is_some_and(|arr| arr.iter().any(json_object_indicates_stub))
}

fn value_indicates_llama_prism(v: &serde_json::Value) -> bool {
    ["engine", "engine_kind", "runtime"].iter().any(|key| {
        v.get(*key)
            .and_then(|s| s.as_str())
            .map(str::trim)
            .is_some_and(|s| {
                s.eq_ignore_ascii_case("llama-prism")
                    || s.eq_ignore_ascii_case("managed-llama-prism")
            })
    })
}

fn props_indicate_llama_prism(v: &serde_json::Value) -> bool {
    value_indicates_llama_prism(v)
}

fn health_model_matches_listed_id(health_model: &str, listed_id: &str) -> bool {
    if health_model.eq_ignore_ascii_case(listed_id) {
        return true;
    }
    matches!(
        (
            crate::boot::model::find_boot_model_spec(health_model),
            crate::boot::model::find_boot_model_spec(listed_id),
        ),
        (Some(a), Some(b)) if a.id == b.id
    )
}

/// Synchronously probe `127.0.0.1:<port>/health` (and `/v1/models` if healthy)
/// to verify whether a real neural `llama-server`, an in-process pure-Rust
/// neural engine (`EngineKind::InProcessRust`), or a non-neural `StubHarness`
/// is actively listening.
pub fn probe_local_engine_port(port: u16, timeout: Duration) -> Option<LivePortHealth> {
    let LoopbackHttpResponse::Ok(body) = http_get_loopback(port, "/health", timeout) else {
        return None;
    };
    let val: serde_json::Value = serde_json::from_str(&body).ok()?;
    let status_ok = val
        .get("status")
        .and_then(|s| s.as_str())
        .is_some_and(|s| s.eq_ignore_ascii_case("ok"));
    if !status_ok {
        return None;
    }

    let engine_label = val
        .get("engine")
        .and_then(|s| s.as_str())
        .map(ToString::to_string);
    let mut is_stub = json_indicates_stub(&val);

    let mut health_engine_proof = !is_stub && crate::boot::model::has_llama_health_proof(&val);
    let native_health_proof = !is_stub && crate::boot::model::is_native_engine_health(&val);
    let health_prism_proof = !is_stub && value_indicates_llama_prism(&val);
    let mut model_entry_prism_proof = false;
    let mut props_prism_proof = false;
    let mut props_fetched = false;
    let mut props_reported_ctx: Option<usize> = None;

    let mut health_model = val
        .get("model")
        .and_then(|s| s.as_str())
        .map(str::trim)
        .filter(|s| !s.is_empty())
        .map(ToString::to_string);
    let health_reported_ctx = val
        .get("max_context")
        .and_then(|v| v.as_u64())
        .or_else(|| val.get("n_ctx").and_then(|v| v.as_u64()))
        .filter(|&n| n > 0)
        .and_then(|n| usize::try_from(n).ok());
    let mut entry_reported_ctx: Option<usize> = None;
    let raw_compute_backend = val
        .get("compute_backend")
        .and_then(|s| s.as_str())
        .map(str::trim)
        .filter(|s| !s.is_empty());
    let parsed_compute_backend = raw_compute_backend.and_then(parse_health_compute_backend_kind);
    let parsed_accelerator_backend = raw_compute_backend.and_then(parse_health_accelerator_backend);
    let mut model_id = if is_stub { health_model.clone() } else { None };

    match http_get_loopback(port, "/v1/models", timeout) {
        LoopbackHttpResponse::Ok(models_body) => {
            match serde_json::from_str::<serde_json::Value>(&models_body) {
                Ok(mval) => {
                    if json_indicates_stub(&mval) {
                        is_stub = true;
                    }
                    if is_stub {
                        if model_id.is_none() {
                            model_id = health_model.clone().or_else(|| {
                                mval.get("data").and_then(|d| d.as_array()).and_then(|arr| {
                                    arr.iter().find_map(|item| {
                                        item.get("id")
                                            .and_then(|id| id.as_str())
                                            .map(str::trim)
                                            .filter(|s| !s.is_empty())
                                            .map(ToString::to_string)
                                    })
                                })
                            });
                        }
                    } else {
                        let verified_entries: Vec<(String, bool, bool, Option<usize>)> = mval
                            .get("data")
                            .and_then(|d| d.as_array())
                            .map(|arr| {
                                arr.iter()
                                    .filter(|item| !json_object_indicates_stub(item))
                                    .filter_map(|item| {
                                        let id = item
                                            .get("id")
                                            .and_then(|id| id.as_str())
                                            .map(str::trim)
                                            .filter(|s| !s.is_empty())?
                                            .to_string();
                                        let entry_proof =
                                            crate::boot::model::has_llama_model_entry_proof(item);
                                        let entry_prism = value_indicates_llama_prism(item);
                                        let item_ctx = item
                                            .get("max_model_len")
                                            .and_then(|v| v.as_u64())
                                            .or_else(|| {
                                                item.get("context_length").and_then(|v| v.as_u64())
                                            })
                                            .or_else(|| {
                                                item.get("meta")
                                                    .and_then(|m| m.get("n_ctx"))
                                                    .and_then(|v| v.as_u64())
                                            })
                                            .filter(|&n| n > 0)
                                            .and_then(|n| usize::try_from(n).ok());
                                        Some((id, entry_proof, entry_prism, item_ctx))
                                    })
                                    .collect()
                            })
                            .unwrap_or_default();

                        // If `/health` answered HTTP 200 without live slot/native telemetry
                        // (`health_engine_proof == false`), NEVER treat `/v1/models` `owned_by`
                        // (`entry_proof`) alone as neural engine proof! Query `/props` and
                        // require verified `total_slots > 0` + `n_ctx > 0` + agreeing model
                        // identity (`extract_llama_props_identity`), matching `verify_boot_server_ready`.
                        if !health_engine_proof
                            && !native_health_proof
                            && verified_entries
                                .iter()
                                .any(|(_, entry_proof, _, _)| *entry_proof)
                        {
                            props_fetched = true;
                            if let LoopbackHttpResponse::Ok(props_body) = http_get_loopback(
                                port,
                                "/props",
                                timeout.min(Duration::from_millis(250)),
                            ) {
                                if let Ok(pval) =
                                    serde_json::from_str::<serde_json::Value>(&props_body)
                                {
                                    if json_indicates_stub(&pval) {
                                        is_stub = true;
                                    } else {
                                        if props_indicate_llama_prism(&pval) {
                                            props_prism_proof = true;
                                        }
                                        props_reported_ctx =
                                            crate::boot::model::extract_llama_props_n_ctx(&pval);
                                        if let Some(props_id) =
                                            crate::boot::model::extract_llama_props_identity(&pval)
                                        {
                                            let agrees_with_health = match health_model.as_deref() {
                                                Some(hm) => health_model_matches_listed_id(
                                                    hm,
                                                    &props_id.model,
                                                ),
                                                None => {
                                                    health_model = Some(props_id.model.clone());
                                                    true
                                                }
                                            };
                                            if agrees_with_health {
                                                health_engine_proof = true;
                                                props_reported_ctx = Some(props_id.n_ctx);
                                            }
                                        }
                                    }
                                }
                            }
                        }

                        if !is_stub && health_engine_proof {
                            model_id = health_model.as_deref().and_then(|hm| {
                                verified_entries
                                    .into_iter()
                                    .find(|(listed_id, _, _, _)| {
                                        health_model_matches_listed_id(hm, listed_id)
                                    })
                                    .map(|(_, _, entry_prism, item_ctx)| {
                                        model_entry_prism_proof = entry_prism;
                                        entry_reported_ctx = item_ctx;
                                        hm.to_string()
                                    })
                            });
                        }
                    }
                }
                Err(_) => {
                    if !is_stub {
                        // A non-JSON 200 `/v1/models` response (e.g. SPA HTML fallback)
                        // disqualifies a live neural engine claim.
                        model_id = None;
                    }
                }
            }
        }
        LoopbackHttpResponse::NonOkStatus
        | LoopbackHttpResponse::InvalidHttp
        | LoopbackHttpResponse::Unreachable => {
            if !is_stub {
                // Server failed `/v1/models` (404/503, malformed HTTP, or closed/unreachable):
                // never treat `/health` alone as a verified live OpenAI-compatible neural engine.
                model_id = None;
            }
        }
    }

    let is_verified_neural = !is_stub && health_engine_proof && model_id.is_some();
    let is_in_process_rust = is_verified_neural && native_health_proof;
    let mut is_llama_prism = is_verified_neural
        && !is_in_process_rust
        && (health_prism_proof || model_entry_prism_proof || props_prism_proof);
    if is_verified_neural
        && !is_in_process_rust
        && !props_fetched
        && (!is_llama_prism || (entry_reported_ctx.is_none() && health_reported_ctx.is_none()))
    {
        if let LoopbackHttpResponse::Ok(props_body) =
            http_get_loopback(port, "/props", timeout.min(Duration::from_millis(250)))
        {
            if let Ok(pval) = serde_json::from_str::<serde_json::Value>(&props_body) {
                if !json_indicates_stub(&pval) {
                    if props_indicate_llama_prism(&pval) {
                        is_llama_prism = true;
                    }
                    if props_reported_ctx.is_none() {
                        props_reported_ctx = crate::boot::model::extract_llama_props_n_ctx(&pval);
                    }
                }
            }
        }
    }
    let context_length = if is_verified_neural {
        props_reported_ctx
            .or(entry_reported_ctx)
            .or(health_reported_ctx)
    } else {
        None
    };
    let engine_kind = if is_stub {
        Some(EngineKind::StubHarness)
    } else if is_in_process_rust {
        Some(EngineKind::InProcessRust)
    } else if is_verified_neural {
        if is_llama_prism {
            Some(EngineKind::ManagedLlamaPrism)
        } else {
            Some(EngineKind::ManagedLlamaUpstream)
        }
    } else {
        None
    };

    Some(LivePortHealth {
        port,
        is_stub,
        is_in_process_rust,
        engine_kind,
        model_id,
        engine_label,
        context_length,
        compute_backend: is_verified_neural
            .then_some(parsed_compute_backend)
            .flatten(),
        accelerator_backend: is_verified_neural
            .then_some(parsed_accelerator_backend)
            .flatten(),
    })
}

/// Extract an integer build number from `llama-server --version` stdout/stderr
/// (e.g. `"version: 12859 (abcdef)"` or `"llama-b12110"` -> `Some(12859)` / `Some(12110)`).
pub fn parse_llama_version_build_number(text: &str) -> Option<u32> {
    for line in text.lines() {
        let lower = line.to_ascii_lowercase();
        if let Some(rest) = lower.split("version:").nth(1) {
            if let Some(tok) = rest.split_whitespace().next() {
                let digits = tok.trim_start_matches('b');
                if let Ok(n) = digits.parse::<u32>() {
                    if n >= 1000 {
                        return Some(n);
                    }
                }
            }
        }
        for tok in lower.split(|c: char| !c.is_ascii_alphanumeric()) {
            if let Some(num_str) = tok.strip_prefix('b') {
                if (4..=6).contains(&num_str.len()) && num_str.chars().all(|c| c.is_ascii_digit()) {
                    if let Ok(n) = num_str.parse::<u32>() {
                        return Some(n);
                    }
                }
            }
        }
    }
    None
}

/// Quickly run `<bin> --version` in a sanitized process group with a bounded 2s
/// timeout and 64 KiB output cap via [`crate::boot::model::probe_llama_binary_version_bounded`]
/// so forked descendants can never leak or deadlock (`P1 #6.5`).
pub fn inspect_llama_binary_build(bin: &Path) -> Option<u32> {
    let combined =
        crate::boot::model::probe_llama_binary_version_bounded(bin, Duration::from_millis(2_000))?;
    parse_llama_version_build_number(&combined)
}

fn archive_backs_binary_digest(
    archive_path: &Path,
    pack: &RuntimePackSpec,
    expected_bin_sha256: &str,
) -> bool {
    use std::sync::atomic::{AtomicU64, Ordering};

    use crate::boot::model::sha256_file;

    static VERIFY_SEQ: AtomicU64 = AtomicU64::new(0);

    let Ok(meta) = std::fs::symlink_metadata(archive_path) else {
        return false;
    };
    if meta.file_type().is_symlink() || !meta.file_type().is_file() || meta.len() != pack.size_bytes
    {
        return false;
    }
    let Ok(archive_sha) = sha256_file(archive_path) else {
        return false;
    };
    if !archive_sha.eq_ignore_ascii_case(pack.sha256.trim()) {
        return false;
    }

    let seq = VERIFY_SEQ.fetch_add(1, Ordering::Relaxed);
    let verify_dir =
        std::env::temp_dir().join(format!("selfware-pack-verify-{}-{seq}", std::process::id()));
    let _ = std::fs::remove_dir_all(&verify_dir);
    if std::fs::create_dir_all(&verify_dir).is_err() {
        return false;
    }
    let strip_hint = matches!(
        pack.family,
        RuntimeFamily::LlamaUpstream | RuntimeFamily::LlamaPrism
    );
    let matched = extract_runtime_archive(archive_path, pack.archive_name, &verify_dir, strip_hint)
        .is_ok()
        && find_extracted_runtime_binary(&verify_dir, pack.family.binary_name(pack.os))
            .and_then(|extracted| sha256_file(&extracted).ok())
            .is_some_and(|extracted_sha| extracted_sha.eq_ignore_ascii_case(expected_bin_sha256));
    let _ = std::fs::remove_dir_all(&verify_dir);
    matched
}

fn ancestor_marker_verified_pack_in<'a>(
    ancestor: &Path,
    bin: &Path,
    bin_len: u64,
    catalog: &'a [RuntimePackSpec],
) -> Option<&'a RuntimePackSpec> {
    use crate::boot::model::sha256_file;

    let marker_path = ancestor.join(PACK_SHA256_MARKER_FILE);
    let marker_meta = std::fs::symlink_metadata(&marker_path).ok()?;
    if marker_meta.file_type().is_symlink() || !marker_meta.file_type().is_file() {
        return None;
    }
    let raw = std::fs::read_to_string(&marker_path).ok()?;
    let marker = serde_json::from_str::<VerifiedPackMarker>(&raw).ok()?;
    let pack = catalog.iter().find(|p| {
        p.sha256
            .trim()
            .eq_ignore_ascii_case(marker.pack_sha256.trim())
    })?;
    let rel_matches = match marker.binary_rel_path.as_deref() {
        Some(expected_rel) => {
            relative_binary_path_key(ancestor, bin).as_deref() == Some(expected_rel)
        }
        None => true,
    };
    if !rel_matches
        || marker.binary_size != bin_len
        || marker.binary_sha256.len() != 64
        || !marker.binary_sha256.chars().all(|c| c.is_ascii_hexdigit())
    {
        return None;
    }
    let actual_bin_sha = sha256_file(bin).ok()?;
    if !actual_bin_sha.eq_ignore_ascii_case(&marker.binary_sha256) {
        return None;
    }

    // Never trust a `.pack-sha256` sidecar that merely echoes a public catalog
    // archive SHA-256 alongside the current binary's own SHA-256: require the
    // pinned archive file itself to be present, hash to `pack.sha256`, and
    // extract an executable matching `actual_bin_sha`.
    let mut search_dir_opt = Some(ancestor);
    for _ in 0..4 {
        let Some(search_dir) = search_dir_opt else {
            break;
        };
        let archive_candidate = search_dir.join(pack.archive_name);
        if archive_backs_binary_digest(&archive_candidate, pack, &actual_bin_sha) {
            return Some(pack);
        }
        search_dir_opt = search_dir.parent();
    }
    None
}

pub(crate) fn verified_pinned_pack_for_binary_in<'a>(
    bin: &Path,
    catalog: &'a [RuntimePackSpec],
) -> Option<&'a RuntimePackSpec> {
    let meta = std::fs::symlink_metadata(bin).ok()?;
    if meta.file_type().is_symlink() || !meta.file_type().is_file() || meta.len() == 0 {
        return None;
    }

    let mut ancestor_opt = bin.parent();
    for _ in 0..4 {
        let Some(ancestor) = ancestor_opt else {
            break;
        };
        if let Some(pack) = ancestor_marker_verified_pack_in(ancestor, bin, meta.len(), catalog) {
            return Some(pack);
        }
        ancestor_opt = ancestor.parent();
    }
    None
}

pub(crate) fn verified_pinned_pack_for_binary(bin: &Path) -> Option<&'static RuntimePackSpec> {
    verified_pinned_pack_for_binary_in(bin, RUNTIME_PACKS)
}

/// Build an honest [`EngineStatusReport`] by probing `ports` (`8787..=8797` in
/// production) over TCP/HTTP `/health`. Never claims `neural_inference: true` or
/// `endpoint: Some(...)` when no server is listening!
pub fn probe_local_engine_status(
    hw: &HardwareProfile,
    ports: impl IntoIterator<Item = u16>,
    active_kind_hint: Option<EngineKind>,
    discovered_bin: Option<&Path>,
    timeout: Duration,
) -> EngineStatusReport {
    probe_local_engine_status_with_catalog(
        hw,
        ports,
        active_kind_hint,
        discovered_bin,
        timeout,
        RUNTIME_PACKS,
    )
}

pub(crate) fn probe_local_engine_status_with_catalog(
    _hw: &HardwareProfile,
    ports: impl IntoIterator<Item = u16>,
    _active_kind_hint: Option<EngineKind>,
    discovered_bin: Option<&Path>,
    timeout: Duration,
    catalog: &[RuntimePackSpec],
) -> EngineStatusReport {
    let mut unverified_port: Option<u16> = None;
    for port in ports {
        if let Some(live) = probe_local_engine_port(port, timeout) {
            let endpoint = Some(format!("http://127.0.0.1:{}/v1", live.port));
            if live.is_stub {
                return EngineStatusReport {
                    kind: EngineKind::StubHarness,
                    neural_inference: false,
                    backend: super::AcceleratorBackend::CpuPortable,
                    backend_measured: false,
                    live_backend: None,
                    endpoint,
                    model_id: live.model_id,
                    detail: format!(
                        "Non-neural StubHarness listening on 127.0.0.1:{} (deterministic rule-based fallback, zero neural weights)",
                        live.port
                    ),
                };
            }
            let Some(confirmed_model_id) = live.model_id else {
                unverified_port.get_or_insert(live.port);
                continue;
            };
            let kind = if live.is_in_process_rust {
                EngineKind::InProcessRust
            } else {
                match live.engine_kind {
                    Some(EngineKind::ManagedLlamaPrism) => EngineKind::ManagedLlamaPrism,
                    Some(k) if k.is_neural() => k,
                    _ => EngineKind::ManagedLlamaUpstream,
                }
            };
            let base_detail = if kind == EngineKind::InProcessRust {
                format!(
                    "Verified live in-process pure-Rust neural inference server on 127.0.0.1:{} serving `{}`",
                    live.port, confirmed_model_id
                )
            } else {
                format!(
                    "Verified live neural inference server on 127.0.0.1:{} serving `{}`",
                    live.port, confirmed_model_id
                )
            };
            let (reported_backend, backend_measured, live_backend, detail) =
                match live.accelerator_backend {
                    Some(measured) => (measured, true, Some(measured), base_detail),
                    None => (
                        super::AcceleratorBackend::CpuPortable,
                        false,
                        None,
                        format!(
                            "{base_detail} (accelerator unmeasured: `/health` did not report a parseable `compute_backend`)"
                        ),
                    ),
                };
            return EngineStatusReport {
                kind,
                neural_inference: true,
                backend: reported_backend,
                backend_measured,
                live_backend,
                endpoint,
                model_id: Some(confirmed_model_id),
                detail,
            };
        }
    }

    let mut detail = match discovered_bin {
        Some(bin) => match std::fs::symlink_metadata(bin) {
            Ok(meta) if !meta.file_type().is_symlink() && meta.file_type().is_file() => {
                let digest_verified = verified_pinned_pack_for_binary_in(bin, catalog).is_some();
                match inspect_llama_binary_build(bin) {
                    Some(build) if build < MIN_RECOMMENDED_LLAMA_BUILD => format!(
                        "No local inference server listening on 127.0.0.1:8787..=8797. On-disk binary at {} reports build b{build} — WARNING: older than required b{MIN_RECOMMENDED_LLAMA_BUILD} (upgrade via `selfware boot` for inkling2_loop/lfm3/Q2_0 support).",
                        bin.display()
                    ),
                    Some(build) if digest_verified => format!(
                        "No local inference server listening on 127.0.0.1:8787..=8797 (standby). Verified on-disk binary at {} (build b{build}, pinned runtime pack SHA-256 matched).",
                        bin.display()
                    ),
                    Some(build) => format!(
                        "No local inference server listening on 127.0.0.1:8787..=8797 (standby). On-disk binary at {} reported build b{build} via --version (digest unverified).",
                        bin.display()
                    ),
                    None if digest_verified => format!(
                        "No local inference server listening on 127.0.0.1:8787..=8797 (standby). Verified on-disk binary present at {} (pinned runtime pack SHA-256 matched).",
                        bin.display()
                    ),
                    None => format!(
                        "No local inference server listening on 127.0.0.1:8787..=8797 (standby). On-disk binary present at {} (digest unverified).",
                        bin.display()
                    ),
                }
            }
            Ok(meta) if meta.file_type().is_symlink() => format!(
                "No local inference server listening on 127.0.0.1:8787..=8797 (standby). Refused symlinked binary path at {} (digest unverified).",
                bin.display()
            ),
            _ => {
                "No local inference server listening on 127.0.0.1:8787..=8797 and no on-disk llama-server binary installed yet (run `selfware boot` or `SELFWARE_BOOT_MODEL=lfm3-1.7b-gsq-1gb selfware`).".to_string()
            }
        },
        None => {
            "No local inference server listening on 127.0.0.1:8787..=8797 and no on-disk llama-server binary installed yet (run `selfware boot` or `SELFWARE_BOOT_MODEL=lfm3-1.7b-gsq-1gb selfware`).".to_string()
        }
    };

    if let Some(port) = unverified_port {
        detail = format!(
            "Unverified HTTP listener on 127.0.0.1:{port} answered `/health` without verified neural engine telemetry and `/v1/models` proof. {detail}"
        );
    }

    EngineStatusReport {
        kind: EngineKind::StandbyNoServer,
        neural_inference: false,
        backend: super::AcceleratorBackend::CpuPortable,
        backend_measured: false,
        live_backend: None,
        endpoint: None,
        model_id: None,
        detail,
    }
}

// ============================================================================
// Pure-Rust Strata `--serve` Stdin/Stdout IPC Codec
// Allows `selfware` to drive `strata-inkling --serve` directly from Rust,
// eliminating Strata's 44–90 MiB Python `strata-control` / `server.py` layer.
// ============================================================================

/// Outbound generation request encoded for Strata's `--serve` stdin protocol.
#[derive(Debug, Clone, PartialEq)]
pub struct StrataIpcGenRequest {
    pub prompt_tokens: Vec<u32>,
    pub max_tokens: usize,
    pub temperature: f32,
    pub top_p: f32,
    pub top_k: u32,
    pub seed: u64,
}

/// Inbound line event parsed from Strata's `--serve` stdout protocol
/// (verified against live `strata-inkling 0.1.70`).
#[derive(Debug, Clone, PartialEq, Eq)]
pub enum StrataIpcEvent {
    /// Startup engine metadata line (`INFO engine=strata-inkling-...`).
    Info(String),
    /// Handshake readiness line (`READY <max_context> stop hold holdb`).
    Ready,
    /// Prefill progress line (`PP <done> <total> <ms> <tps>`).
    PrefillProgress { done: usize, total: usize },
    /// Streamed output token (`T <id>`, `T <req_id> <id>`, `BT <slot> <id>`, or legacy `TOK <id>`).
    Token { token_id: u32 },
    /// Generation completion line (`DONE ...` / `BDONE ...`) with extracted finish reason.
    Done { finish_reason: String },
    /// Engine error line (`ERR <message>`).
    Error { message: String },
    /// Unrecognized or auxiliary response line (`HELLO ok ...`, `STATS ...`, `BADM ...`, etc.).
    Unknown(String),
}

/// Format a Strata v0.2+ `--serve` `GEN` command line:
/// `GEN <max_tokens> temperature=<temp> top_p=<top_p> top_k=<top_k> seed=<seed> <ids_csv>\n`
pub fn encode_strata_gen_command(req: &StrataIpcGenRequest) -> String {
    let ids_csv = req
        .prompt_tokens
        .iter()
        .map(u32::to_string)
        .collect::<Vec<_>>()
        .join(",");
    format!(
        "GEN {} temperature={:.4} top_p={:.4} top_k={} seed={} {}\n",
        req.max_tokens, req.temperature, req.top_p, req.top_k, req.seed, ids_csv
    )
}

/// Extract the finish reason from a Strata `--serve` `DONE` payload.
///
/// Supports both the live `strata-inkling 0.1.70` telemetry forms:
/// - `GEN`: `DONE <n_gen> <n_prompt> <prefill_ms> <decode_ms> <reason> [draft_acc draft_tot cached]`
/// - `GENERATE`: `DONE <req_id> <n_gen> <n_prompt> <prefill_ms> <decode_ms> <reason> [draft_acc draft_tot cached]`
///
/// Also supports simplified single-reason forms (`DONE`, `DONE eos`, `DONE stop`).
fn extract_strata_done_reason(rest: &str) -> String {
    let fields: Vec<&str> = rest.split_whitespace().collect();
    if fields.is_empty() {
        return "stop".to_string();
    }
    if fields.len() >= 5
        && fields[0].parse::<i64>().is_ok()
        && fields[1].parse::<i64>().is_ok()
        && fields[2].parse::<f64>().is_ok()
        && fields[3].parse::<f64>().is_ok()
    {
        return fields[4].to_string();
    }
    if fields.len() >= 6
        && fields[1].parse::<i64>().is_ok()
        && fields[2].parse::<i64>().is_ok()
        && fields[3].parse::<f64>().is_ok()
        && fields[4].parse::<f64>().is_ok()
    {
        return fields[5].to_string();
    }
    rest.trim().to_string()
}

/// Extract the finish reason from a Strata `--serve` `BDONE` payload.
///
/// Supports both live `BDONE <slot> <n_gen> <reason> <decode_ms> read=<ms>...`
/// and simplified `BDONE [reason]` forms.
fn extract_strata_bdone_reason(rest: &str) -> String {
    let fields: Vec<&str> = rest.split_whitespace().collect();
    if fields.is_empty() {
        return "stop".to_string();
    }
    if fields.len() >= 3 && fields[0].parse::<i64>().is_ok() && fields[1].parse::<i64>().is_ok() {
        return fields[2].to_string();
    }
    rest.trim().to_string()
}

/// Parse one stdout line emitted by `strata-inkling --serve` (verified against
/// live `strata-inkling 0.1.70`, including `INFO`, `READY <max_ctx> stop hold holdb`,
/// `PP`, `T <id>`, `T <req_id> <id>`, `BT <slot> <id>`, legacy `TOK <id>`,
/// telemetry `DONE`/`BDONE`, and `ERR`).
pub fn parse_strata_ipc_line(line: &str) -> StrataIpcEvent {
    let trimmed = line.trim();
    if let Some(rest) = trimmed.strip_prefix("INFO ") {
        return StrataIpcEvent::Info(rest.trim().to_string());
    }
    if trimmed == "READY" || trimmed.starts_with("READY ") {
        return StrataIpcEvent::Ready;
    }
    if let Some(rest) = trimmed.strip_prefix("PP ") {
        let mut parts = rest.split_whitespace();
        if let (Some(done_s), Some(total_s)) = (parts.next(), parts.next()) {
            if let (Ok(done), Ok(total)) = (done_s.parse::<usize>(), total_s.parse::<usize>()) {
                return StrataIpcEvent::PrefillProgress { done, total };
            }
        }
    }
    if let Some(rest) = trimmed.strip_prefix("T ") {
        let parts: Vec<&str> = rest.split_whitespace().collect();
        if parts.len() == 1 {
            if let Ok(token_id) = parts[0].parse::<u32>() {
                return StrataIpcEvent::Token { token_id };
            }
        } else if parts.len() == 2 {
            // `GENERATE <req_id>` token frame: `T <req_id> <token_id>`
            if let Ok(token_id) = parts[1].parse::<u32>() {
                return StrataIpcEvent::Token { token_id };
            }
        }
    }
    if let Some(rest) = trimmed.strip_prefix("BT ") {
        let parts: Vec<&str> = rest.split_whitespace().collect();
        // `BGEN <slot>` token frame: `BT <slot> <token_id>`
        if parts.len() == 2 && parts[0].parse::<u32>().is_ok() {
            if let Ok(token_id) = parts[1].parse::<u32>() {
                return StrataIpcEvent::Token { token_id };
            }
        }
    }
    if let Some(rest) = trimmed.strip_prefix("TOK ") {
        if let Some(tok_str) = rest.split_whitespace().next() {
            if let Ok(token_id) = tok_str.parse::<u32>() {
                return StrataIpcEvent::Token { token_id };
            }
        }
    }
    if trimmed == "DONE" {
        return StrataIpcEvent::Done {
            finish_reason: "stop".to_string(),
        };
    }
    if let Some(rest) = trimmed.strip_prefix("DONE ") {
        return StrataIpcEvent::Done {
            finish_reason: extract_strata_done_reason(rest),
        };
    }
    if trimmed == "BDONE" {
        return StrataIpcEvent::Done {
            finish_reason: "stop".to_string(),
        };
    }
    if let Some(rest) = trimmed.strip_prefix("BDONE ") {
        return StrataIpcEvent::Done {
            finish_reason: extract_strata_bdone_reason(rest),
        };
    }
    if trimmed == "ERR" {
        return StrataIpcEvent::Error {
            message: String::new(),
        };
    }
    if let Some(rest) = trimmed.strip_prefix("ERR ") {
        return StrataIpcEvent::Error {
            message: rest.trim().to_string(),
        };
    }
    StrataIpcEvent::Unknown(trimmed.to_string())
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::boot::model::{BONSAI_27B_MODEL_ID, INKLING_2_MINI_MODEL_ID};

    #[test]
    fn cuda_driver_gate_multi_gpu_split_and_side_by_side_toolkit_discovery() {
        // 1. CUDA 11.8 + Vulkan -> Vulkan (`gpu_layers = 99`) with honest diagnostic note.
        let hw_118_vk = HardwareProfile::from_json_str(
            r#"{"os":"linux","arch":"x86_64","cpu_brand":"CPU","cpu_cores":16,"cpu_isa":"X86Avx2Fma","ram_total_mb":65536,"ram_available_mb":48000,"ram_available_measured":true,"cuda_driver_version":[11,8],"vulkan_available":true,"gpus":[{"vendor":"Nvidia","name":"RTX 3090","vram_total_mb":24576,"vram_free_mb":22500,"vram_free_measured":true,"unified_memory":false}]}"#,
        )
        .unwrap();
        let p_vk = plan_cohort_execution(
            INKLING_2_MINI_MODEL_ID,
            Path::new("/tmp/m.gguf"),
            8787,
            32_768,
            &hw_118_vk,
            None,
            false,
        )
        .unwrap();
        assert_eq!(p_vk.backend, AcceleratorBackend::Vulkan);
        assert_eq!(p_vk.gpu_layers, 99);
        assert!(p_vk.notes.iter().any(|n| n.contains(
            "CUDA driver 11.8 is older than prebuilt pack requirement CUDA 12.8; routing to vulkan"
        )));

        // 2. CUDA 11.8 + NO Vulkan -> CPU (`gpu_layers = 0`).
        let mut hw_118_cpu = hw_118_vk.clone();
        hw_118_cpu.vulkan_available = false;
        let p_cpu = plan_cohort_execution(
            INKLING_2_MINI_MODEL_ID,
            Path::new("/tmp/m.gguf"),
            8787,
            32_768,
            &hw_118_cpu,
            None,
            false,
        )
        .unwrap();
        assert_eq!(p_cpu.backend, AcceleratorBackend::CpuX86Avx2);
        assert_eq!(p_cpu.gpu_layers, 0);

        // 3. CUDA 12.8 -> NvidiaCuda (`gpu_layers = 99`).
        let mut hw_128 = hw_118_vk.clone();
        hw_128.cuda_driver_version = Some((12, 8));
        let p_128 = plan_cohort_execution(
            INKLING_2_MINI_MODEL_ID,
            Path::new("/tmp/m.gguf"),
            8787,
            32_768,
            &hw_128,
            None,
            false,
        )
        .unwrap();
        assert_eq!(p_128.backend, AcceleratorBackend::NvidiaCuda);
        assert_eq!(p_128.gpu_layers, 99);

        // 4. Heterogeneous dual-GPU (GTX 1060 6 GiB + RTX 4090 24 GiB) running Bonsai-27B -> `--main-gpu 1 --split-mode none`.
        let hw_hetero = HardwareProfile::from_json_str(
            r#"{"os":"windows","arch":"x86_64","cpu_brand":"CPU","cpu_cores":16,"cpu_isa":"X86Avx2Fma","ram_total_mb":65536,"ram_available_mb":48000,"ram_available_measured":true,"cuda_driver_version":[12,4],"vulkan_available":true,"gpus":[{"vendor":"Nvidia","name":"GTX 1060","vram_total_mb":6144,"vram_free_mb":5500,"vram_free_measured":true,"unified_memory":false},{"vendor":"Nvidia","name":"RTX 4090","vram_total_mb":24576,"vram_free_mb":22500,"vram_free_measured":true,"unified_memory":false}]}"#,
        )
        .unwrap();
        let p_hetero = plan_cohort_execution(
            BONSAI_27B_MODEL_ID,
            Path::new("C:/m.gguf"),
            8787,
            32_768,
            &hw_hetero,
            None,
            false,
        )
        .unwrap();
        assert!(p_hetero
            .server_args
            .windows(4)
            .any(|w| w == ["--main-gpu", "1", "--split-mode", "none"]));

        // 5. Dual 12 GiB RTX 3060 (`2x 11 GiB` free = 22 GiB pooled) running Inkling-2-Mini @ 64k -> `--main-gpu 0 --split-mode layer --tensor-split 11000,11000`.
        let hw_pooled = HardwareProfile::from_json_str(
            r#"{"os":"linux","arch":"x86_64","cpu_brand":"CPU","cpu_cores":16,"cpu_isa":"X86Avx2Fma","ram_total_mb":65536,"ram_available_mb":48000,"ram_available_measured":true,"cuda_driver_version":[12,8],"vulkan_available":true,"gpus":[{"vendor":"Nvidia","name":"RTX 3060 #0","vram_total_mb":12288,"vram_free_mb":11000,"vram_free_measured":true,"unified_memory":false},{"vendor":"Nvidia","name":"RTX 3060 #1","vram_total_mb":12288,"vram_free_mb":11000,"vram_free_measured":true,"unified_memory":false}]}"#,
        )
        .unwrap();
        let p_pooled = plan_cohort_execution(
            INKLING_2_MINI_MODEL_ID,
            Path::new("/tmp/m.gguf"),
            8787,
            65_536,
            &hw_pooled,
            None,
            false,
        )
        .unwrap();
        assert!(p_pooled.server_args.windows(6).any(|w| {
            w == [
                "--main-gpu",
                "0",
                "--split-mode",
                "layer",
                "--tensor-split",
                "11000,11000",
            ]
        }));

        // 6. NVIDIA GPU with unmeasured `cuda_driver_version: None` MUST fail closed on CUDA packs,
        //    routing to Vulkan (when available) or CPU with an explicit unmeasured-driver note!
        let mut hw_unmeasured_cuda_vk = hw_118_vk.clone();
        hw_unmeasured_cuda_vk.cuda_driver_version = None;
        hw_unmeasured_cuda_vk.vulkan_available = true;
        let (pack_vk, note_vk) = select_runtime_pack_for_hardware(
            RuntimeFamily::LlamaUpstream,
            &hw_unmeasured_cuda_vk,
            AcceleratorBackend::NvidiaCuda,
        );
        assert_eq!(pack_vk.map(|p| p.backend), Some(AcceleratorBackend::Vulkan));
        let note_vk_str = note_vk.expect("must emit unmeasured CUDA driver note");
        assert!(note_vk_str.contains("unmeasured"), "{note_vk_str}");

        let mut hw_unmeasured_cuda_cpu = hw_unmeasured_cuda_vk.clone();
        hw_unmeasured_cuda_cpu.vulkan_available = false;
        let (pack_cpu, note_cpu) = select_runtime_pack_for_hardware(
            RuntimeFamily::LlamaUpstream,
            &hw_unmeasured_cuda_cpu,
            AcceleratorBackend::NvidiaCuda,
        );
        assert_eq!(
            pack_cpu.map(|p| p.backend),
            Some(AcceleratorBackend::CpuX86Avx2)
        );
        let note_cpu_str = note_cpu.expect("must emit unmeasured CUDA driver note");
        assert!(note_cpu_str.contains("unmeasured"), "{note_cpu_str}");

        let (strata_none, note_strata) = select_runtime_pack_for_hardware(
            RuntimeFamily::StrataInkling,
            &hw_unmeasured_cuda_vk,
            AcceleratorBackend::NvidiaCuda,
        );
        assert!(strata_none.is_none());
        assert!(note_strata.is_some_and(|n| n.contains("unmeasured")));
    }

    #[test]
    fn probe_local_engine_port_hardens_models_consistency_and_stub_detection() {
        use std::net::TcpListener;

        let hw = HardwareProfile::from_json_str(
            r#"{"os":"linux","arch":"x86_64","cpu_brand":"CPU","cpu_cores":8,"cpu_isa":"X86Avx2Fma","ram_total_mb":16384,"ram_available_mb":12000,"ram_available_measured":true,"gpus":[]}"#,
        )
        .unwrap();

        let spawn_two_request_mock =
            |health_resp: String, models_resp: String| -> (u16, std::thread::JoinHandle<()>) {
                let listener = TcpListener::bind(("127.0.0.1", 0)).unwrap();
                let port = listener.local_addr().unwrap().port();
                let handle = std::thread::spawn(move || {
                    for _ in 0..2 {
                        if let Ok((mut stream, _)) = listener.accept() {
                            let mut buf = [0u8; 512];
                            let n = stream.read(&mut buf).unwrap_or(0);
                            let req = String::from_utf8_lossy(&buf[..n]);
                            let resp = if req.starts_with("GET /v1/models") {
                                &models_resp
                            } else {
                                &health_resp
                            };
                            let _ = stream.write_all(resp.as_bytes());
                        }
                    }
                });
                (port, handle)
            };

        let json_200 = |body: &str| {
            format!(
                "HTTP/1.1 200 OK\r\nContent-Type: application/json\r\nContent-Length: {}\r\nConnection: close\r\n\r\n{}",
                body.len(),
                body
            )
        };

        // 1. `/health` sets `model`, but `/v1/models` actively replies 404, non-JSON HTML,
        // empty `data: []`, or a conflicting model ID -> MUST NOT report live neural inference.
        for bad_models in [
            "HTTP/1.1 404 Not Found\r\nContent-Length: 0\r\nConnection: close\r\n\r\n".to_string(),
            "HTTP/1.1 200 OK\r\nContent-Type: text/html\r\nContent-Length: 21\r\nConnection: close\r\n\r\n<!doctype html><html/>".to_string(),
            json_200(r#"{"object":"list","data":[]}"#),
            json_200(r#"{"object":"list","data":[{"id":"different-model"}]}"#),
        ] {
            let (port, srv) = spawn_two_request_mock(
                json_200(r#"{"status":"ok","model":"boot-assistant"}"#),
                bad_models.clone(),
            );
            let rep = probe_local_engine_status(&hw, [port], None, None, Duration::from_millis(250));
            srv.join().unwrap();
            assert_eq!(
                rep.kind,
                EngineKind::StandbyNoServer,
                "bad /v1/models must reject neural claim: {bad_models}"
            );
            assert!(!rep.neural_inference);
            assert!(rep.endpoint.is_none());
            assert!(rep.model_id.is_none());
        }

        // 2. Stub metadata on `/v1/models` (including `owned_by` / `engine` / `engine_kind`
        // without `is_stub` boolean) MUST classify as StubHarness with neural_inference=false.
        for stub_models in [
            json_200(
                r#"{"object":"list","engine":"stub-harness","data":[{"id":"boot-assistant"}]}"#,
            ),
            json_200(
                r#"{"object":"list","data":[{"id":"boot-assistant","owned_by":"functiongemma-270m-harness"}]}"#,
            ),
            json_200(
                r#"{"object":"list","data":[{"id":"boot-assistant","neural_inference":false}]}"#,
            ),
        ] {
            let (port, srv) = spawn_two_request_mock(
                json_200(r#"{"status":"ok","model":"boot-assistant"}"#),
                stub_models.clone(),
            );
            let rep =
                probe_local_engine_status(&hw, [port], None, None, Duration::from_millis(250));
            srv.join().unwrap();
            assert_eq!(
                rep.kind,
                EngineKind::StubHarness,
                "stub /v1/models must classify as StubHarness: {stub_models}"
            );
            assert!(!rep.neural_inference);
        }

        // 3. Native-Rust `/health` claim without a verified model ID MUST NOT report
        // `is_in_process_rust == true` or `engine_kind == Some(InProcessRust)`.
        let (port, srv) = spawn_two_request_mock(
            json_200(
                r#"{"status":"ok","engine":"selfware-rust-native","engine_kind":"in-process-rust","neural_inference":true,"is_stub":false}"#,
            ),
            "HTTP/1.1 404 Not Found\r\nContent-Length: 0\r\nConnection: close\r\n\r\n".to_string(),
        );
        let live = probe_local_engine_port(port, Duration::from_millis(250))
            .expect("live listener answered /health");
        srv.join().unwrap();
        assert!(!live.is_stub);
        assert!(!live.is_in_process_rust);
        assert_eq!(live.engine_kind, None);
        assert_eq!(live.model_id, None);

        // 4. Non-200 HTTP status line containing `" 200 "` in the reason phrase is rejected.
        let listener = TcpListener::bind(("127.0.0.1", 0)).unwrap();
        let bad_status_port = listener.local_addr().unwrap().port();
        let srv = std::thread::spawn(move || {
            if let Ok((mut stream, _)) = listener.accept() {
                let mut buf = [0u8; 512];
                let _ = stream.read(&mut buf);
                let body = r#"{"status":"ok","model":"boot-assistant"}"#;
                let resp = format!(
                    "HTTP/1.1 500 Error 200\r\nContent-Type: application/json\r\nContent-Length: {}\r\nConnection: close\r\n\r\n{}",
                    body.len(),
                    body
                );
                let _ = stream.write_all(resp.as_bytes());
            }
        });
        assert!(probe_local_engine_port(bad_status_port, Duration::from_millis(250)).is_none());
        srv.join().unwrap();

        // 5. 1-request mock server answering `{"status":"ok","model":"boot-assistant"}` with
        // `/v1/models` unreachable MUST NOT claim live neural inference or an endpoint.
        let one_shot_listener = TcpListener::bind(("127.0.0.1", 0)).unwrap();
        let one_shot_port = one_shot_listener.local_addr().unwrap().port();
        let srv = std::thread::spawn(move || {
            if let Ok((mut stream, _)) = one_shot_listener.accept() {
                let mut buf = [0u8; 512];
                let _ = stream.read(&mut buf);
                let resp = json_200(r#"{"status":"ok","model":"boot-assistant"}"#);
                let _ = stream.write_all(resp.as_bytes());
            }
        });
        let one_shot_rep =
            probe_local_engine_status(&hw, [one_shot_port], None, None, Duration::from_millis(250));
        srv.join().unwrap();
        assert_eq!(one_shot_rep.kind, EngineKind::StandbyNoServer);
        assert!(!one_shot_rep.neural_inference);
        assert!(one_shot_rep.endpoint.is_none());
        assert!(one_shot_rep.model_id.is_none());

        // 6. Bare `{"status":"ok"}` + id-only `/v1/models` row (even chunked) lacks llama/native
        // proof and MUST stay unverified (`neural_inference == false`, `endpoint == None`).
        let bare_chunk_payload = r#"{"object":"list","data":[{"id":"boot-assistant"}]}"#;
        let bare_chunked_models = format!(
            "HTTP/1.1 200 OK\r\nContent-Type: application/json\r\nTransfer-Encoding: chunked\r\nConnection: close\r\n\r\n{:x}\r\n{}\r\n0\r\n\r\n",
            bare_chunk_payload.len(),
            bare_chunk_payload
        );
        let (bare_chunk_port, srv) =
            spawn_two_request_mock(json_200(r#"{"status":"ok"}"#), bare_chunked_models);
        let bare_chunk_rep = probe_local_engine_status(
            &hw,
            [bare_chunk_port],
            None,
            None,
            Duration::from_millis(250),
        );
        srv.join().unwrap();
        assert_eq!(bare_chunk_rep.kind, EngineKind::StandbyNoServer);
        assert!(!bare_chunk_rep.neural_inference);
        assert!(bare_chunk_rep.endpoint.is_none());
        assert!(bare_chunk_rep.model_id.is_none());

        // 7. `/health` HTTP 200 without live slot/native engine telemetry (`{"status":"ok","model":"boot-assistant"}`)
        //    paired ONLY with `/v1/models` `owned_by: "llamacpp"` (and no verified `/props` `total_slots > 0`)
        //    MUST NOT be marked as a verified neural server!
        let owned_only_chunk_payload = r#"{"object":"list","data":[{"id":"boot-assistant","owned_by":"llamacpp","meta":{"n_ctx":32768}}]}"#;
        let owned_only_chunked_models = format!(
            "HTTP/1.1 200 OK\r\nContent-Type: application/json\r\nTransfer-Encoding: chunked\r\nConnection: close\r\n\r\n{:x}\r\n{}\r\n0\r\n\r\n",
            owned_only_chunk_payload.len(),
            owned_only_chunk_payload
        );
        let listener_owned_only = TcpListener::bind(("127.0.0.1", 0)).unwrap();
        let owned_only_port = listener_owned_only.local_addr().unwrap().port();
        let srv = std::thread::spawn(move || {
            for _ in 0..3 {
                if let Ok((mut stream, _)) = listener_owned_only.accept() {
                    let mut buf = [0u8; 512];
                    let n = stream.read(&mut buf).unwrap_or(0);
                    let req = String::from_utf8_lossy(&buf[..n]);
                    let resp = if req.starts_with("GET /v1/models") {
                        owned_only_chunked_models.clone()
                    } else if req.starts_with("GET /props") {
                        "HTTP/1.1 404 Not Found\r\nContent-Length: 0\r\nConnection: close\r\n\r\n"
                            .to_string()
                    } else {
                        json_200(r#"{"status":"ok","model":"boot-assistant"}"#)
                    };
                    let _ = stream.write_all(resp.as_bytes());
                }
            }
        });
        let owned_only_live = probe_local_engine_port(owned_only_port, Duration::from_millis(250))
            .expect("listener answered /health");
        srv.join().unwrap();
        assert!(!owned_only_live.is_stub);
        assert_eq!(owned_only_live.engine_kind, None);
        assert_eq!(owned_only_live.model_id, None);
        assert_eq!(owned_only_live.context_length, None);

        // 7b. Chunked `/v1/models` + real `/health` slot telemetry (`slots_idle: 1`) succeeds,
        //     and when context length is omitted (or only `meta.n_ctx_train` is present),
        //     `LivePortHealth.context_length` remains `None` (never synthesized as `Some(32768)`).
        let unmeasured_ctx_chunk_payload = r#"{"object":"list","data":[{"id":"boot-assistant","owned_by":"llamacpp","meta":{"n_ctx_train":262144}}]}"#;
        let unmeasured_ctx_chunked_models = format!(
            "HTTP/1.1 200 OK\r\nContent-Type: application/json\r\nTransfer-Encoding: chunked\r\nConnection: close\r\n\r\n{:x}\r\n{}\r\n0\r\n\r\n",
            unmeasured_ctx_chunk_payload.len(),
            unmeasured_ctx_chunk_payload
        );
        let listener_unmeasured_ctx = TcpListener::bind(("127.0.0.1", 0)).unwrap();
        let unmeasured_ctx_port = listener_unmeasured_ctx.local_addr().unwrap().port();
        let srv = std::thread::spawn(move || {
            for _ in 0..3 {
                if let Ok((mut stream, _)) = listener_unmeasured_ctx.accept() {
                    let mut buf = [0u8; 512];
                    let n = stream.read(&mut buf).unwrap_or(0);
                    let req = String::from_utf8_lossy(&buf[..n]);
                    let resp = if req.starts_with("GET /v1/models") {
                        unmeasured_ctx_chunked_models.clone()
                    } else if req.starts_with("GET /props") {
                        "HTTP/1.1 404 Not Found\r\nContent-Length: 0\r\nConnection: close\r\n\r\n"
                            .to_string()
                    } else {
                        json_200(r#"{"status":"ok","slots_idle":1,"model":"boot-assistant"}"#)
                    };
                    let _ = stream.write_all(resp.as_bytes());
                }
            }
        });
        let verified_no_ctx =
            probe_local_engine_port(unmeasured_ctx_port, Duration::from_millis(250))
                .expect("verified live port");
        srv.join().unwrap();
        assert_eq!(
            verified_no_ctx.engine_kind,
            Some(EngineKind::ManagedLlamaUpstream)
        );
        assert_eq!(verified_no_ctx.model_id.as_deref(), Some("boot-assistant"));
        assert_eq!(
            verified_no_ctx.context_length, None,
            "missing active context window must stay None rather than storing Some(32768)"
        );

        // 8. Bare `{"status":"ok"}` + meta-only `/v1/models` row (no llama/native `owned_by`)
        // MUST stay unverified (`neural_inference == false`, `endpoint == None`).
        let meta_only_models = json_200(
            r#"{"object":"list","data":[{"id":"boot-assistant","meta":{"n_ctx":32768}}]}"#,
        );
        let (meta_only_port, srv) =
            spawn_two_request_mock(json_200(r#"{"status":"ok"}"#), meta_only_models);
        let meta_only_rep = probe_local_engine_status(
            &hw,
            [meta_only_port],
            None,
            None,
            Duration::from_millis(250),
        );
        srv.join().unwrap();
        assert_eq!(meta_only_rep.kind, EngineKind::StandbyNoServer);
        assert!(!meta_only_rep.neural_inference);
        assert!(meta_only_rep.endpoint.is_none());
        assert!(meta_only_rep.model_id.is_none());
    }

    #[test]
    fn slice9_probe_honesty_for_prism_hint_and_unmeasured_stub_standby_backend() {
        use std::net::TcpListener;

        let hw_apple = HardwareProfile::from_json_str(
            r#"{"os":"macos","arch":"aarch64","cpu_brand":"Apple M3","cpu_cores":8,"cpu_isa":"Arm64NeonDotProd","ram_total_mb":16384,"ram_available_mb":12288,"ram_available_measured":true,"gpus":[{"vendor":"Apple","name":"Apple M3","vram_total_mb":16384,"vram_free_mb":12288,"vram_free_measured":true,"unified_memory":true}]}"#,
        )
        .unwrap();

        // 1. StandbyNoServer never copies hw.preferred_backend() (AppleMetal).
        let closed_listener = std::net::TcpListener::bind(("127.0.0.1", 0)).unwrap();
        let closed_port = closed_listener.local_addr().unwrap().port();
        drop(closed_listener);
        let standby = probe_local_engine_status(
            &hw_apple,
            [closed_port],
            Some(EngineKind::ManagedLlamaPrism),
            None,
            Duration::from_millis(100),
        );
        assert_eq!(standby.kind, EngineKind::StandbyNoServer);
        assert!(!standby.backend_measured);
        assert_eq!(standby.backend, AcceleratorBackend::CpuPortable);
        assert_eq!(standby.live_backend, None);

        // 2. StubHarness never copies hw.preferred_backend() (AppleMetal).
        let stub_listener = TcpListener::bind(("127.0.0.1", 0)).unwrap();
        let stub_port = stub_listener.local_addr().unwrap().port();
        let stub_srv = std::thread::spawn(move || {
            if let Ok((mut s, _)) = stub_listener.accept() {
                let mut buf = [0u8; 512];
                let _ = s.read(&mut buf);
                let body = r#"{"status":"ok","engine":"stub-harness","model":"boot-assistant","is_stub":true}"#;
                let resp = format!(
                    "HTTP/1.1 200 OK\r\nContent-Type: application/json\r\nContent-Length: {}\r\nConnection: close\r\n\r\n{}",
                    body.len(),
                    body
                );
                let _ = s.write_all(resp.as_bytes());
            }
        });
        let stub_rep = probe_local_engine_status(
            &hw_apple,
            [stub_port],
            None,
            None,
            Duration::from_millis(250),
        );
        stub_srv.join().unwrap();
        assert_eq!(stub_rep.kind, EngineKind::StubHarness);
        assert!(!stub_rep.backend_measured);
        assert_eq!(stub_rep.backend, AcceleratorBackend::CpuPortable);
        assert_eq!(stub_rep.live_backend, None);

        // 3. Model ID substring ("bonsai" / "ptq1") + active_kind_hint NEVER classifies
        //    ManagedLlamaPrism without explicit /health or /props Prism proof.
        let spawn_n_req_mock = |expected_reqs: usize,
                                health_body: &'static str,
                                models_body: &'static str,
                                props_body: Option<&'static str>| {
            let listener = TcpListener::bind(("127.0.0.1", 0)).unwrap();
            let port = listener.local_addr().unwrap().port();
            let handle = std::thread::spawn(move || {
                for _ in 0..expected_reqs {
                    if let Ok((mut s, _)) = listener.accept() {
                        let mut buf = [0u8; 512];
                        let n = s.read(&mut buf).unwrap_or(0);
                        let req = String::from_utf8_lossy(&buf[..n]);
                        let resp = if req.starts_with("GET /v1/models") {
                            format!(
                                "HTTP/1.1 200 OK\r\nContent-Type: application/json\r\nContent-Length: {}\r\nConnection: close\r\n\r\n{}",
                                models_body.len(),
                                models_body
                            )
                        } else if req.starts_with("GET /props") {
                            match props_body {
                                Some(pb) => format!(
                                    "HTTP/1.1 200 OK\r\nContent-Type: application/json\r\nContent-Length: {}\r\nConnection: close\r\n\r\n{}",
                                    pb.len(),
                                    pb
                                ),
                                None => "HTTP/1.1 404 Not Found\r\nContent-Length: 0\r\nConnection: close\r\n\r\n".to_string(),
                            }
                        } else {
                            format!(
                                "HTTP/1.1 200 OK\r\nContent-Type: application/json\r\nContent-Length: {}\r\nConnection: close\r\n\r\n{}",
                                health_body.len(),
                                health_body
                            )
                        };
                        let _ = s.write_all(resp.as_bytes());
                    }
                }
            });
            (port, handle)
        };

        let (upstream_port, srv) = spawn_n_req_mock(
            3,
            r#"{"status":"ok","slots_idle":1,"model":"ternary-bonsai-2.5-27b-ptq1"}"#,
            r#"{"object":"list","data":[{"id":"ternary-bonsai-2.5-27b-ptq1","owned_by":"llamacpp"}]}"#,
            Some(r#"{"default_generation_settings":{"n_ctx":32768}}"#),
        );
        let upstream_rep = probe_local_engine_status(
            &hw_apple,
            [upstream_port],
            Some(EngineKind::ManagedLlamaPrism),
            None,
            Duration::from_millis(250),
        );
        srv.join().unwrap();
        assert_eq!(upstream_rep.kind, EngineKind::ManagedLlamaUpstream);

        // 4. Explicit Prism proof in /props classifies ManagedLlamaPrism.
        let (props_prism_port, srv) = spawn_n_req_mock(
            3,
            r#"{"status":"ok","slots_idle":1,"model":"custom-model"}"#,
            r#"{"object":"list","data":[{"id":"custom-model","owned_by":"llamacpp"}]}"#,
            Some(r#"{"engine":"llama-prism","prism_hadamard":true}"#),
        );
        let props_prism_rep = probe_local_engine_status(
            &hw_apple,
            [props_prism_port],
            None,
            None,
            Duration::from_millis(250),
        );
        srv.join().unwrap();
        assert_eq!(props_prism_rep.kind, EngineKind::ManagedLlamaPrism);

        // 5. Explicit Prism proof in /health classifies ManagedLlamaPrism.
        let (health_prism_port, srv) = spawn_n_req_mock(
            2,
            r#"{"status":"ok","slots_idle":1,"engine":"llama-prism","model":"custom-model"}"#,
            r#"{"object":"list","data":[{"id":"custom-model","owned_by":"llamacpp"}]}"#,
            None,
        );
        let health_prism_rep = probe_local_engine_status(
            &hw_apple,
            [health_prism_port],
            None,
            None,
            Duration::from_millis(250),
        );
        srv.join().unwrap();
        assert_eq!(health_prism_rep.kind, EngineKind::ManagedLlamaPrism);

        // 6. Substring `"prism"` on `owned_by` (`"community-prism"`) or `engine` (`"custom-prism-fork"`)
        //    or `build_info` MUST NOT misclassify as `ManagedLlamaPrism`.
        assert!(!value_indicates_llama_prism(
            &serde_json::json!({"owned_by": "community-prism"})
        ));
        assert!(!value_indicates_llama_prism(
            &serde_json::json!({"engine": "custom-prism-fork", "prism": true})
        ));
        assert!(value_indicates_llama_prism(
            &serde_json::json!({"engine": "Managed-Llama-Prism"})
        ));
        assert!(!value_indicates_llama_prism(
            &serde_json::json!({"prism_hadamard": true})
        ));
        let (lone_bool_port, srv) = spawn_n_req_mock(
            3,
            r#"{"status":"ok","slots_idle":1,"prism_hadamard":true,"model":"custom-model"}"#,
            r#"{"object":"list","data":[{"id":"custom-model","owned_by":"llamacpp","prism_hadamard":true}]}"#,
            Some(r#"{"prism_hadamard":true}"#),
        );
        let lone_bool_rep = probe_local_engine_status(
            &hw_apple,
            [lone_bool_port],
            None,
            None,
            Duration::from_millis(250),
        );
        srv.join().unwrap();
        assert_eq!(lone_bool_rep.kind, EngineKind::ManagedLlamaUpstream);
        let (community_prism_port, srv) = spawn_n_req_mock(
            3,
            r#"{"status":"ok","slots_idle":1,"model":"custom-model"}"#,
            r#"{"object":"list","data":[{"id":"custom-model","owned_by":"community-prism"}]}"#,
            Some(r#"{"build_info":"community-prism-b12859"}"#),
        );
        let community_prism_rep = probe_local_engine_status(
            &hw_apple,
            [community_prism_port],
            None,
            None,
            Duration::from_millis(250),
        );
        srv.join().unwrap();
        assert_eq!(community_prism_rep.kind, EngineKind::ManagedLlamaUpstream);
    }

    #[cfg(unix)]
    #[tokio::test]
    async fn ensure_runtime_pack_rejects_symlinks_and_preserves_backup_on_verify_failure() {
        use std::os::unix::fs::symlink;

        let tmp = tempfile::tempdir().unwrap();
        let real_boot = tmp.path().join("real_boot");
        std::fs::create_dir_all(&real_boot).unwrap();
        let sym_boot = tmp.path().join("sym_boot");
        symlink(&real_boot, &sym_boot).unwrap();

        let pack = &RUNTIME_PACKS[0];
        let err = ensure_runtime_pack(&sym_boot, pack).await.unwrap_err();
        assert!(
            err.to_string().contains("symlink"),
            "expected symlink rejection, got: {err}"
        );

        let boot = tmp.path().join("boot_bin_sym");
        let bin_dir = boot.join(pack.install_subdir());
        std::fs::create_dir_all(bin_dir.parent().unwrap()).unwrap();
        let target_dir = tmp.path().join("target_dir");
        std::fs::create_dir_all(&target_dir).unwrap();
        symlink(&target_dir, &bin_dir).unwrap();
        let err2 = ensure_runtime_pack(&boot, pack).await.unwrap_err();
        assert!(
            err2.to_string().contains("symlink"),
            "expected bin_dir symlink rejection, got: {err2}"
        );
    }

    #[cfg(unix)]
    #[test]
    fn standby_probe_rejects_symlinks_and_withholds_verified_unless_pack_digest_matches() {
        use std::os::unix::fs::{symlink, PermissionsExt};

        let hw = HardwareProfile::from_json_str(
            r#"{"os":"linux","arch":"x86_64","cpu_brand":"Test","cpu_cores":8,"cpu_isa":"X86Avx2Fma","ram_total_mb":16384,"ram_available_mb":12288,"ram_available_measured":true,"gpus":[]}"#,
        )
        .unwrap();
        let closed_listener = std::net::TcpListener::bind(("127.0.0.1", 0)).unwrap();
        let closed_port = closed_listener.local_addr().unwrap().port();
        drop(closed_listener);

        let tmp = tempfile::tempdir().unwrap();
        let bin_dir = tmp.path().join("pack_dir");
        std::fs::create_dir_all(&bin_dir).unwrap();
        let real_bin = bin_dir.join(RuntimeFamily::LlamaUpstream.binary_name(&hw.os));
        std::fs::write(&real_bin, b"#!/bin/sh\necho 'version: 13000 (b13000)'\n").unwrap();
        let mut perms = std::fs::metadata(&real_bin).unwrap().permissions();
        perms.set_mode(0o755);
        std::fs::set_permissions(&real_bin, perms).unwrap();

        // 1. Symlinked binary is refused by inspect_llama_binary_build and standby status.
        let sym_bin = tmp.path().join("sym-llama-server");
        symlink(&real_bin, &sym_bin).unwrap();
        assert_eq!(inspect_llama_binary_build(&sym_bin), None);
        let sym_rep = probe_local_engine_status(
            &hw,
            [closed_port],
            None,
            Some(&sym_bin),
            Duration::from_millis(50),
        );
        assert!(sym_rep.detail.contains("Refused symlinked binary path"));
        assert!(!sym_rep.detail.contains("Verified"));

        // 2. Unhashed regular binary reports `--version (digest unverified)`, never `Verified`.
        let unverified_rep = probe_local_engine_status(
            &hw,
            [closed_port],
            None,
            Some(&real_bin),
            Duration::from_millis(50),
        );
        assert!(
            unverified_rep
                .detail
                .contains("reported build b13000 via --version (digest unverified)"),
            "unexpected detail: {}",
            unverified_rep.detail
        );
        assert!(!unverified_rep.detail.contains("Verified on-disk binary"));

        // 3. Self-written `.pack-sha256` sidecar echoing `RUNTIME_PACKS[0].sha256` alongside
        //    the shell script's own SHA-256 WITHOUT a verified pinned archive MUST stay
        //    `digest unverified` and NEVER output `Verified on-disk binary`.
        write_verified_pack_marker(&bin_dir, RUNTIME_PACKS[0].sha256, &real_bin).unwrap();
        let self_echoed_rep = probe_local_engine_status(
            &hw,
            [closed_port],
            None,
            Some(&real_bin),
            Duration::from_millis(50),
        );
        assert!(
            self_echoed_rep
                .detail
                .contains("reported build b13000 via --version (digest unverified)"),
            "self-echoed .pack-sha256 without verified archive must stay digest unverified, got: {}",
            self_echoed_rep.detail
        );
        assert!(
            !self_echoed_rep.detail.contains("Verified on-disk binary"),
            "self-echoed .pack-sha256 must never claim Verified on-disk binary: {}",
            self_echoed_rep.detail
        );
    }

    #[tokio::test]
    async fn verify_cached_runtime_pack_requires_archive_and_failed_extract_preserves_prior_archive(
    ) {
        use std::net::TcpListener;

        use crate::boot::model::sha256_file;
        use crate::safety::process_env::SanitizedEnvExt;

        let tmp = tempfile::tempdir().unwrap();
        let boot_dir = tmp.path().join("boot");
        let pkg_src = tmp.path().join("pkg_src").join("build").join("bin");
        std::fs::create_dir_all(&pkg_src).unwrap();

        let pack_os = std::env::consts::OS;
        let pack_arch = std::env::consts::ARCH;
        #[cfg(unix)]
        let v1_bin_bytes: &[u8] = b"#!/bin/sh\necho version: 12859\n";
        #[cfg(windows)]
        let v1_bin_bytes: &[u8] = b"MZ\x90\x00selfware-v1-b12859\r\n";
        let src_bin = pkg_src.join(RuntimeFamily::LlamaUpstream.binary_name(pack_os));
        std::fs::write(&src_bin, v1_bin_bytes).unwrap();
        #[cfg(unix)]
        {
            use std::os::unix::fs::PermissionsExt;
            let mut perms = std::fs::metadata(&src_bin).unwrap().permissions();
            perms.set_mode(0o755);
            std::fs::set_permissions(&src_bin, perms).unwrap();
        }

        let valid_tar = tmp.path().join("llama-test-pack.tar.gz");
        let tar_bin = preferred_tar_executable();
        let st = std::process::Command::new(&tar_bin)
            .sanitized_env()
            .args(["-czf"])
            .arg(&valid_tar)
            .arg("-C")
            .arg(tmp.path().join("pkg_src"))
            .arg("build")
            .status()
            .expect("pack valid tar.gz");
        assert!(st.success());

        let valid_archive_bytes = std::fs::read(&valid_tar).unwrap();
        let valid_archive_sha = sha256_file(&valid_tar).unwrap();

        // Install v1 pack cleanly from local HTTP server.
        let listener1 = TcpListener::bind(("127.0.0.1", 0)).unwrap();
        let port1 = listener1.local_addr().unwrap().port();
        let valid_archive_srv = valid_archive_bytes.clone();
        let srv1 = std::thread::spawn(move || {
            let (mut stream, _) = listener1.accept().unwrap();
            let mut buf = [0u8; 512];
            let _ = stream.read(&mut buf);
            let hdr = format!(
                "HTTP/1.1 200 OK\r\nContent-Type: application/gzip\r\nContent-Length: {}\r\nConnection: close\r\n\r\n",
                valid_archive_srv.len()
            );
            stream.write_all(hdr.as_bytes()).unwrap();
            stream.write_all(&valid_archive_srv).unwrap();
        });

        let url1: &'static str =
            Box::leak(format!("http://127.0.0.1:{port1}/llama-test-pack.tar.gz").into_boxed_str());
        let sha1: &'static str = Box::leak(valid_archive_sha.into_boxed_str());
        let pack_v1 = RuntimePackSpec {
            family: RuntimeFamily::LlamaUpstream,
            version: "b12859",
            os: pack_os,
            arch: pack_arch,
            backend: AcceleratorBackend::CpuX86Avx2,
            archive_name: "llama-test-pack.tar.gz",
            url: url1,
            sha256: sha1,
            size_bytes: valid_archive_bytes.len() as u64,
        };

        let installed = ensure_runtime_pack(&boot_dir, &pack_v1).await.unwrap();
        srv1.join().unwrap();
        let bin_dir = boot_dir.join(pack_v1.install_subdir());
        let archive_path = boot_dir.join(pack_v1.archive_name);
        assert!(verify_cached_runtime_pack(&bin_dir, &pack_v1).is_some());

        // 1. Replacing the binary + rewriting `.pack-sha256` sidecar MUST fail `verify_cached_runtime_pack`
        //    because the archive extracts to `v1_bin_bytes`, not the forged binary!
        std::fs::write(&installed, b"#!/bin/sh\necho FORGED_BINARY!!\n").unwrap();
        write_verified_pack_marker(&bin_dir, pack_v1.sha256, &installed).unwrap();
        assert!(
            verify_cached_runtime_pack(&bin_dir, &pack_v1).is_none(),
            "forged binary + rewritten .pack-sha256 sidecar must fail archive-backed verify_cached_runtime_pack"
        );

        // Restore authentic v1 binary + marker and verify cache hit returns.
        std::fs::write(&installed, v1_bin_bytes).unwrap();
        write_verified_pack_marker(&bin_dir, pack_v1.sha256, &installed).unwrap();
        assert!(verify_cached_runtime_pack(&bin_dir, &pack_v1).is_some());

        // 2. Deleting `archive_path` also invalidates `verify_cached_runtime_pack`.
        std::fs::remove_file(&archive_path).unwrap();
        assert!(verify_cached_runtime_pack(&bin_dir, &pack_v1).is_none());
        std::fs::write(&archive_path, &valid_archive_bytes).unwrap();
        assert!(verify_cached_runtime_pack(&bin_dir, &pack_v1).is_some());

        // 3. Failed extraction of a newly downloaded corrupt archive MUST NOT overwrite or delete
        //    the previously verified `archive_path` or `bin_dir`!
        let corrupt_tar_bytes = b"not a valid tar.gz stream at all".to_vec();
        let corrupt_tmp = tmp.path().join("corrupt.tar.gz");
        std::fs::write(&corrupt_tmp, &corrupt_tar_bytes).unwrap();
        let corrupt_sha = sha256_file(&corrupt_tmp).unwrap();

        let listener2 = TcpListener::bind(("127.0.0.1", 0)).unwrap();
        let port2 = listener2.local_addr().unwrap().port();
        let corrupt_srv = corrupt_tar_bytes.clone();
        let srv2 = std::thread::spawn(move || {
            let (mut stream, _) = listener2.accept().unwrap();
            let mut buf = [0u8; 512];
            let _ = stream.read(&mut buf);
            let hdr = format!(
                "HTTP/1.1 200 OK\r\nContent-Type: application/gzip\r\nContent-Length: {}\r\nConnection: close\r\n\r\n",
                corrupt_srv.len()
            );
            stream.write_all(hdr.as_bytes()).unwrap();
            stream.write_all(&corrupt_srv).unwrap();
        });

        let url2: &'static str =
            Box::leak(format!("http://127.0.0.1:{port2}/llama-test-pack.tar.gz").into_boxed_str());
        let sha2: &'static str = Box::leak(corrupt_sha.into_boxed_str());
        let pack_corrupt_v2 = RuntimePackSpec {
            version: "b12860",
            url: url2,
            sha256: sha2,
            size_bytes: corrupt_tar_bytes.len() as u64,
            ..pack_v1
        };

        assert!(ensure_runtime_pack(&boot_dir, &pack_corrupt_v2)
            .await
            .is_err());
        srv2.join().unwrap();

        assert_eq!(
            std::fs::read(&archive_path).unwrap(),
            valid_archive_bytes,
            "failed extract of new download must preserve previously verified archive_path"
        );
        assert_eq!(std::fs::read(&installed).unwrap(), v1_bin_bytes);
        assert!(verify_cached_runtime_pack(&bin_dir, &pack_v1).is_some());

        // 4. Symlinked `.pack-sha256` marker is refused on write and read, and
        //    `inspect_llama_binary_build` uses bounded process-group probing that kills forked descendants.
        #[cfg(unix)]
        {
            let victim = tmp.path().join("marker_victim.txt");
            std::fs::write(&victim, "KEEP_INTACT").unwrap();
            let marker_path = bin_dir.join(PACK_SHA256_MARKER_FILE);
            std::fs::remove_file(&marker_path).unwrap();
            std::os::unix::fs::symlink(&victim, &marker_path).unwrap();
            assert!(
                write_verified_pack_marker(&bin_dir, pack_v1.sha256, &installed).is_err(),
                "symlinked .pack-sha256 target must be refused"
            );
            assert!(
                verify_cached_runtime_pack(&bin_dir, &pack_v1).is_none(),
                "symlinked .pack-sha256 must never validate as cached runtime pack"
            );
            assert_eq!(std::fs::read_to_string(&victim).unwrap(), "KEEP_INTACT");

            let (hung_bin, leader_pf, sleep_pf) =
                crate::tools::process_guard::tests::forking_stub(tmp.path(), "hung_rt_catalog_ver");
            assert_eq!(inspect_llama_binary_build(&hung_bin), None);
            let l_pid: Option<i32> = std::fs::read_to_string(&leader_pf)
                .ok()
                .and_then(|s| s.trim().parse().ok());
            let s_pid: Option<i32> = std::fs::read_to_string(&sleep_pf)
                .ok()
                .and_then(|s| s.trim().parse().ok());
            let dl = std::time::Instant::now() + Duration::from_secs(2);
            let reaped = loop {
                let leader_dead = l_pid
                    .map(|p| !crate::tools::process_guard::tests::pid_is_running(p))
                    .unwrap_or(true);
                let sleeper_dead = s_pid
                    .map(|p| !crate::tools::process_guard::tests::pid_is_running(p))
                    .unwrap_or(true);
                if leader_dead && sleeper_dead {
                    break true;
                }
                if std::time::Instant::now() >= dl {
                    break false;
                }
                std::thread::sleep(Duration::from_millis(20));
            };
            assert!(
                reaped,
                "inspect_llama_binary_build must kill forked descendants"
            );

            // Symlinked ancestor above `boot_dir` must be refused by `ensure_runtime_pack`
            // BEFORE `create_dir_all`, archive download, or extraction.
            let outside = tempfile::tempdir().unwrap();
            let sym_parent = tmp.path().join("sym_boot_parent");
            std::os::unix::fs::symlink(outside.path(), &sym_parent).unwrap();
            let escaped_boot_dir = sym_parent.join("boot_sub");
            let err = ensure_runtime_pack(&escaped_boot_dir, &RUNTIME_PACKS[0])
                .await
                .expect_err("ensure_runtime_pack must reject symlinked ancestor of boot_dir");
            assert!(
                format!("{err:#}").to_ascii_lowercase().contains("symlink"),
                "expected symlink ancestor refusal, got: {err:#}"
            );
            assert!(
                !outside.path().join("boot_sub").exists(),
                "create_dir_all must not follow symlinked boot_dir ancestor"
            );
        }
    }

    #[tokio::test]
    async fn a_p2_21_ensure_runtime_pack_refuses_remote_download_under_process_or_config_offline() {
        let _env = crate::test_support::EnvGuard::capture(&[
            "SELFWARE_OFFLINE",
            "HF_HUB_OFFLINE",
            "TRANSFORMERS_OFFLINE",
        ]);
        std::env::remove_var("SELFWARE_OFFLINE");
        std::env::remove_var("HF_HUB_OFFLINE");
        std::env::remove_var("TRANSFORMERS_OFFLINE");

        let tmp = tempfile::tempdir().unwrap();
        let pack = &RUNTIME_PACKS[0];
        assert!(!crate::boot::offline_fallback::is_offline_loopback_url(
            pack.url
        ));

        // 1. Process-wide `--offline` latch (`is_process_offline_mode()`) fails closed before creating dirs.
        {
            let _offline = crate::boot::offline_fallback::ScopedProcessOfflineMode::enter(true);
            let boot_sub = tmp.path().join("proc_offline_boot");
            let err = ensure_runtime_pack(&boot_sub, pack)
                .await
                .expect_err("process offline mode must block runtime pack download");
            assert!(
                err.to_string().contains("offline_egress_blocked"),
                "unexpected err: {err}"
            );
            assert!(!boot_sub.exists(), "must fail before creating boot_dir");
        }

        // 2. Config `offline_mode = true` (`config_offline`) fails closed even when process latch is false.
        {
            let _offline = crate::boot::offline_fallback::ScopedProcessOfflineMode::enter(false);
            let boot_sub = tmp.path().join("cfg_offline_boot");
            let err = ensure_runtime_pack_with_offline(&boot_sub, pack, true)
                .await
                .expect_err("config offline mode must block runtime pack download");
            assert!(
                err.to_string().contains("offline_egress_blocked"),
                "unexpected err: {err}"
            );
            assert!(!boot_sub.exists(), "must fail before creating boot_dir");
        }
    }

    #[test]
    fn promote_staged_runtime_directory_swaps_atomically_and_preserves_live_bin_on_failed_staging()
    {
        let tmp = tempfile::tempdir().unwrap();
        let parent = tmp.path().join("engine_root");
        std::fs::create_dir_all(&parent).unwrap();
        let live_bin = parent.join("bin");
        std::fs::create_dir_all(&live_bin).unwrap();
        let live_exe = live_bin.join("llama-server");
        std::fs::write(&live_exe, b"LIVE_V1_BINARY").unwrap();

        // 1. Cross-directory staging path (different parent) is refused BEFORE touching `live_bin`.
        let wrong_parent_stage = tmp.path().join("wrong_parent_stage");
        std::fs::create_dir_all(&wrong_parent_stage).unwrap();
        assert!(promote_staged_runtime_directory(&wrong_parent_stage, &live_bin).is_err());
        assert_eq!(std::fs::read(&live_exe).unwrap(), b"LIVE_V1_BINARY");

        // 2. Symlink inside staged tree is refused BEFORE touching `live_bin`.
        #[cfg(unix)]
        {
            let bad_stage = parent.join("bin.staging.bad");
            std::fs::create_dir_all(&bad_stage).unwrap();
            let outside_target = tmp.path().join("outside_secret");
            std::fs::write(&outside_target, b"SECRET").unwrap();
            std::os::unix::fs::symlink(&outside_target, bad_stage.join("llama-server")).unwrap();
            let err = promote_staged_runtime_directory(&bad_stage, &live_bin)
                .expect_err("symlink inside staging dir must fail pre-swap");
            assert!(err.to_string().contains("symlink"), "{err}");
            assert_eq!(
                std::fs::read(&live_exe).unwrap(),
                b"LIVE_V1_BINARY",
                "failed staging validation must never move live bin away"
            );
        }

        // 3. Valid same-parent staging dir swaps atomically onto `live_bin`, and rollback
        //    restores `LIVE_V1_BINARY` without leaving `bin` absent.
        let good_stage = parent.join("bin.staging.good");
        std::fs::create_dir_all(&good_stage).unwrap();
        std::fs::write(good_stage.join("llama-server"), b"STAGED_V2_BINARY").unwrap();

        let displaced = promote_staged_runtime_directory(&good_stage, &live_bin)
            .expect("atomic swap succeeds")
            .expect("existing live_bin must return displaced directory handle");
        assert!(live_bin.is_dir());
        assert_eq!(std::fs::read(&live_exe).unwrap(), b"STAGED_V2_BINARY");
        assert_eq!(
            std::fs::read(displaced.join("llama-server")).unwrap(),
            b"LIVE_V1_BINARY"
        );

        rollback_swapped_runtime_directory(Some(&displaced), &live_bin)
            .expect("rollback restores the live runtime directory");
        assert!(live_bin.is_dir());
        assert_eq!(std::fs::read(&live_exe).unwrap(), b"LIVE_V1_BINARY");
        assert!(!displaced.exists());
    }

    #[test]
    fn rollback_swapped_runtime_directory_reports_failure_when_restore_cannot_rename() {
        let tmp = tempfile::tempdir().unwrap();
        let parent = tmp.path().join("engine_root");
        let live_bin = parent.join("bin");
        std::fs::create_dir_all(&live_bin).unwrap();
        std::fs::write(live_bin.join("llama-server"), b"STAGED_V2_BINARY").unwrap();

        // `displaced_old_dir` is already gone, so the atomic exchange fails and the
        // non-atomic fallback removes `live_bin` and then cannot rename anything back.
        let missing_old_dir = parent.join("bin.displaced.gone");
        let err = rollback_swapped_runtime_directory(Some(&missing_old_dir), &live_bin)
            .expect_err("rollback must surface a restore failure, not an optimistic success");
        let msg = format!("{err:#}");
        assert!(
            msg.contains("without a runtime directory"),
            "unexpected rollback error chain: {msg}"
        );
        assert!(
            !live_bin.exists(),
            "the failed non-atomic rollback leaves live_bin absent; the gap must be visible"
        );
    }

    #[test]
    fn rollback_swapped_runtime_directory_tolerates_an_already_absent_live_dir() {
        let tmp = tempfile::tempdir().unwrap();
        let parent = tmp.path().join("engine_root");
        std::fs::create_dir_all(&parent).unwrap();
        let live_bin = parent.join("bin");

        // No displaced directory and no live directory: nothing to restore, so this
        // must succeed rather than report a spurious NotFound.
        rollback_swapped_runtime_directory(None, &live_bin)
            .expect("rollback over an absent live dir is a no-op success");
        assert!(!live_bin.exists());
    }
}
