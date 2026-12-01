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
/// when `hw.vulkan_available` is known.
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

    let effective_ctx = ctx_size.max(2048);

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

    let family = if is_bonsai {
        RuntimeFamily::LlamaPrism
    } else if is_inkling
        && prefer_strata_ipc
        && gpu_offload_fits
        && select_runtime_pack_with_vulkan(
            RuntimeFamily::StrataInkling,
            &hw.os,
            &hw.arch,
            preferred_backend,
            hw.vulkan_available,
        )
        .is_some()
    {
        RuntimeFamily::StrataInkling
    } else {
        RuntimeFamily::LlamaUpstream
    };

    let mut notes = Vec::new();
    let (pack, effective_backend, gpu_layers) = if gpu_offload_fits {
        let selected = select_runtime_pack_with_vulkan(
            family,
            &hw.os,
            &hw.arch,
            preferred_backend,
            hw.vulkan_available,
        )
        .copied();
        let backend = selected.map(|p| p.backend).unwrap_or(preferred_backend);
        let layers = if backend.is_gpu() { 99 } else { 0 };
        (selected, backend, layers)
    } else {
        let cpu_backend = hw.cpu_backend();
        let cpu_pack =
            select_runtime_pack_with_vulkan(family, &hw.os, &hw.arch, cpu_backend, false).copied();
        let selected = cpu_pack.or_else(|| {
            select_runtime_pack_with_vulkan(
                family,
                &hw.os,
                &hw.arch,
                preferred_backend,
                hw.vulkan_available,
            )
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
    use crate::boot::model::sha256_file;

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
    let serialized = format!("{}\n", serde_json::to_string_pretty(&marker)?);
    std::fs::write(bin_dir.join(PACK_SHA256_MARKER_FILE), serialized)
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
    use crate::boot::model::sha256_file;

    let raw = std::fs::read_to_string(bin_dir.join(PACK_SHA256_MARKER_FILE)).ok()?;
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
    Some(found)
}

/// Download, SHA-256 verify, and extract a pinned [`RuntimePackSpec`] under
/// `boot_dir/engines/<family>-<backend>/bin/` with a structured `.pack-sha256`
/// marker verifying both the archive digest and the extracted binary's size +
/// SHA-256 so a modified, replaced, or older binary never short-circuits install.
pub async fn ensure_runtime_pack(boot_dir: &Path, pack: &RuntimePackSpec) -> Result<PathBuf> {
    use std::sync::atomic::{AtomicU64, Ordering};

    use futures::StreamExt;

    use crate::boot::model::{check_download_complete, check_download_progress, sha256_file};

    static STAGING_SEQ: AtomicU64 = AtomicU64::new(0);

    let bin_dir = boot_dir.join(pack.install_subdir());
    let bin_name = pack.family.binary_name(pack.os);
    if let Some(verified) = verify_cached_runtime_pack(&bin_dir, pack) {
        return Ok(verified);
    }
    let expected_bin = bin_dir.join(bin_name);

    std::fs::create_dir_all(boot_dir)
        .with_context(|| format!("creating {}", boot_dir.display()))?;
    if let Some(parent) = bin_dir.parent() {
        std::fs::create_dir_all(parent)
            .with_context(|| format!("creating {}", parent.display()))?;
    }
    let archive_path = boot_dir.join(pack.archive_name);

    let mut client_builder =
        reqwest::Client::builder().timeout(std::time::Duration::from_secs(900));
    if pack.url.starts_with("http://127.0.0.1:") || pack.url.starts_with("http://localhost:") {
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
    crate::session::checkpoint::replace_atomically(&partial, &archive_path)?;

    let seq = STAGING_SEQ.fetch_add(1, Ordering::Relaxed);
    let staging_dir = bin_dir.with_file_name(format!("bin.staging.{}.{seq}", std::process::id()));
    if staging_dir.exists() {
        let _ = std::fs::remove_dir_all(&staging_dir);
    }
    std::fs::create_dir_all(&staging_dir)
        .with_context(|| format!("creating staging dir {}", staging_dir.display()))?;

    let strip_hint = matches!(
        pack.family,
        RuntimeFamily::LlamaUpstream | RuntimeFamily::LlamaPrism
    );
    let extract_res =
        extract_runtime_archive(&archive_path, pack.archive_name, &staging_dir, strip_hint);
    let _ = std::fs::remove_file(&archive_path);
    if let Err(err) = extract_res {
        let _ = std::fs::remove_dir_all(&staging_dir);
        return Err(err);
    }

    let Some(staged_bin) = find_extracted_runtime_binary(&staging_dir, bin_name) else {
        let _ = std::fs::remove_dir_all(&staging_dir);
        bail!(
            "extracted {} into {} but {} was not found",
            pack.archive_name,
            staging_dir.display(),
            expected_bin.display()
        );
    };

    if let Err(err) = write_verified_pack_marker(&staging_dir, pack.sha256, &staged_bin) {
        let _ = std::fs::remove_dir_all(&staging_dir);
        return Err(err);
    }

    if bin_dir.exists() {
        std::fs::remove_dir_all(&bin_dir)
            .with_context(|| format!("removing unverified runtime dir {}", bin_dir.display()))?;
    }
    if let Err(err) = std::fs::rename(&staging_dir, &bin_dir) {
        let _ = std::fs::remove_dir_all(&staging_dir);
        return Err(err).with_context(|| {
            format!(
                "promoting verified staging dir {} to {}",
                staging_dir.display(),
                bin_dir.display()
            )
        });
    }

    verify_cached_runtime_pack(&bin_dir, pack).ok_or_else(|| {
        anyhow::anyhow!(
            "installed runtime pack {} into {} failed post-promotion binary verification",
            pack.archive_name,
            bin_dir.display()
        )
    })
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
        let should_strip = match Command::new(&tar_bin)
            .sanitized_env()
            .arg("-tzf")
            .arg(archive_path)
            .output()
        {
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
}

fn http_get_loopback(port: u16, path: &str, timeout: Duration) -> Option<String> {
    let addr = SocketAddr::from(([127, 0, 0, 1], port));
    let mut stream = TcpStream::connect_timeout(&addr, timeout).ok()?;
    let _ = stream.set_read_timeout(Some(timeout));
    let _ = stream.set_write_timeout(Some(timeout));
    let req = format!("GET {path} HTTP/1.1\r\nHost: 127.0.0.1\r\nConnection: close\r\n\r\n");
    stream.write_all(req.as_bytes()).ok()?;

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
        return None;
    }
    let raw = String::from_utf8_lossy(&buf);
    let status_line = raw.lines().next()?;
    if !status_line.contains(" 200 ") && !status_line.ends_with(" 200") {
        return None;
    }
    raw.split_once("\r\n\r\n")
        .or_else(|| raw.split_once("\n\n"))
        .map(|(_, body)| body.trim().to_string())
}

/// Synchronously probe `127.0.0.1:<port>/health` (and `/v1/models` if healthy)
/// to verify whether a real neural `llama-server`, an in-process pure-Rust
/// neural engine (`EngineKind::InProcessRust`), or a non-neural `StubHarness`
/// is actively listening.
pub fn probe_local_engine_port(port: u16, timeout: Duration) -> Option<LivePortHealth> {
    let body = http_get_loopback(port, "/health", timeout)?;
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
    let engine_kind_str = val.get("engine_kind").and_then(|s| s.as_str());
    let is_stub = val
        .get("is_stub")
        .and_then(|b| b.as_bool())
        .unwrap_or(false)
        || val.get("neural_inference").and_then(|b| b.as_bool()) == Some(false)
        || engine_label.as_deref().is_some_and(|e| {
            let l = e.to_ascii_lowercase();
            l.contains("harness") || l.contains("stub")
        })
        || engine_kind_str.is_some_and(|k| {
            let l = k.to_ascii_lowercase();
            l.contains("harness") || l.contains("stub")
        });

    let neural_true = val.get("neural_inference").and_then(|b| b.as_bool()) == Some(true);
    let claims_native_rust = engine_label
        .as_deref()
        .is_some_and(|e| e.eq_ignore_ascii_case(super::native_server::NATIVE_ENGINE_LABEL))
        || engine_kind_str
            .is_some_and(|k| k.eq_ignore_ascii_case(EngineKind::InProcessRust.as_str()));
    let is_in_process_rust = !is_stub && neural_true && claims_native_rust;
    let engine_kind = if is_stub {
        Some(EngineKind::StubHarness)
    } else if is_in_process_rust {
        Some(EngineKind::InProcessRust)
    } else {
        None
    };

    let mut model_id = val
        .get("model")
        .and_then(|s| s.as_str())
        .filter(|s| !s.trim().is_empty())
        .map(ToString::to_string);

    if model_id.is_none() {
        if let Some(models_body) = http_get_loopback(port, "/v1/models", timeout) {
            if let Ok(mval) = serde_json::from_str::<serde_json::Value>(&models_body) {
                model_id = mval
                    .get("data")
                    .and_then(|d| d.as_array())
                    .and_then(|arr| arr.first())
                    .and_then(|first| first.get("id"))
                    .and_then(|id| id.as_str())
                    .map(ToString::to_string);
            }
        }
    }

    Some(LivePortHealth {
        port,
        is_stub,
        is_in_process_rust,
        engine_kind,
        model_id,
        engine_label,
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

/// Quickly run `<bin> --version` in a sanitized environment with a 400ms timeout
/// to inspect its build number without risking hangs or credential leaks.
pub fn inspect_llama_binary_build(bin: &Path) -> Option<u32> {
    use std::process::{Command, Stdio};
    use wait_timeout::ChildExt;

    use crate::safety::process_env::SanitizedEnvExt;

    if !bin.is_file() {
        return None;
    }
    let mut child = Command::new(bin)
        .sanitized_gpu_env()
        .arg("--version")
        .stdout(Stdio::piped())
        .stderr(Stdio::piped())
        .spawn()
        .ok()?;

    match child.wait_timeout(Duration::from_millis(400)).ok()? {
        Some(_) => {
            let out = child.wait_with_output().ok()?;
            let combined = format!(
                "{}\n{}",
                String::from_utf8_lossy(&out.stdout),
                String::from_utf8_lossy(&out.stderr)
            );
            parse_llama_version_build_number(&combined)
        }
        None => {
            let _ = child.kill();
            let _ = child.wait();
            None
        }
    }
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
    let backend = hw.preferred_backend();
    for port in ports {
        if let Some(live) = probe_local_engine_port(port, timeout) {
            let endpoint = Some(format!("http://127.0.0.1:{}/v1", live.port));
            if live.is_stub {
                return EngineStatusReport {
                    kind: EngineKind::StubHarness,
                    neural_inference: false,
                    backend,
                    endpoint,
                    model_id: live.model_id,
                    detail: format!(
                        "Non-neural StubHarness listening on 127.0.0.1:{} (deterministic rule-based fallback, zero neural weights)",
                        live.port
                    ),
                };
            }
            let kind = if live.is_in_process_rust {
                EngineKind::InProcessRust
            } else {
                match active_kind_hint {
                    Some(k) if k.is_neural() => k,
                    _ => {
                        let is_prism_model = live.model_id.as_deref().is_some_and(|m| {
                            let l = m.to_ascii_lowercase();
                            l.contains("bonsai") || l.contains("ptq1")
                        });
                        if is_prism_model {
                            EngineKind::ManagedLlamaPrism
                        } else {
                            EngineKind::ManagedLlamaUpstream
                        }
                    }
                }
            };
            let detail = if kind == EngineKind::InProcessRust {
                format!(
                    "Verified live in-process pure-Rust neural inference server on 127.0.0.1:{} serving `{}`",
                    live.port,
                    live.model_id.as_deref().unwrap_or("unknown")
                )
            } else {
                format!(
                    "Verified live neural inference server on 127.0.0.1:{} serving `{}`",
                    live.port,
                    live.model_id.as_deref().unwrap_or("unknown")
                )
            };
            return EngineStatusReport {
                kind,
                neural_inference: true,
                backend,
                endpoint,
                model_id: live.model_id,
                detail,
            };
        }
    }

    let detail = match discovered_bin {
        Some(bin) => match inspect_llama_binary_build(bin) {
            Some(build) if build < MIN_RECOMMENDED_LLAMA_BUILD => format!(
                "No local inference server listening on 127.0.0.1:8787..=8797. On-disk binary at {} reports build b{build} — WARNING: older than required b{MIN_RECOMMENDED_LLAMA_BUILD} (upgrade via `selfware boot` for inkling2_loop/lfm3/Q2_0 support).",
                bin.display()
            ),
            Some(build) => format!(
                "No local inference server listening on 127.0.0.1:8787..=8797 (standby). Verified on-disk binary at {} (build b{build}).",
                bin.display()
            ),
            None => format!(
                "No local inference server listening on 127.0.0.1:8787..=8797 (standby). On-disk binary present at {}.",
                bin.display()
            ),
        },
        None => {
            "No local inference server listening on 127.0.0.1:8787..=8797 and no on-disk llama-server binary installed yet (run `selfware boot` or `SELFWARE_BOOT_MODEL=lfm3-1.7b-gsq-1gb selfware`).".to_string()
        }
    };

    EngineStatusReport {
        kind: EngineKind::StandbyNoServer,
        neural_inference: false,
        backend,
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
