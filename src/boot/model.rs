//! Boot-assistant model: download + integrity verification of the tiny local
//! model (`--chat`), and `llama-server` discovery/spawn.
//!
//! The model is OPTIONAL and freeform-only — it never emits config (recipe
//! cards do that). A sha256 mismatch fails loudly and deletes the file rather
//! than serving a corrupted model.

use std::io::Write;
use std::path::{Path, PathBuf};
use std::process::{Child, Command, Stdio};
use std::time::Duration;

use anyhow::{bail, Context, Result};
use sha2::{Digest, Sha256};

/// Google FunctionGemma 270M IT (`unsloth/functiongemma-270m-it-GGUF` `UD-Q6_K_XL`) —
/// 273 MiB ultra-lightweight 32k-context function-calling & setup assistant GGUF.
/// Replaces `Qwen3-0.6B-Q8_0.gguf` as the base `boot-assistant` model (~470 MiB RSS, 238 tok/s).
pub const MODEL_URL: &str =
    "https://huggingface.co/unsloth/functiongemma-270m-it-GGUF/resolve/main/functiongemma-270m-it-UD-Q6_K_XL.gguf";
pub const MODEL_SHA256: &str = "906f29fc5343b33a8d7d5ccd7433a82d8d3cefe61893825ca0e504c402add759";
pub const MODEL_SIZE_BYTES: u64 = 286_162_144;
pub const MODEL_FILE_NAME: &str = "functiongemma-270m-it-UD-Q6_K_XL.gguf";

/// Explicit FunctionGemma 270M IT aliases for callers referencing the base model directly.
pub const FUNCTIONGEMMA_270M_MODEL_URL: &str = MODEL_URL;
pub const FUNCTIONGEMMA_270M_MODEL_SHA256: &str = MODEL_SHA256;
pub const FUNCTIONGEMMA_270M_MODEL_SIZE_BYTES: u64 = MODEL_SIZE_BYTES;
pub const FUNCTIONGEMMA_270M_MODEL_FILE_NAME: &str = MODEL_FILE_NAME;
pub const FUNCTIONGEMMA_CTX_32K: usize = 32_768;

/// Minimum post-download free disk cushion (4 GiB = 4,096 MiB) required before
/// downloading a cohort `.gguf` model upgrade.
pub const GUIDE_MIN_FREE_DISK_RESERVE_MB: u64 = 4_096;

/// Serializes scoped `SELFWARE_ENGINE_DEVICE` overrides during engine loading
/// so concurrent callers cannot observe an intermediate value.
pub(crate) static ENGINE_DEVICE_ENV_LOCK: std::sync::Mutex<()> = std::sync::Mutex::new(());

/// LiquidAI LFM3-1.7B GSQ 1GB (`kaitchup/LFM3-1.7B-GSQ-GGUF` `IQ4_XS_RCO`) —
/// 1.00 GB mixed-precision GGUF CPU helper model.
pub const LFM3_1GB_MODEL_URL: &str =
    "https://huggingface.co/kaitchup/LFM3-1.7B-GSQ-GGUF/resolve/main/LFM3-1.7B-GSQ-1GB-IQ4_XS_RCO.gguf";
pub const LFM3_1GB_MODEL_SHA256: &str =
    "e606ed8376b95afc09553f424560fb33e47ca95ae0caaedb33073f9b2ad4129f";
pub const LFM3_1GB_MODEL_SIZE_BYTES: u64 = 999_984_736;
pub const LFM3_1GB_MODEL_FILE_NAME: &str = "LFM3-1.7B-GSQ-1GB-IQ4_XS_RCO.gguf";

/// LiquidAI LFM3-1.7B GSQ + SLQ (`kaitchup/LFM3-1.7B-GSQ-GGUF` `Q6_K_SLQ`) —
/// 1.59 GB SLQ+GSQ mixed-precision GGUF CPU helper model.
pub const LFM3_SLQ_MODEL_URL: &str =
    "https://huggingface.co/kaitchup/LFM3-1.7B-GSQ-GGUF/resolve/main/LFM3-1.7B-GSQ-Q6_K_SLQ.gguf";
pub const LFM3_SLQ_MODEL_SHA256: &str =
    "9541a534e5b88e0b9bd180b885b16bb1fd3e252e40a0c6aef95f858c1b2e9506";
pub const LFM3_SLQ_MODEL_SIZE_BYTES: u64 = 1_587_721_664;
pub const LFM3_SLQ_MODEL_FILE_NAME: &str = "LFM3-1.7B-GSQ-Q6_K_SLQ.gguf";

/// LiquidAI LFM3-Omni-2B-Looped-Latent v2.1 (`mradermacher/LFM3-Omni-2B-Looped-Latent-v2.1-i1-GGUF` `i1-IQ4_XS`) —
/// 1.42 GiB looped-latent omni model (`general.architecture = "lfm3"`, 40 unrolled layers, 128k native ctx),
/// gated on passing the Honeypot + 8-Axis Behavior Gate on `>= 4 GiB` hosts.
pub const LFM3_LOOPED_MODEL_URL: &str =
    "https://huggingface.co/mradermacher/LFM3-Omni-2B-Looped-Latent-v2.1-i1-GGUF/resolve/main/LFM3-Omni-2B-Looped-Latent-v2.1.i1-IQ4_XS.gguf";
pub const LFM3_LOOPED_MODEL_SHA256: &str =
    "3ec338fe68a59ff8254a77b82facb586896b678ce35ece295a060fa4c4257f35";
pub const LFM3_LOOPED_MODEL_SIZE_BYTES: u64 = 1_521_887_520;
pub const LFM3_LOOPED_MODEL_FILE_NAME: &str = "LFM3-Omni-2B-Looped-Latent-v2.1.i1-IQ4_XS.gguf";
pub const LFM3_LOOPED_MODEL_ID: &str = "lfm3-omni-2b-looped-latent";
pub const LFM3_LOOPED_CTX_128K: usize = 128_000;

/// PrismML Ternary-Bonsai-2.5-27B (`prism-ml/Ternary-Bonsai-2.5-27B-GGUF` `PTQ1_0`) —
/// 5.58 GiB ternary (`GGML_TYPE_PTQ1_0 = 143`, group-128 + Prism Hadamard) dense
/// 27B hybrid GDN+Attention agentic coder fitting under 8 GiB VRAM/RSS with `-np 1`.
pub const BONSAI_27B_MODEL_URL: &str =
    "https://huggingface.co/prism-ml/Ternary-Bonsai-2.5-27B-GGUF/resolve/main/Ternary-Bonsai-2.5-27B-PTQ1_0.gguf";
pub const BONSAI_27B_MODEL_SHA256: &str =
    "929560ec9d37cf3cadd4b00cc87b51c570082a628dd830b4692dc0b2ed18dbbe";
pub const BONSAI_27B_MODEL_SIZE_BYTES: u64 = 5_993_834_848;
pub const BONSAI_27B_MODEL_FILE_NAME: &str = "Ternary-Bonsai-2.5-27B-PTQ1_0.gguf";
pub const BONSAI_27B_MODEL_ID: &str = "ternary-bonsai-2.5-27b-ptq1";
pub const BONSAI_CTX_16K: usize = 16_384;
pub const BONSAI_CTX_32K: usize = 32_768;
pub const BONSAI_CTX_64K: usize = 65_536;
pub const BONSAI_CTX_128K: usize = 131_072;

/// ISTA-DASLab Inkling-2-Mini GSQ-RCO (`ISTA-DASLab/Inkling-2-Mini-GSQ-RCO-GGUF` `Q2_K_XL`) —
/// 9.12 GiB looped sparse MoE (24->48 layers, 128E/8A, 3.00 bpw across 15 upstream GGUF
/// quant types incl. `Q2_0`), largest flagship model in Selfware's local cohort.
pub const INKLING_2_MINI_MODEL_URL: &str =
    "https://huggingface.co/ISTA-DASLab/Inkling-2-Mini-GSQ-RCO-GGUF/resolve/main/Inkling-2-Mini-GSQ-RCO-Q2_K_XL.gguf";
pub const INKLING_2_MINI_MODEL_SHA256: &str =
    "df264db473adf61660f1968726646a73599e295e882d6a120f675363bd8179e0";
pub const INKLING_2_MINI_MODEL_SIZE_BYTES: u64 = 9_792_516_224;
pub const INKLING_2_MINI_MODEL_FILE_NAME: &str = "Inkling-2-Mini-GSQ-RCO-Q2_K_XL.gguf";
pub const INKLING_2_MINI_MODEL_ID: &str = "inkling-2-mini-gsq-rco-q2k-xl";
pub const INKLING_CTX_32K: usize = 32_768;
pub const INKLING_CTX_64K: usize = 65_536;
pub const INKLING_CTX_128K: usize = 131_072;

/// Supported context window sizes for LiquidAI LFM3-1.7B-GSQ (native `n_ctx_train = 262144`):
/// - `65_536` (64k): ~1.49 GiB RSS (`-np 1 --no-repack -ctk q8_0 -ctv q8_0`)
/// - `131_072` (128k): ~1.89 GiB RSS (`-np 1 --no-repack -ctk q8_0 -ctv q8_0`)
/// - `262_144` (256k): ~1.95 GiB RSS (`-np 1 --no-repack -ctk q4_0 -ctv q4_0`)
pub const LFM3_CTX_64K: usize = 65_536;
pub const LFM3_CTX_128K: usize = 131_072;
pub const LFM3_CTX_256K: usize = 262_144;
pub const LFM3_SUPPORTED_CONTEXTS: &[usize] = &[LFM3_CTX_64K, LFM3_CTX_128K, LFM3_CTX_256K];

/// Pinned local helper/cohort model specification (URL + exact byte size + SHA256).
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub struct BootModelSpec {
    pub id: &'static str,
    pub file_name: &'static str,
    pub url: &'static str,
    pub sha256: &'static str,
    pub size_bytes: u64,
    pub description: &'static str,
}

/// Verified 4-tier catalog of local models supported by Selfware's inference engine:
/// - Tier 1 (< 2 GiB): `boot-assistant` (`FunctionGemma 270M IT`)
/// - Tier 2 (< 2 GiB): `lfm3-1.7b-gsq-1gb` & `lfm3-1.7b-gsq-slq`
/// - Tier 3 (< 8 GiB): `ternary-bonsai-2.5-27b-ptq1` (`Ternary-Bonsai-2.5-27B-PTQ1_0.gguf`)
/// - Tier 4 (12+ GiB): `inkling-2-mini-gsq-rco-q2k-xl` (`Inkling-2-Mini-GSQ-RCO-Q2_K_XL.gguf`)
pub const BOOT_MODELS: &[BootModelSpec] = &[
    BootModelSpec {
        id: "lfm3-1.7b-gsq-1gb",
        file_name: LFM3_1GB_MODEL_FILE_NAME,
        url: LFM3_1GB_MODEL_URL,
        sha256: LFM3_1GB_MODEL_SHA256,
        size_bytes: LFM3_1GB_MODEL_SIZE_BYTES,
        description: "LiquidAI LFM3-1.7B GSQ 1GB (IQ4_XS_RCO, 1.00 GB) — fast 1GB CPU helper model (64k/128k/256k ctx)",
    },
    BootModelSpec {
        id: "lfm3-1.7b-gsq-slq",
        file_name: LFM3_SLQ_MODEL_FILE_NAME,
        url: LFM3_SLQ_MODEL_URL,
        sha256: LFM3_SLQ_MODEL_SHA256,
        size_bytes: LFM3_SLQ_MODEL_SIZE_BYTES,
        description: "LiquidAI LFM3-1.7B GSQ+SLQ (Q6_K_SLQ, 1.59 GB) — higher-precision SLQ+GSQ CPU helper model (64k/128k/256k ctx)",
    },
    BootModelSpec {
        id: LFM3_LOOPED_MODEL_ID,
        file_name: LFM3_LOOPED_MODEL_FILE_NAME,
        url: LFM3_LOOPED_MODEL_URL,
        sha256: LFM3_LOOPED_MODEL_SHA256,
        size_bytes: LFM3_LOOPED_MODEL_SIZE_BYTES,
        description: "LiquidAI LFM3-Omni-2B-Looped-Latent v2.1 (i1-IQ4_XS, 1.42 GiB, 128k ctx) — behavior-gated >= 4 GiB model",
    },
    BootModelSpec {
        id: "boot-assistant",
        file_name: MODEL_FILE_NAME,
        url: MODEL_URL,
        sha256: MODEL_SHA256,
        size_bytes: MODEL_SIZE_BYTES,
        description: "Google FunctionGemma 270M IT (UD-Q6_K_XL, 273 MB) — ultra-lightweight 32k-ctx function-calling setup assistant",
    },
    BootModelSpec {
        id: BONSAI_27B_MODEL_ID,
        file_name: BONSAI_27B_MODEL_FILE_NAME,
        url: BONSAI_27B_MODEL_URL,
        sha256: BONSAI_27B_MODEL_SHA256,
        size_bytes: BONSAI_27B_MODEL_SIZE_BYTES,
        description: "PrismML Ternary-Bonsai-2.5-27B (PTQ1_0, 5.58 GiB) — <8 GiB VRAM/RSS dense 27B agentic coder (16k/32k/64k ctx)",
    },
    BootModelSpec {
        id: INKLING_2_MINI_MODEL_ID,
        file_name: INKLING_2_MINI_MODEL_FILE_NAME,
        url: INKLING_2_MINI_MODEL_URL,
        sha256: INKLING_2_MINI_MODEL_SHA256,
        size_bytes: INKLING_2_MINI_MODEL_SIZE_BYTES,
        description: "ISTA-DASLab Inkling-2-Mini GSQ-RCO (Q2_K_XL, 9.12 GiB) — largest flagship looped MoE coder (12+ GiB VRAM / 16+ GiB unified RAM)",
    },
];

/// Pinned cross-platform `llama.cpp` (`b12859`) runtime archive specification.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub struct LlamaServerRuntimeSpec {
    pub os: &'static str,
    pub arch: &'static str,
    pub archive_name: &'static str,
    pub url: &'static str,
    pub sha256: &'static str,
    pub size_bytes: u64,
}

/// Official `ggml-org/llama.cpp` release `b12859` archives (supporting `gemma3`,
/// `lfm3`, `inkling2_loop`, and `Q2_0` + `prism.hadamard`) with verified GitHub
/// Release SHA-256 digests across all 6 OS/arch targets.
pub const LLAMA_SERVER_RUNTIMES: &[LlamaServerRuntimeSpec] = &[
    LlamaServerRuntimeSpec {
        os: "macos",
        arch: "aarch64",
        archive_name: "llama-b12859-bin-macos-arm64.tar.gz",
        url: "https://github.com/ggml-org/llama.cpp/releases/download/b12859/llama-b12859-bin-macos-arm64.tar.gz",
        sha256: "9b707737264d11dc6dac579734dc69549a893783a478f0e18f799dc79a4be6c4",
        size_bytes: 16_968_100,
    },
    LlamaServerRuntimeSpec {
        os: "macos",
        arch: "x86_64",
        archive_name: "llama-b12859-bin-macos-x64.tar.gz",
        url: "https://github.com/ggml-org/llama.cpp/releases/download/b12859/llama-b12859-bin-macos-x64.tar.gz",
        sha256: "57a4c7863db018f51340f5e23ec59dfc47c9faf36ba096eae7c6208d272e6799",
        size_bytes: 12_700_544,
    },
    LlamaServerRuntimeSpec {
        os: "linux",
        arch: "x86_64",
        archive_name: "llama-b12859-bin-ubuntu-x64.tar.gz",
        url: "https://github.com/ggml-org/llama.cpp/releases/download/b12859/llama-b12859-bin-ubuntu-x64.tar.gz",
        sha256: "a004673e64cf0a3233051fecad49189ae41d4448f47d80058aed58a675e63e84",
        size_bytes: 23_597_407,
    },
    LlamaServerRuntimeSpec {
        os: "linux",
        arch: "aarch64",
        archive_name: "llama-b12859-bin-ubuntu-arm64.tar.gz",
        url: "https://github.com/ggml-org/llama.cpp/releases/download/b12859/llama-b12859-bin-ubuntu-arm64.tar.gz",
        sha256: "648f6f3b93323196db82eacd9739a323e85663f97fb5989d004589da1003477a",
        size_bytes: 19_137_544,
    },
    LlamaServerRuntimeSpec {
        os: "windows",
        arch: "x86_64",
        archive_name: "llama-b12859-bin-win-cpu-x64.zip",
        url: "https://github.com/ggml-org/llama.cpp/releases/download/b12859/llama-b12859-bin-win-cpu-x64.zip",
        sha256: "d62318c961794b46b690470490a856397d242f65d1a9122ace0a1dcbc82b8cc4",
        size_bytes: 25_420_861,
    },
    LlamaServerRuntimeSpec {
        os: "windows",
        arch: "aarch64",
        archive_name: "llama-b12859-bin-win-cpu-arm64.zip",
        url: "https://github.com/ggml-org/llama.cpp/releases/download/b12859/llama-b12859-bin-win-cpu-arm64.zip",
        sha256: "764db5f7d44f7a3e65f499cee8b0b81f519c274ea87da2fc18ef28c78bce8bc9",
        size_bytes: 13_445_418,
    },
];

/// Look up the pinned `llama-server` runtime archive for `(os, arch)`.
pub fn llama_runtime_spec_for(os: &str, arch: &str) -> Option<&'static LlamaServerRuntimeSpec> {
    LLAMA_SERVER_RUNTIMES
        .iter()
        .find(|r| r.os.eq_ignore_ascii_case(os) && r.arch.eq_ignore_ascii_case(arch))
}

/// Pinned `llama-server` runtime archive for the current compilation target.
pub fn current_platform_llama_runtime_spec() -> Option<&'static LlamaServerRuntimeSpec> {
    llama_runtime_spec_for(std::env::consts::OS, std::env::consts::ARCH)
}

/// Look up a pinned local CPU helper model by exact id, verified filename, or
/// explicit canonical allowlist alias (no unbounded substring matching so untrusted
/// model IDs like `evil/my-ptq1` cannot spoof cohort identities).
pub fn find_boot_model_spec(id_or_file: &str) -> Option<&'static BootModelSpec> {
    let needle = id_or_file.trim();
    if let Some(exact) = BOOT_MODELS
        .iter()
        .find(|m| m.id.eq_ignore_ascii_case(needle) || m.file_name.eq_ignore_ascii_case(needle))
    {
        return Some(exact);
    }
    let lower = needle
        .split_whitespace()
        .collect::<Vec<_>>()
        .join("-")
        .to_ascii_lowercase();
    let canonical_id = match lower.as_str() {
        "boot-assistant"
        | "functiongemma"
        | "functiongemma-270m"
        | "functiongemma-270m-it"
        | "unsloth/functiongemma-270m-it" => Some("boot-assistant"),
        s if !s.contains('/') && !s.contains(':') && s.starts_with("functiongemma-270m") => {
            Some("boot-assistant")
        }
        "lfm3-1.7b-gsq" | "lfm3-1.7b-gsq-1gb" | "lfm3-1.7b-gsq-64k" | "lfm3-1.7b-gsq-128k"
        | "lfm3-1.7b-gsq-256k" | "lfm3-1.7b" => Some("lfm3-1.7b-gsq-1gb"),
        "lfm3-1.7b-gsq-slq"
        | "lfm3-1.7b-gsq-slq-64k"
        | "lfm3-1.7b-gsq-slq-128k"
        | "lfm3-1.7b-gsq-slq-256k"
        | "lfm3-1.7b-slq" => Some("lfm3-1.7b-gsq-slq"),
        "lfm3-looped"
        | "lfm3-omni"
        | "lfm3-omni-2b"
        | "lfm3-omni-2b-looped-latent"
        | "lfm3-omni-2b-looped-latent-v2.1"
        | "lfm3-omni-2b-looped-latent-v2.1.i1-iq4_xs"
        | "local-lfm3-omni-looped-128k" => Some(LFM3_LOOPED_MODEL_ID),
        "ternary-bonsai-2.5-27b-ptq1"
        | "ternary-bonsai-2.5-27b-ptq1-16k"
        | "ternary-bonsai-2.5-27b-ptq1-32k"
        | "ternary-bonsai-2.5-27b-ptq1-64k"
        | "ternary-bonsai-2.5-27b-ptq1-128k"
        | "ternary-bonsai-2.5-27b"
        | "ternary-bonsai-2.5-27b-ptq1_0"
        | "bonsai-27b"
        | "bonsai" => Some(BONSAI_27B_MODEL_ID),
        "inkling-2-mini-gsq-rco-q2k-xl"
        | "inkling-2-mini-gsq-rco-q2k-xl-32k"
        | "inkling-2-mini-gsq-rco-q2k-xl-64k"
        | "inkling-2-mini-gsq-rco-q2k-xl-128k"
        | "inkling-2-mini-gsq-rco"
        | "inkling-2-mini"
        | "inkling-2"
        | "inkling" => Some(INKLING_2_MINI_MODEL_ID),
        _ => None,
    }?;
    BOOT_MODELS.iter().find(|m| m.id == canonical_id)
}

/// Resolve the context window (`-c`) to pass to `llama-server` for `model_id`
/// and an optional config `context_length` override:
/// - Explicit `configured_ctx` (`> 0`) wins when provided
/// - Context-tagged aliases (`*-64k`, `*-128k`, `*-256k`) map to `65_536`,
///   `131_072`, and `262_144` respectively
/// - Other `lfm3-*` models default to `65_536` (64k)
/// - `bonsai*` (`Ternary-Bonsai-2.5-27B-PTQ1_0`) defaults to `32_768` (32k `q8_0` KV < 8 GiB)
/// - `inkling*` (`Inkling-2-Mini-GSQ-RCO-Q2_K_XL`) defaults to `32_768` (32k bounded SWA `LLAMA_ARG_SWA_FULL=0`)
/// - `functiongemma*` and `boot-assistant` (`functiongemma-270m-it-UD-Q6_K_XL.gguf`) default to `32_768` (32k native context)
pub fn resolve_boot_model_context(model_id: Option<&str>, configured_ctx: Option<usize>) -> usize {
    if let Some(ctx) = configured_ctx.filter(|&c| c > 0) {
        return ctx;
    }
    let lower = model_id.unwrap_or("").trim().to_ascii_lowercase();
    if lower == "lfm3-looped"
        || lower == "lfm3-omni"
        || lower == LFM3_LOOPED_MODEL_ID
        || lower == "local-lfm3-omni-looped-128k"
        || lower == LFM3_LOOPED_MODEL_FILE_NAME.to_ascii_lowercase()
    {
        LFM3_LOOPED_CTX_128K
    } else if lower.ends_with("-256k") {
        LFM3_CTX_256K
    } else if lower.ends_with("-128k") {
        LFM3_CTX_128K
    } else if lower.ends_with("-64k") {
        LFM3_CTX_64K
    } else if lower.ends_with("-32k") {
        BONSAI_CTX_32K
    } else if lower.ends_with("-16k") {
        BONSAI_CTX_16K
    } else if lower.starts_with("lfm3") {
        LFM3_CTX_64K
    } else if lower.contains("bonsai") || lower.contains("ptq1") {
        BONSAI_CTX_32K
    } else if lower.contains("inkling") {
        INKLING_CTX_32K
    } else if lower == "boot-assistant"
        || lower.contains("boot-assistant")
        || lower.contains("functiongemma")
    {
        FUNCTIONGEMMA_CTX_32K
    } else {
        8_192
    }
}

/// Alias the spawned server gives the model; the chat client targets this id.
pub const SERVER_ALIAS: &str = "boot-assistant";

/// Port the boot assistant's llama-server binds. Picked away from the usual
/// vLLM/LM Studio/Ollama ports so it never collides with a user's server.
pub const SERVER_PORT: u16 = 8787;

/// `~/.local/share/selfware/boot` (platform data dir), or `$SELFWARE_BOOT_DIR`
/// when explicitly set to a non-empty path.
pub fn boot_dir() -> PathBuf {
    if let Some(override_dir) = std::env::var_os("SELFWARE_BOOT_DIR") {
        if !override_dir.is_empty() {
            return PathBuf::from(override_dir);
        }
    }
    dirs::data_local_dir()
        .unwrap_or_else(|| PathBuf::from("."))
        .join("selfware")
        .join("boot")
}

pub fn model_path_in(dir: &Path) -> PathBuf {
    dir.join(MODEL_FILE_NAME)
}

/// sha256 hex digest of a regular file, streamed without following symlinks
/// (the model can be multi-GB — never read it into memory).
pub fn sha256_file(path: &Path) -> Result<String> {
    let mut file =
        open_regular_read_nofollow(path).with_context(|| format!("opening {}", path.display()))?;
    let mut hasher = Sha256::new();
    std::io::copy(&mut file, &mut hasher)?;
    Ok(format!("{:x}", hasher.finalize()))
}

/// Verify `path` against a specific [`BootModelSpec`]: 64-hex `spec.sha256`
/// pin, regular-file, and size gates first (cheap), then the full streamed
/// sha256 digest.
pub fn verify_model_file_spec(path: &Path, spec: &BootModelSpec) -> Result<bool> {
    let expected_sha = spec.sha256.trim();
    if !is_valid_sha256_hex(expected_sha) {
        return Ok(false);
    }
    let meta =
        std::fs::symlink_metadata(path).with_context(|| format!("stat {}", path.display()))?;
    if metadata_is_symlink_or_reparse(&meta) || !meta.file_type().is_file() {
        return Ok(false);
    }
    if meta.len() != spec.size_bytes {
        return Ok(false);
    }
    Ok(crate::boot::hf_hub::sha256_regular_file_cached(path)?.eq_ignore_ascii_case(expected_sha))
}

/// Whether `path` is a regular non-symlink catalog GGUF matching `spec.size_bytes`
/// and a valid 64-hex `spec.sha256`, backed by the stat-fingerprint in-process memo
/// and owner-only (`0600`) `.verified_gguf_digests.json` sidecar cache.
pub fn verify_catalog_model_file_cached(path: &Path, spec: &BootModelSpec) -> bool {
    let expected_sha = spec.sha256.trim();
    if spec.size_bytes == 0 || !is_valid_sha256_hex(expected_sha) {
        return false;
    }
    let Ok(meta) = std::fs::symlink_metadata(path) else {
        return false;
    };
    if metadata_is_symlink_or_reparse(&meta)
        || !meta.file_type().is_file()
        || meta.len() != spec.size_bytes
    {
        return false;
    }
    let _quiet_progress = crate::boot::hf_hub::ScopedSuppressHashProgressStderr::enter(true);
    crate::boot::hf_hub::check_verified_catalog_spec_cached(path, spec)
}

/// Whether `model_id` maps to a catalog [`BootModelSpec`] whose SHA-256-verified
/// regular GGUF file is already cached on disk (under `dir` or bundled beside the
/// executable) without opening any network connections.
pub fn has_verified_cached_boot_model(model_id: &str, dir: &Path) -> bool {
    if let Ok(raw_override) = std::env::var("SELFWARE_BOOT_MODEL") {
        let trimmed = raw_override.trim();
        if is_explicit_custom_boot_gguf_override(trimmed)
            && (model_id.eq_ignore_ascii_case("boot-assistant")
                || model_id.to_ascii_lowercase().contains("functiongemma"))
        {
            return validate_custom_boot_gemma3_gguf(Path::new(trimmed)).is_ok();
        }
    }
    let Some(spec) = find_boot_model_spec(model_id) else {
        return false;
    };
    let primary = dir.join(spec.file_name);
    if verify_catalog_model_file_cached(&primary, spec) {
        return true;
    }
    let exe_dir = std::env::current_exe()
        .ok()
        .and_then(|p| p.parent().map(Path::to_path_buf));
    let env_override = std::env::var("SELFWARE_BOOT_MODEL").ok();
    bundled_model_candidates(exe_dir.as_deref(), env_override.as_deref())
        .into_iter()
        .any(|cand| verify_catalog_model_file_cached(&cand, spec))
}

/// Whether the file at `path` matches any pinned model in [`BOOT_MODELS`].
pub fn verify_any_boot_model_file(path: &Path) -> Result<Option<&'static BootModelSpec>> {
    let meta =
        std::fs::symlink_metadata(path).with_context(|| format!("stat {}", path.display()))?;
    if metadata_is_symlink_or_reparse(&meta) || !meta.file_type().is_file() {
        return Ok(None);
    }
    let len = meta.len();
    let mut candidates = BOOT_MODELS
        .iter()
        .filter(|s| s.size_bytes == len && is_valid_sha256_hex(s.sha256.trim()))
        .peekable();
    if candidates.peek().is_none() {
        return Ok(None);
    }
    let actual_sha = crate::boot::hf_hub::sha256_regular_file_cached(path)?;
    Ok(candidates.find(|s| actual_sha.eq_ignore_ascii_case(s.sha256.trim())))
}

/// Whether the file at `path` is a verified pinned boot/helper model:
/// regular-file and size gates first (cheap), then the full digest.
pub fn verify_model_file(path: &Path) -> Result<bool> {
    Ok(verify_any_boot_model_file(path)?.is_some())
}

/// Platform binary name for `llama-server` (`llama-server.exe` on Windows).
pub const LLAMA_SERVER_BIN_NAME: &str = if cfg!(windows) {
    "llama-server.exe"
} else {
    "llama-server"
};

/// Candidate locations for a bundled `llama-server` binary shipped alongside
/// `selfware` (e.g. `<exe_dir>/bin/llama-server.exe` or `<exe_dir>/llama-server.exe`)
/// or installed under `boot_dir`.
pub fn bundled_llama_server_candidates(exe_dir: Option<&Path>, boot_dir: &Path) -> Vec<PathBuf> {
    let mut out = Vec::new();
    let names: &[&str] = if cfg!(windows) {
        &["llama-server.exe", "llama-server"]
    } else {
        &["llama-server", "llama-server.exe"]
    };
    if let Some(dir) = exe_dir {
        for name in names {
            out.push(dir.join("bin").join(name));
            out.push(dir.join(name));
        }
    }
    for name in names {
        out.push(boot_dir.join("bin").join(name));
        out.push(boot_dir.join(name));
    }
    out
}

/// Candidate locations for a pre-bundled GGUF model shipped inside a release
/// archive (`<exe_dir>/models/LFM3-1.7B-GSQ-1GB-IQ4_XS_RCO.gguf`,
/// `<exe_dir>/models/functiongemma-270m-it-UD-Q6_K_XL.gguf`, etc.)
/// or pointed to by `SELFWARE_BOOT_MODEL`.
pub fn bundled_model_candidates(
    exe_dir: Option<&Path>,
    env_override: Option<&str>,
) -> Vec<PathBuf> {
    let mut out = Vec::new();
    if let Some(p) = env_override {
        let trimmed = p.trim();
        if !trimmed.is_empty() {
            out.push(PathBuf::from(trimmed));
        }
    }
    if let Some(dir) = exe_dir {
        out.push(dir.join("models").join(MODEL_FILE_NAME));
        out.push(dir.join(MODEL_FILE_NAME));
        out.push(dir.join("boot").join(MODEL_FILE_NAME));
        for spec in BOOT_MODELS {
            if spec.file_name != MODEL_FILE_NAME {
                out.push(dir.join("models").join(spec.file_name));
                out.push(dir.join(spec.file_name));
                out.push(dir.join("boot").join(spec.file_name));
            }
        }
    }
    out
}

/// Locate a verified bundled model file next to the executable (or via
/// `SELFWARE_BOOT_MODEL`) so packaged Windows/macOS/Linux bundles work
/// offline without re-downloading 639 MB.
pub fn find_bundled_model() -> Option<PathBuf> {
    let exe_dir = std::env::current_exe()
        .ok()
        .and_then(|p| p.parent().map(Path::to_path_buf));
    let env_override = std::env::var("SELFWARE_BOOT_MODEL").ok();
    bundled_model_candidates(exe_dir.as_deref(), env_override.as_deref())
        .into_iter()
        .find(|candidate| verify_model_file(candidate).unwrap_or(false))
}

/// Subdirectory containing locally staged fine-tuned FunctionGemma 270M GGUFs.
pub const FINETUNED_BOOT_MODEL_SUBDIR: &str = "models/boot-assistant-ft";

/// Ordered preference of locally fine-tuned FunctionGemma 270M GGUF filenames
/// (preferring RLVR `Q8_0` first for single-head MQA logit fidelity, then
/// RLVR `Q6_K`, then SFT `Q8_0`/`Q6_K`).
pub const FINETUNED_BOOT_MODEL_FILENAMES: &[&str] = &[
    "functiongemma-270m-boot-rlvr-q8_0.gguf",
    "functiongemma-270m-boot-rlvr-q6_k.gguf",
    "functiongemma-270m-boot-sft-q8_0.gguf",
    "functiongemma-270m-boot-sft-q6_k.gguf",
];

/// Validate a custom or locally staged FunctionGemma GGUF override:
/// rejects symlinks and non-regular files, inspects the GGUF header, and
/// requires a Gemma3/FunctionGemma architecture with at least one tensor.
pub fn validate_custom_boot_gemma3_gguf(path: &Path) -> Result<PathBuf> {
    let meta = std::fs::symlink_metadata(path)
        .with_context(|| format!("boot model override not found at `{}`", path.display()))?;
    if metadata_is_symlink_or_reparse(&meta) || !meta.file_type().is_file() {
        bail!(
            "refusing non-regular or symlinked boot model file at `{}`",
            path.display()
        );
    }
    let preflight = crate::engine::inspect_gguf_file(path)
        .with_context(|| format!("inspecting custom boot GGUF `{}`", path.display()))?;
    let arch = preflight.architecture.trim().to_ascii_lowercase();
    if !matches!(arch.as_str(), "gemma3" | "gemma" | "functiongemma") {
        bail!(
            "custom boot GGUF `{}` has unsupported architecture `{}` (expected gemma3/gemma/functiongemma)",
            path.display(),
            preflight.architecture
        );
    }
    if preflight.tensor_count == 0 {
        bail!(
            "custom boot GGUF `{}` contains zero tensors",
            path.display()
        );
    }
    Ok(path.to_path_buf())
}

pub(crate) fn is_default_boot_dir_without_env_override(dir: &Path) -> bool {
    let boot_dir_overridden = std::env::var_os("SELFWARE_BOOT_DIR").is_some_and(|v| !v.is_empty());
    !boot_dir_overridden && dir == boot_dir()
}

pub(crate) fn is_explicit_custom_boot_gguf_override(raw: &str) -> bool {
    let trimmed = raw.trim();
    if trimmed.is_empty() {
        return false;
    }
    let is_exact_boot_filename = BOOT_MODELS
        .iter()
        .any(|m| m.file_name.eq_ignore_ascii_case(trimmed));
    if is_exact_boot_filename {
        return false;
    }
    let lower = trimmed.to_ascii_lowercase();
    if lower.ends_with(".gguf") || trimmed.contains('/') || trimmed.contains('\\') {
        return true;
    }
    find_boot_model_spec(trimmed).is_none()
}

pub(crate) fn resolve_manifest_staged_finetuned_boot_model() -> Result<Option<PathBuf>> {
    let Some(manifest_dir) = option_env!("CARGO_MANIFEST_DIR") else {
        return Ok(None);
    };
    let dir = Path::new(manifest_dir).join(FINETUNED_BOOT_MODEL_SUBDIR);
    for fname in FINETUNED_BOOT_MODEL_FILENAMES {
        let cand = dir.join(fname);
        match std::fs::symlink_metadata(&cand) {
            Ok(_) => return validate_custom_boot_gemma3_gguf(&cand).map(Some),
            Err(e) if e.kind() == std::io::ErrorKind::NotFound => continue,
            Err(e) => {
                return Err(e)
                    .with_context(|| format!("inspecting staged boot model `{}`", cand.display()));
            }
        }
    }
    Ok(None)
}

/// Probe `boot_dir` (and, when `allow_repo_staged_fallback` is true,
/// `<exe_dir>/models/boot-assistant-ft`, `<exe_dir>/models`,
/// `<cwd>/models/boot-assistant-ft`, and up to 4 ancestors of `exe_dir` and
/// canonicalized `exe_dir`) for a staged fine-tuned FunctionGemma GGUF.
pub fn resolve_staged_finetuned_boot_model(
    boot_dir: &Path,
    exe_dir: Option<&Path>,
    cwd: Option<&Path>,
    allow_repo_staged_fallback: bool,
) -> Result<Option<PathBuf>> {
    let mut candidate_dirs: Vec<PathBuf> = vec![boot_dir.to_path_buf()];
    if allow_repo_staged_fallback {
        let mut push_unique = |dir: PathBuf| {
            if !candidate_dirs.contains(&dir) {
                candidate_dirs.push(dir);
            }
        };
        if let Some(dir) = exe_dir {
            push_unique(dir.join(FINETUNED_BOOT_MODEL_SUBDIR));
            push_unique(dir.join("models"));
        }
        if let Some(dir) = cwd {
            push_unique(dir.join(FINETUNED_BOOT_MODEL_SUBDIR));
        }
        if let Some(dir) = exe_dir {
            for ancestor in dir.ancestors().skip(1).take(4) {
                push_unique(ancestor.join(FINETUNED_BOOT_MODEL_SUBDIR));
            }
            if let Ok(canon) = std::fs::canonicalize(dir) {
                if canon != dir {
                    push_unique(canon.join(FINETUNED_BOOT_MODEL_SUBDIR));
                    push_unique(canon.join("models"));
                    for ancestor in canon.ancestors().skip(1).take(4) {
                        push_unique(ancestor.join(FINETUNED_BOOT_MODEL_SUBDIR));
                    }
                }
            }
        }
    }
    for dir in candidate_dirs {
        for fname in FINETUNED_BOOT_MODEL_FILENAMES {
            let cand = dir.join(fname);
            match std::fs::symlink_metadata(&cand) {
                Ok(_) => return validate_custom_boot_gemma3_gguf(&cand).map(Some),
                Err(e) if e.kind() == std::io::ErrorKind::NotFound => continue,
                Err(e) => {
                    return Err(e).with_context(|| {
                        format!("inspecting staged boot model `{}`", cand.display())
                    });
                }
            }
        }
    }
    Ok(None)
}

/// Resolve an explicit `SELFWARE_BOOT_MODEL` GGUF path override (failing closed
/// when invalid/missing/symlink and not a cohort model ID) or a locally staged
/// fine-tuned FunctionGemma GGUF. Returns `Ok(None)` so baseline fallback
/// (`MODEL_SHA256` / `MODEL_SIZE_BYTES`) proceeds unchanged.
pub fn resolve_boot_assistant_override_or_staged(
    boot_dir: &Path,
    env_override: Option<&str>,
    exe_dir: Option<&Path>,
    cwd: Option<&Path>,
    allow_repo_staged_fallback: bool,
) -> Result<Option<PathBuf>> {
    if let Some(raw) = env_override {
        let trimmed = raw.trim();
        if is_explicit_custom_boot_gguf_override(trimmed) {
            return validate_custom_boot_gemma3_gguf(Path::new(trimmed)).map(Some);
        }
    }
    resolve_staged_finetuned_boot_model(boot_dir, exe_dir, cwd, allow_repo_staged_fallback)
}

pub(crate) fn is_regular_non_symlink_file(path: &Path) -> bool {
    std::fs::symlink_metadata(path)
        .is_ok_and(|m| !metadata_is_symlink_or_reparse(&m) && m.file_type().is_file())
}

/// Returns `true` if `meta` represents a symlink or (on Windows) any NTFS
/// reparse point (`FILE_ATTRIBUTE_REPARSE_POINT`, such as junctions/mount points).
#[inline]
pub(crate) fn metadata_is_symlink_or_reparse(meta: &std::fs::Metadata) -> bool {
    #[cfg(windows)]
    {
        use std::os::windows::fs::MetadataExt;
        const FILE_ATTRIBUTE_REPARSE_POINT: u32 = 0x0400;
        if (meta.file_attributes() & FILE_ATTRIBUTE_REPARSE_POINT) != 0 {
            return true;
        }
    }
    meta.file_type().is_symlink()
}

/// Validate a host filesystem target path (directory or file) before creating
/// directories, reading, or writing (`AGENTS.md` Rule 5):
/// - Rejects empty paths, NUL/control characters, and `..` (`Component::ParentDir`).
/// - Rejects all 7 private-discovery directories (`.git`, `.selfware`, `.claude`,
///   `.codex`, `.agents`, `.qwen`, `.superpowers`) lexically and after resolution.
/// - Rejects `is_disallowed_allowlist_target` and `overlaps_default_denied_path`.
/// - Walks every existing component/ancestor with `symlink_metadata` and refuses
///   symlinks (exempting only macOS OS root firmlinks `/var`, `/tmp`, `/etc`, `/home`).
pub fn validate_safe_host_target_path(path: &Path) -> Result<()> {
    validate_safe_host_target_path_in(path, None)
}

/// Same as [`validate_safe_host_target_path`], resolving relative paths against
/// `base_dir` (or current working directory when `None`).
pub fn validate_safe_host_target_path_in(path: &Path, base_dir: Option<&Path>) -> Result<()> {
    let raw = path.to_string_lossy();
    let trimmed = raw.trim();
    if trimmed.is_empty() {
        bail!("Refused empty target path");
    }
    if raw.chars().any(|c| c.is_control() || c == '\0') {
        bail!("Refused path containing control characters: `{raw}`");
    }
    if path
        .components()
        .any(|c| matches!(c, std::path::Component::ParentDir))
    {
        bail!(
            "Refused path containing parent-directory traversal `..`: `{}`",
            path.display()
        );
    }
    if crate::safety::source_context::path_contains_private_discovery_state(path) {
        bail!(
            "Refused path inside protected private-discovery directory: `{}`",
            path.display()
        );
    }
    if let Some(reason) =
        crate::safety::functiongemma_guardrail::is_disallowed_host_model_cache_target(trimmed)
    {
        bail!("Refused disallowed path `{}`: {reason}", path.display());
    }
    if crate::safety::functiongemma_guardrail::overlaps_default_denied_path(trimmed) {
        bail!("Refused protected path `{}`", path.display());
    }

    let abs = if path.is_absolute() {
        path.to_path_buf()
    } else if let Some(base) = base_dir {
        base.join(path)
    } else {
        std::env::current_dir()
            .with_context(|| format!("resolving relative path `{}`", path.display()))?
            .join(path)
    };

    let mut cur = PathBuf::new();
    let mut existing_prefix = PathBuf::new();
    let mut tail: Vec<std::ffi::OsString> = Vec::new();
    for comp in abs.components() {
        match comp {
            std::path::Component::Prefix(p) => cur.push(p.as_os_str()),
            std::path::Component::RootDir => cur.push(comp.as_os_str()),
            std::path::Component::CurDir => continue,
            std::path::Component::ParentDir => {
                bail!("Refused `..` component in path `{}`", path.display());
            }
            std::path::Component::Normal(seg) => cur.push(seg),
        }
        match std::fs::symlink_metadata(&cur) {
            Ok(meta) => {
                if metadata_is_symlink_or_reparse(&meta) {
                    let cur_str = cur.to_string_lossy();
                    let is_macos_root_firmlink = cfg!(target_os = "macos")
                        && matches!(cur_str.as_ref(), "/var" | "/tmp" | "/etc" | "/home");
                    if !is_macos_root_firmlink {
                        bail!(
                            "Refused symlinked path component `{}` in `{}`",
                            cur.display(),
                            path.display()
                        );
                    }
                }
                existing_prefix = cur.clone();
                tail.clear();
            }
            Err(e) if e.kind() == std::io::ErrorKind::NotFound => {
                if let std::path::Component::Normal(seg) = comp {
                    tail.push(seg.to_os_string());
                }
            }
            Err(e) => {
                return Err(e)
                    .with_context(|| format!("inspecting path component `{}`", cur.display()));
            }
        }
    }

    if !existing_prefix.as_os_str().is_empty() {
        let mut resolved = std::fs::canonicalize(&existing_prefix).with_context(|| {
            format!(
                "canonicalizing path ancestor `{}`",
                existing_prefix.display()
            )
        })?;
        for seg in tail {
            resolved.push(seg);
        }
        if crate::safety::source_context::path_contains_private_discovery_state(&resolved) {
            bail!(
                "Refused resolved path inside protected private-discovery directory: `{}`",
                resolved.display()
            );
        }
        let resolved_str = resolved.to_string_lossy();
        if let Some(reason) =
            crate::safety::functiongemma_guardrail::is_disallowed_host_model_cache_target(
                &resolved_str,
            )
        {
            bail!(
                "Refused resolved disallowed path `{}`: {reason}",
                resolved.display()
            );
        }
        if crate::safety::functiongemma_guardrail::overlaps_default_denied_path(&resolved_str) {
            bail!("Refused resolved protected path `{}`", resolved.display());
        }
    }
    Ok(())
}

/// Pure `PATH` lookup for `llama-server` / `llama-server.exe` that works on
/// both Windows and Unix without shelling out to `which`.
pub fn find_llama_server_in_path(path_env: Option<&std::ffi::OsStr>) -> Option<PathBuf> {
    let path_env = path_env?;
    let names: &[&str] = if cfg!(windows) {
        &["llama-server.exe", "llama-server"]
    } else {
        &["llama-server"]
    };
    for dir in std::env::split_paths(path_env) {
        for name in names {
            let candidate = dir.join(name);
            if is_regular_non_symlink_file(&candidate) {
                return Some(candidate);
            }
        }
    }
    None
}

fn find_verified_llama_server_in_path(
    path_env: Option<&std::ffi::OsStr>,
    spec_opt: Option<&LlamaServerRuntimeSpec>,
) -> Option<PathBuf> {
    let path_env = path_env?;
    let names: &[&str] = if cfg!(windows) {
        &["llama-server.exe", "llama-server"]
    } else {
        &["llama-server"]
    };
    for dir in std::env::split_paths(path_env) {
        for name in names {
            let candidate = dir.join(name);
            if validate_safe_host_target_path(&candidate).is_ok()
                && is_verified_pinned_llama_binary(&candidate, spec_opt)
            {
                return Some(candidate);
            }
        }
    }
    None
}

/// Pure resolution rule for the `llama-server` binary: prefers a verified
/// bundled/`boot_dir`/`PATH` candidate first, falling back to an explicit
/// `LLAMA_SERVER` env override ONLY when it is a regular non-symlink file
/// backed by a verified pinned runtime archive (`Slice 9 Issue 1 & Issue 9`).
pub fn resolve_llama_server(env_val: Option<String>, path_hit: Option<PathBuf>) -> Option<PathBuf> {
    resolve_llama_server_with_spec(env_val, path_hit, None)
}

pub(crate) fn resolve_llama_server_with_spec(
    env_val: Option<String>,
    path_hit: Option<PathBuf>,
    spec_opt: Option<&LlamaServerRuntimeSpec>,
) -> Option<PathBuf> {
    if let Some(p) = path_hit {
        if validate_safe_host_target_path(&p).is_ok()
            && is_verified_pinned_llama_binary(&p, spec_opt)
        {
            return Some(p);
        }
    }
    if let Some(raw) = env_val {
        let trimmed = raw.trim();
        if !trimmed.is_empty() {
            let env_path = PathBuf::from(trimmed);
            if validate_safe_host_target_path(&env_path).is_ok()
                && is_verified_pinned_llama_binary(&env_path, spec_opt)
            {
                return Some(env_path);
            }
        }
    }
    None
}

/// Find a verified pinned `llama-server` in canonical install order:
/// 1. Verified bundled beside the `selfware` executable (`<exe_dir>/bin/llama-server[.exe]` or `<exe_dir>/llama-server[.exe]`)
/// 2. Verified installed under `boot_dir()` (`~/.local/share/selfware/boot/bin/llama-server[.exe]`)
/// 3. Verified `PATH` lookup (`llama-server.exe` on Windows, `llama-server` on Unix)
/// 4. Verified `LLAMA_SERVER` env var override
pub fn find_llama_server() -> Option<PathBuf> {
    let spec_opt = current_platform_llama_runtime_spec();
    let env_val = std::env::var("LLAMA_SERVER").ok();
    let exe_dir = std::env::current_exe()
        .ok()
        .and_then(|p| p.parent().map(Path::to_path_buf));
    let bundled_hit = bundled_llama_server_candidates(exe_dir.as_deref(), &boot_dir())
        .into_iter()
        .find(|p| {
            validate_safe_host_target_path(p).is_ok()
                && is_verified_pinned_llama_binary(p, spec_opt)
        });
    let path_hit = bundled_hit.or_else(|| {
        find_verified_llama_server_in_path(std::env::var_os("PATH").as_deref(), spec_opt)
    });
    if path_hit.is_some() {
        return path_hit;
    }
    if let Some(raw) = env_val {
        let trimmed = raw.trim();
        if !trimmed.is_empty() {
            let env_path = PathBuf::from(trimmed);
            if validate_safe_host_target_path(&env_path).is_ok()
                && is_verified_pinned_llama_binary(&env_path, spec_opt)
            {
                return Some(env_path);
            }
        }
    }
    None
}

/// Marker file recording the SHA-256 archive digest of the extracted `llama-server`
/// runtime under `boot_dir()/bin/`, so upgrades (e.g. `b12110` -> `b12859`) refresh
/// stale cached binaries automatically.
pub const LLAMA_RUNTIME_MARKER_FILE: &str = ".runtime-sha256";
/// Companion marker recording the SHA-256 digest of the installed `llama-server`
/// executable itself so tampering/replacement on disk is detected on reuse.
pub const LLAMA_RUNTIME_BIN_MARKER_FILE: &str = ".runtime-bin-sha256";

/// Check whether `bin_dir/.runtime-sha256` matches `expected_sha256`.
pub fn runtime_marker_matches(bin_dir: &Path, expected_sha256: &str) -> bool {
    if std::fs::symlink_metadata(bin_dir).is_ok_and(|m| m.file_type().is_symlink()) {
        return false;
    }
    let marker = bin_dir.join(LLAMA_RUNTIME_MARKER_FILE);
    if !is_regular_non_symlink_file(&marker) {
        return false;
    }
    std::fs::read_to_string(marker)
        .ok()
        .is_some_and(|s| s.trim().eq_ignore_ascii_case(expected_sha256.trim()))
}

fn runtime_bin_marker_matches(bin_dir: &Path, expected_bin: &Path) -> bool {
    if !is_regular_non_symlink_file(expected_bin) {
        return false;
    }
    let bin_marker = bin_dir.join(LLAMA_RUNTIME_BIN_MARKER_FILE);
    if !is_regular_non_symlink_file(&bin_marker) {
        return false;
    }
    let Ok(recorded) = std::fs::read_to_string(&bin_marker) else {
        return false;
    };
    let recorded = recorded.trim();
    if !is_valid_sha256_hex(recorded) {
        return false;
    }
    sha256_file(expected_bin).is_ok_and(|actual| actual.eq_ignore_ascii_case(recorded))
}

fn write_runtime_marker_nofollow(bin_dir: &Path, file_name: &str, value: &str) -> Result<()> {
    validate_safe_host_target_path(bin_dir)?;
    let bin_meta = std::fs::symlink_metadata(bin_dir)
        .with_context(|| format!("inspecting runtime directory {}", bin_dir.display()))?;
    if bin_meta.file_type().is_symlink() || !bin_meta.is_dir() {
        bail!(
            "refusing to write runtime marker under symlinked or non-directory path {}",
            bin_dir.display()
        );
    }
    let marker = bin_dir.join(file_name);
    validate_safe_host_target_path(&marker)?;
    match std::fs::symlink_metadata(&marker) {
        Ok(meta) if meta.file_type().is_symlink() || !meta.file_type().is_file() => {
            bail!(
                "refusing to overwrite symlinked or non-regular runtime marker {}",
                marker.display()
            );
        }
        Ok(_) => {}
        Err(e) if e.kind() == std::io::ErrorKind::NotFound => {}
        Err(e) => {
            return Err(e)
                .with_context(|| format!("inspecting runtime marker {}", marker.display()));
        }
    }
    let payload = format!("{}\n", value.trim());
    crate::session::checkpoint::write_bytes_atomically(&marker, payload.as_bytes(), 0o600)
        .with_context(|| format!("writing runtime marker {}", marker.display()))
}

fn write_runtime_marker(bin_dir: &Path, sha256: &str) -> Result<()> {
    write_runtime_marker_nofollow(bin_dir, LLAMA_RUNTIME_MARKER_FILE, sha256)
}

fn write_runtime_bin_marker(bin_dir: &Path, bin_sha256: &str) -> Result<()> {
    write_runtime_marker_nofollow(bin_dir, LLAMA_RUNTIME_BIN_MARKER_FILE, bin_sha256)
}

fn is_usable_executable_file(path: &Path) -> bool {
    let Ok(meta) = std::fs::symlink_metadata(path) else {
        return false;
    };
    if meta.file_type().is_symlink() || !meta.file_type().is_file() || meta.len() == 0 {
        return false;
    }
    #[cfg(unix)]
    {
        use std::os::unix::fs::PermissionsExt;
        meta.permissions().mode() & 0o111 != 0
    }
    #[cfg(not(unix))]
    {
        true
    }
}

async fn stage_and_install_llama_runtime(
    dir: &Path,
    bin_dir: &Path,
    expected_bin: &Path,
    legacy_root_bin: &Path,
    spec: &LlamaServerRuntimeSpec,
) -> Result<PathBuf> {
    validate_safe_host_target_path(dir)?;
    validate_safe_host_target_path(bin_dir)?;
    if let Ok(meta) = std::fs::symlink_metadata(bin_dir) {
        if meta.file_type().is_symlink() {
            bail!(
                "refusing symlinked llama runtime directory {}",
                bin_dir.display()
            );
        }
    }
    std::fs::create_dir_all(dir).with_context(|| format!("creating {}", dir.display()))?;
    let stage_dir = dir.join(format!(".llama-stage-{}", uuid::Uuid::new_v4()));
    std::fs::create_dir_all(&stage_dir)
        .with_context(|| format!("creating staging directory {}", stage_dir.display()))?;

    let stage_result = async {
        let archive_path = stage_dir.join(spec.archive_name);
        download_verified_archive(&stage_dir, &archive_path, spec).await?;

        let staged_extract_dir = stage_dir.join("extracted");
        std::fs::create_dir_all(&staged_extract_dir)
            .with_context(|| format!("creating {}", staged_extract_dir.display()))?;
        extract_llama_runtime_archive(&archive_path, &staged_extract_dir, spec)?;

        let Some(found_staged_bin) = crate::engine::runtime_catalog::find_extracted_runtime_binary(
            &staged_extract_dir,
            LLAMA_SERVER_BIN_NAME,
        ) else {
            bail!(
                "extracted {} into {} but {} was not found",
                spec.archive_name,
                staged_extract_dir.display(),
                LLAMA_SERVER_BIN_NAME
            );
        };
        if !is_usable_executable_file(&found_staged_bin) {
            bail!(
                "extracted {} at {} is empty, symlinked, or not executable",
                LLAMA_SERVER_BIN_NAME,
                found_staged_bin.display()
            );
        }
        let staged_bin_sha = sha256_file(&found_staged_bin)?;

        let source_dir = found_staged_bin.parent().unwrap_or(&staged_extract_dir);
        crate::engine::runtime_catalog::reject_symlinks_in_tree(source_dir)?;
        let staged_cached_archive = source_dir.join(spec.archive_name);
        crate::session::checkpoint::replace_atomically(&archive_path, &staged_cached_archive)
            .with_context(|| {
                format!(
                    "retaining verified runtime archive {} in {}",
                    spec.archive_name,
                    source_dir.display()
                )
            })?;
        write_runtime_marker(source_dir, spec.sha256)?;
        write_runtime_bin_marker(source_dir, &staged_bin_sha)?;
        if !is_verified_pinned_llama_binary(&found_staged_bin, Some(spec)) {
            bail!(
                "pre-swap archive-backed runtime verification failed at {}",
                found_staged_bin.display()
            );
        }

        // Move validated `source_dir` into `dir` (same parent as `bin_dir`) BEFORE
        // touching `bin_dir` so `promote_staged_runtime_directory` can atomically
        // exchange inodes (`RENAME_SWAP` / `RENAME_EXCHANGE`) with zero missing-`bin` window.
        let swap_ready_dir = dir.join(format!(".llama-swap-{}", uuid::Uuid::new_v4()));
        std::fs::rename(source_dir, &swap_ready_dir).with_context(|| {
            format!(
                "positioning validated runtime staging dir {} at {}",
                source_dir.display(),
                swap_ready_dir.display()
            )
        })?;

        let displaced_old_dir =
            match crate::engine::runtime_catalog::promote_staged_runtime_directory(
                &swap_ready_dir,
                bin_dir,
            ) {
                Ok(old_dir) => old_dir,
                Err(err) => {
                    let _ = std::fs::remove_dir_all(&swap_ready_dir);
                    return Err(err);
                }
            };

        let post_swap_res: Result<()> = (|| {
            if !is_usable_executable_file(expected_bin) {
                bail!(
                    "swapped {} into {} but {} was not found or not executable",
                    spec.archive_name,
                    bin_dir.display(),
                    expected_bin.display()
                );
            }
            let actual_bin_sha = sha256_file(expected_bin)?;
            if !actual_bin_sha.eq_ignore_ascii_case(&staged_bin_sha) {
                bail!(
                    "post-swap binary SHA-256 mismatch at {} (expected {}, got {})",
                    expected_bin.display(),
                    staged_bin_sha,
                    actual_bin_sha
                );
            }
            if !is_verified_pinned_llama_binary(expected_bin, Some(spec)) {
                bail!(
                    "post-swap archive-backed runtime verification failed at {}",
                    expected_bin.display()
                );
            }
            Ok(())
        })();

        if let Err(err) = post_swap_res {
            let rollback_res = crate::engine::runtime_catalog::rollback_swapped_runtime_directory(
                displaced_old_dir.as_deref(),
                bin_dir,
            );
            return Err(match rollback_res {
                Ok(()) => err,
                Err(rollback_err) => err.context(format!(
                    "rolling back the promoted runtime directory also failed: {rollback_err}"
                )),
            });
        }

        if let Some(ref old_dir) = displaced_old_dir {
            let _ = std::fs::remove_dir_all(old_dir);
        }
        if is_regular_non_symlink_file(legacy_root_bin) {
            let _ = std::fs::remove_file(legacy_root_bin);
        }
        Ok(expected_bin.to_path_buf())
    }
    .await;

    let _ = std::fs::remove_dir_all(&stage_dir);
    stage_result
}

fn llama_archive_backs_binary_digest(
    parent_dir: &Path,
    candidate: &Path,
    spec: &LlamaServerRuntimeSpec,
) -> bool {
    use std::sync::atomic::{AtomicU64, Ordering};

    static VERIFY_SEQ: AtomicU64 = AtomicU64::new(0);

    if !is_regular_non_symlink_file(candidate) {
        return false;
    }
    if std::fs::symlink_metadata(parent_dir).is_ok_and(|m| m.file_type().is_symlink()) {
        return false;
    }
    let Ok(actual_bin_sha) = sha256_file(candidate) else {
        return false;
    };

    for search_dir in [Some(parent_dir), parent_dir.parent()]
        .into_iter()
        .flatten()
    {
        if std::fs::symlink_metadata(search_dir).is_ok_and(|m| m.file_type().is_symlink()) {
            continue;
        }
        let archive_candidate = search_dir.join(spec.archive_name);
        let Ok(meta) = std::fs::symlink_metadata(&archive_candidate) else {
            continue;
        };
        if meta.file_type().is_symlink()
            || !meta.file_type().is_file()
            || meta.len() == 0
            || (spec.size_bytes > 0 && meta.len() != spec.size_bytes)
        {
            continue;
        }
        let Ok(archive_sha) = sha256_file(&archive_candidate) else {
            continue;
        };
        if !archive_sha.eq_ignore_ascii_case(spec.sha256.trim()) {
            continue;
        }

        let seq = VERIFY_SEQ.fetch_add(1, Ordering::Relaxed);
        let verify_dir = std::env::temp_dir().join(format!(
            "selfware-llama-verify-{}-{seq}",
            std::process::id()
        ));
        let _ = std::fs::remove_dir_all(&verify_dir);
        if std::fs::create_dir_all(&verify_dir).is_err() {
            continue;
        }
        let matched = extract_llama_runtime_archive(&archive_candidate, &verify_dir, spec).is_ok()
            && crate::engine::runtime_catalog::find_extracted_runtime_binary(
                &verify_dir,
                LLAMA_SERVER_BIN_NAME,
            )
            .filter(|extracted| is_regular_non_symlink_file(extracted))
            .and_then(|extracted| sha256_file(&extracted).ok())
            .is_some_and(|extracted_sha| extracted_sha.eq_ignore_ascii_case(&actual_bin_sha));
        let _ = std::fs::remove_dir_all(&verify_dir);
        if matched {
            return true;
        }
    }

    false
}

pub(crate) fn is_verified_pinned_llama_binary(
    candidate: &Path,
    spec_opt: Option<&LlamaServerRuntimeSpec>,
) -> bool {
    if !is_regular_non_symlink_file(candidate) {
        return false;
    }
    if let Some(pack) = crate::engine::runtime_catalog::verified_pinned_pack_for_binary(candidate) {
        if spec_opt.is_none_or(|spec| pack.sha256.trim().eq_ignore_ascii_case(spec.sha256.trim())) {
            return true;
        }
    }
    let Some(parent_dir) = candidate.parent() else {
        return false;
    };
    if std::fs::symlink_metadata(parent_dir).is_ok_and(|m| m.file_type().is_symlink()) {
        return false;
    }
    match spec_opt {
        Some(spec) => llama_archive_backs_binary_digest(parent_dir, candidate, spec),
        None => LLAMA_SERVER_RUNTIMES
            .iter()
            .any(|rt| llama_archive_backs_binary_digest(parent_dir, candidate, rt)),
    }
}

/// Inner implementation of [`ensure_llama_server`] parameterized over the
/// platform [`LlamaServerRuntimeSpec`] and `PATH` environment for hermetic testing.
pub(crate) async fn ensure_llama_server_with_spec(
    dir: &Path,
    spec_opt: Option<&LlamaServerRuntimeSpec>,
    path_env: Option<&std::ffi::OsStr>,
) -> Result<PathBuf> {
    validate_safe_host_target_path(dir)?;
    let bin_dir = dir.join("bin");
    let expected_bin = bin_dir.join(LLAMA_SERVER_BIN_NAME);
    let legacy_root_bin = dir.join(LLAMA_SERVER_BIN_NAME);
    let allow_unverified = env_flag_enabled("SELFWARE_ALLOW_UNVERIFIED_LLAMA_SERVER");

    if is_regular_non_symlink_file(&expected_bin)
        && !std::fs::symlink_metadata(&bin_dir).is_ok_and(|m| m.file_type().is_symlink())
    {
        if is_verified_pinned_llama_binary(&expected_bin, spec_opt)
            || (spec_opt.is_none() && allow_unverified)
        {
            return Ok(expected_bin);
        }
        if let Some(spec) = spec_opt {
            if !crate::output::is_tui_active() {
                eprintln!(
                    "  Cached llama-server in {} predates pinned runtime {} or failed binary digest check — refreshing...",
                    bin_dir.display(),
                    spec.archive_name
                );
            }
        }
    } else if is_regular_non_symlink_file(&legacy_root_bin) {
        if is_verified_pinned_llama_binary(&legacy_root_bin, spec_opt)
            || (spec_opt.is_none() && allow_unverified)
        {
            return Ok(legacy_root_bin);
        }
    } else if let Some(path_hit) = find_llama_server_in_path(path_env) {
        if is_verified_pinned_llama_binary(&path_hit, spec_opt) || allow_unverified {
            return Ok(path_hit);
        }
    }

    let Some(spec) = spec_opt else {
        bail!("{}", LLAMA_INSTALL_HINT);
    };

    match stage_and_install_llama_runtime(dir, &bin_dir, &expected_bin, &legacy_root_bin, spec)
        .await
    {
        Ok(installed) => Ok(installed),
        Err(err) => {
            let bin_dir_is_symlink =
                std::fs::symlink_metadata(&bin_dir).is_ok_and(|m| m.file_type().is_symlink());
            if !bin_dir_is_symlink && is_verified_pinned_llama_binary(&expected_bin, Some(spec)) {
                return Ok(expected_bin);
            }
            let bin_marker_exists =
                std::fs::symlink_metadata(bin_dir.join(LLAMA_RUNTIME_BIN_MARKER_FILE)).is_ok();
            let bin_tampered_or_unverified = is_regular_non_symlink_file(&expected_bin)
                && (bin_marker_exists
                    || runtime_marker_matches(&bin_dir, spec.sha256)
                    || !runtime_bin_marker_matches(&bin_dir, &expected_bin))
                && !is_verified_pinned_llama_binary(&expected_bin, Some(spec));
            if bin_dir_is_symlink || bin_tampered_or_unverified {
                return Err(err.context(format!(
                    "cached {} failed integrity verification and runtime refresh failed",
                    expected_bin.display()
                )));
            }
            Err(err)
        }
    }
}

/// Ensure `llama-server` is available for the current platform:
/// 1. Validates an explicit `LLAMA_SERVER` environment override against symlinks
///    and pinned `.runtime-sha256`/`.runtime-bin-sha256` markers (or requires
///    explicit `SELFWARE_ALLOW_UNVERIFIED_LLAMA_SERVER=1` opt-in).
/// 2. Uses a release-bundled `<exe_dir>/bin/llama-server` ONLY when it is a
///    non-symlink regular file whose pinned runtime archive and binary markers match.
/// 3. Reuses `dir/bin/llama-server` ONLY when its `.runtime-sha256` and
///    `.runtime-bin-sha256` markers match (refreshing stale or tampered cached
///    binaries automatically via an atomic staging dir, failing closed if the
///    pinned refresh fails).
/// 4. Downloads, SHA-256-verifies, and extracts the pinned `b12859` archive for
///    the host OS/arch into `dir/bin/`.
pub async fn ensure_llama_server(dir: &Path) -> Result<PathBuf> {
    let spec_opt = current_platform_llama_runtime_spec();
    if let Ok(env_val) = std::env::var("LLAMA_SERVER") {
        let trimmed = env_val.trim();
        if !trimmed.is_empty() {
            let env_path = PathBuf::from(trimmed);
            validate_safe_host_target_path(&env_path)?;
            let meta = std::fs::symlink_metadata(&env_path).with_context(|| {
                format!(
                    "LLAMA_SERVER override `{}` does not exist",
                    env_path.display()
                )
            })?;
            if meta.file_type().is_symlink() || !meta.file_type().is_file() || meta.len() == 0 {
                bail!(
                    "refusing symlinked, empty, or non-regular LLAMA_SERVER override `{}`",
                    env_path.display()
                );
            }
            if is_verified_pinned_llama_binary(&env_path, spec_opt)
                || env_flag_enabled("SELFWARE_ALLOW_UNVERIFIED_LLAMA_SERVER")
            {
                return Ok(env_path);
            }
            bail!(
                "LLAMA_SERVER override `{}` lacks a verified pinned runtime archive matching the catalog SHA-256 and binary digest (set SELFWARE_ALLOW_UNVERIFIED_LLAMA_SERVER=1 to explicitly allow an unverified custom binary)",
                env_path.display()
            );
        }
    }

    let exe_dir = std::env::current_exe()
        .ok()
        .and_then(|p| p.parent().map(Path::to_path_buf));
    if let Some(ref exe) = exe_dir {
        let names: &[&str] = if cfg!(windows) {
            &["llama-server.exe", "llama-server"]
        } else {
            &["llama-server", "llama-server.exe"]
        };
        for name in names {
            for candidate in [exe.join("bin").join(name), exe.join(name)] {
                if is_verified_pinned_llama_binary(&candidate, spec_opt) {
                    return Ok(candidate);
                }
            }
        }
    }

    ensure_llama_server_with_spec(dir, spec_opt, std::env::var_os("PATH").as_deref()).await
}

async fn download_verified_archive(
    dir: &Path,
    dest: &Path,
    spec: &LlamaServerRuntimeSpec,
) -> Result<()> {
    use futures::StreamExt;

    let trimmed_url = spec.url.trim();
    if (crate::boot::offline_fallback::is_process_offline_mode()
        || crate::boot::offline_fallback::env_flag_truthy("SELFWARE_OFFLINE")
        || crate::boot::hf_hub::is_hf_offline_env())
        && !(cfg!(test) && crate::boot::offline_fallback::is_offline_loopback_url(trimmed_url))
    {
        return Err(crate::boot::offline_fallback::offline_egress_blocked_error(
            "llama_server_runtime_download",
            trimmed_url,
            format!(
                "Refusing outbound llama-server runtime download for `{}` while offline mode (`--offline` / `SELFWARE_OFFLINE` / `HF_HUB_OFFLINE`) is active.",
                spec.archive_name
            ),
        ));
    }
    if !is_valid_sha256_hex(spec.sha256) {
        bail!(
            "refusing unverified llama-server archive download for `{}`: missing valid 64-hex SHA-256 digest pin",
            spec.archive_name
        );
    }
    if crate::boot::chat::url_has_embedded_credentials(trimmed_url) {
        bail!(
            "refusing llama-server download URL with embedded credentials for `{}`",
            spec.archive_name
        );
    }
    validate_safe_host_target_path(dir)?;
    validate_safe_host_target_path(dest)?;
    if let Ok(meta) = std::fs::symlink_metadata(dest) {
        if metadata_is_symlink_or_reparse(&meta) || !meta.file_type().is_file() {
            bail!(
                "refusing symlinked or non-regular runtime archive target at {}",
                dest.display()
            );
        }
    }
    std::fs::create_dir_all(dir).with_context(|| format!("creating {}", dir.display()))?;
    if !crate::output::is_tui_active() {
        println!(
            "  Downloading llama-server runtime {} ({} MB)...",
            spec.archive_name,
            spec.size_bytes / 1_000_000
        );
    }
    let mut builder = reqwest::Client::builder().timeout(Duration::from_secs(600));
    if trimmed_url.to_ascii_lowercase().starts_with("https://") {
        builder = builder.https_only(true);
    } else if crate::config::is_local_endpoint(trimmed_url) {
        builder = builder.no_proxy();
    } else {
        bail!(
            "refusing insecure non-HTTPS remote llama-server download URL for `{}`",
            spec.archive_name
        );
    }
    let client = builder.build()?;
    let resp = client
        .get(trimmed_url)
        .send()
        .await
        .context("starting llama-server runtime download")?;
    if !resp.status().is_success() {
        bail!(
            "llama-server runtime download returned HTTP {}",
            resp.status()
        );
    }
    let (partial, mut file) = crate::session::checkpoint::create_atomic_temp_file(dest, 0o600)
        .with_context(|| format!("creating temporary archive beside {}", dest.display()))?;
    let mut temp_guard = TempFileGuard::new(partial.clone());
    let download_result = async {
        let mut stream = resp.bytes_stream();
        let mut downloaded: u64 = 0;
        while let Some(chunk) = stream.next().await {
            let chunk = chunk.context("llama-server runtime download stream")?;
            downloaded = check_download_progress(downloaded, chunk.len(), spec.size_bytes)?;
            file.write_all(&chunk)?;
        }
        check_download_complete(downloaded, spec.size_bytes)?;
        file.sync_all()?;
        Ok::<(), anyhow::Error>(())
    }
    .await;
    drop(file);
    download_result?;
    if !sha256_file(&partial)?.eq_ignore_ascii_case(spec.sha256) {
        bail!(
            "downloaded llama-server archive {} failed sha256 verification (expected {})",
            spec.archive_name,
            spec.sha256
        );
    }
    crate::session::checkpoint::replace_atomically(&partial, dest)
        .with_context(|| format!("moving {} into place", dest.display()))?;
    temp_guard.disarm();
    sync_parent_dir_unix(dest);
    Ok(())
}

#[cfg(unix)]
fn sync_parent_dir_unix(dest: &Path) {
    if let Some(parent) = dest.parent().filter(|p| !p.as_os_str().is_empty()) {
        if let Ok(dir_handle) = std::fs::File::open(parent) {
            let _ = dir_handle.sync_all();
        }
    }
}

#[cfg(not(unix))]
fn sync_parent_dir_unix(_dest: &Path) {}

fn extract_llama_runtime_archive(
    archive_path: &Path,
    bin_dir: &Path,
    spec: &LlamaServerRuntimeSpec,
) -> Result<()> {
    crate::engine::runtime_catalog::extract_runtime_archive(
        archive_path,
        spec.archive_name,
        bin_dir,
        true,
    )
}

/// Where to get llama.cpp when no server binary is available.
pub const LLAMA_INSTALL_HINT: &str = "llama-server not found. Use the bundled release archive (which includes bin/llama-server), install llama.cpp (https://github.com/ggml-org/llama.cpp), or point LLAMA_SERVER at the binary.";

/// Ensure a specific [`BootModelSpec`] exists (either pre-bundled next to the
/// executable or under `dir`) and passes strict pinned 64-hex SHA-256 integrity
/// verification against `spec.sha256` (never accepting unpinned
/// `SELFWARE_BOOT_MODEL` overrides or staged fine-tuned GGUFs via header-only sniffs).
pub async fn ensure_model_spec(dir: &Path, spec: &BootModelSpec) -> Result<PathBuf> {
    ensure_pinned_model_spec(dir, spec).await
}

/// Canonical model ID of the shipped support-system model
/// (`functiongemma-270m-it-UD-Q6_K_XL.gguf`, 273 MiB, ~476 MiB RSS).
pub const SHIPPED_BOOT_MODEL_ID: &str = "boot-assistant";

/// Canonical model ID of the primary local CPU coding upgrade model
/// (`LFM3-1.7B-GSQ-1GB-IQ4_XS_RCO.gguf`, 954 MiB, 64k/128k/256k ctx).
pub const PRIMARY_LOCAL_CODING_MODEL_ID: &str = "lfm3-1.7b-gsq-1gb";

/// Return the [`BootModelSpec`] for the default support-system model (`boot-assistant` / `functiongemma-270m-it-UD-Q6_K_XL.gguf`).
pub fn shipped_boot_model_spec() -> &'static BootModelSpec {
    find_boot_model_spec(SHIPPED_BOOT_MODEL_ID).expect("boot-assistant spec exists")
}

/// Ensure a specific [`BootModelSpec`] exists (either pre-bundled next to the
/// executable or under `dir`) and passes strict pinned SHA-256 verification
/// against `spec.sha256` (never accepting unpinned `SELFWARE_BOOT_MODEL` or
/// staged fine-tuned GGUFs via header-only sniffs).
pub async fn ensure_pinned_model_spec(dir: &Path, spec: &BootModelSpec) -> Result<PathBuf> {
    validate_safe_host_target_path(dir)?;
    if spec.size_bytes == 0 || !is_valid_sha256_hex(spec.sha256.trim()) {
        bail!(
            "refusing unpinned boot model spec `{}`: missing valid 64-hex SHA-256 digest pin",
            spec.id
        );
    }
    let exe_dir = std::env::current_exe()
        .ok()
        .and_then(|p| p.parent().map(Path::to_path_buf));
    let env_override = std::env::var("SELFWARE_BOOT_MODEL").ok();

    let path = crate::boot::hf_hub::join_safe_model_dest(dir, spec.file_name)?;
    let mut existing_corrupt = false;
    let existing_meta = std::fs::symlink_metadata(&path).ok();
    if let Some(ref meta) = existing_meta {
        if metadata_is_symlink_or_reparse(meta) {
            bail!(
                "refusing symlinked model target at {} — remove the symlink manually and retry",
                path.display()
            );
        }
    }

    if spec.id == SHIPPED_BOOT_MODEL_ID {
        if let Some(ref raw) = env_override {
            let trimmed = raw.trim();
            if is_explicit_custom_boot_gguf_override(trimmed) {
                let override_path = Path::new(trimmed);
                validate_safe_host_target_path(override_path)?;
                let meta = std::fs::symlink_metadata(override_path).with_context(|| {
                    format!(
                        "refusing missing SELFWARE_BOOT_MODEL override `{}`",
                        override_path.display()
                    )
                })?;
                if metadata_is_symlink_or_reparse(&meta) || !meta.file_type().is_file() {
                    bail!(
                        "refusing symlinked or non-regular SELFWARE_BOOT_MODEL override at `{}`",
                        override_path.display()
                    );
                }
                if verify_model_file_spec(override_path, spec)? {
                    return Ok(override_path.to_path_buf());
                }
                bail!(
                    "refusing unverified boot-assistant model override at `{}`: file does not match pinned BOOT_MODELS SHA-256 digest {} (GGUF header sniff alone is not accepted)",
                    override_path.display(),
                    spec.sha256
                );
            }
        }
    }

    if let Some(meta) = existing_meta {
        if meta.file_type().is_file() && verify_model_file_spec(&path, spec)? {
            return Ok(path);
        }
        existing_corrupt = true;
        if !crate::output::is_tui_active() {
            eprintln!(
                "  boot model at {} failed sha256 verification — staging verified re-download before swap.",
                path.display()
            );
        }
    }
    if let Some(bundled) = bundled_model_candidates(exe_dir.as_deref(), env_override.as_deref())
        .into_iter()
        .find(|candidate| {
            validate_safe_host_target_path(candidate).is_ok()
                && verify_model_file_spec(candidate, spec).unwrap_or(false)
        })
    {
        return Ok(bundled);
    }
    if let Err(err) = download_model_spec(dir, &path, spec).await {
        if existing_corrupt {
            return Err(err.context(format!(
                "cached model at {} failed sha256 verification and replacement download failed",
                path.display()
            )));
        }
        return Err(err);
    }
    if !verify_model_file_spec(&path, spec)? {
        bail!(
            "downloaded boot model {} failed sha256 verification (expected {}, size {} bytes) — refusing to use it.",
            spec.file_name,
            spec.sha256,
            spec.size_bytes
        );
    }
    Ok(path)
}

/// Strictly provision a pinned [`BOOT_MODELS`] boot-assistant model for
/// `selfware init --with-boot-assistant`:
/// - Every accepted file (in `dir`, pre-bundled next to the executable, or
///   referenced by `SELFWARE_BOOT_MODEL`) MUST match a pinned 64-hex SHA-256
///   digest in [`BOOT_MODELS`].
/// - Custom or staged GGUFs that only pass a `tensor_count > 0` header sniff
///   without matching a pinned [`BOOT_MODELS`] SHA-256 digest are rejected
///   fail-closed (`AGENTS.md` Rule 3).
pub async fn ensure_pinned_boot_assistant_model(dir: &Path) -> Result<PathBuf> {
    validate_safe_host_target_path(dir)?;
    if let Ok(raw) = std::env::var("SELFWARE_BOOT_MODEL") {
        let trimmed = raw.trim();
        if !trimmed.is_empty() {
            if is_explicit_custom_boot_gguf_override(trimmed) {
                let override_path = Path::new(trimmed);
                validate_safe_host_target_path(override_path)?;
                let meta = std::fs::symlink_metadata(override_path).with_context(|| {
                    format!(
                        "refusing missing SELFWARE_BOOT_MODEL override `{}`",
                        override_path.display()
                    )
                })?;
                if metadata_is_symlink_or_reparse(&meta) || !meta.file_type().is_file() {
                    bail!(
                        "refusing symlinked or non-regular SELFWARE_BOOT_MODEL override at `{}`",
                        override_path.display()
                    );
                }
                if verify_any_boot_model_file(override_path)?.is_some() {
                    return Ok(override_path.to_path_buf());
                }
                bail!(
                    "refusing unverified boot-assistant model override at `{}`: file does not match any pinned BOOT_MODELS SHA-256 digest (GGUF header sniff alone is not accepted)",
                    override_path.display()
                );
            }
            let spec = find_boot_model_spec(trimmed).ok_or_else(|| {
                anyhow::anyhow!(
                    "refusing unknown unverified SELFWARE_BOOT_MODEL `{trimmed}`: expected a pinned BOOT_MODELS id"
                )
            })?;
            return ensure_pinned_model_spec(dir, spec).await;
        }
    }

    let shipped_spec = shipped_boot_model_spec();
    let path = model_path_in(dir);
    if let Ok(meta) = std::fs::symlink_metadata(&path) {
        if metadata_is_symlink_or_reparse(&meta) {
            bail!(
                "refusing symlinked model target at {} — remove the symlink manually and retry",
                path.display()
            );
        }
        if meta.file_type().is_file() && verify_model_file_spec(&path, shipped_spec)? {
            return Ok(path);
        }
    }
    let lfm3_path = crate::boot::hf_hub::join_safe_model_dest(dir, LFM3_1GB_MODEL_FILE_NAME)?;
    if let Ok(meta) = std::fs::symlink_metadata(&lfm3_path) {
        if metadata_is_symlink_or_reparse(&meta) {
            bail!(
                "refusing symlinked model target at {} — remove the symlink manually and retry",
                lfm3_path.display()
            );
        }
        if let Some(lfm3_spec) = find_boot_model_spec(PRIMARY_LOCAL_CODING_MODEL_ID) {
            if meta.file_type().is_file() && verify_model_file_spec(&lfm3_path, lfm3_spec)? {
                return Ok(lfm3_path);
            }
        }
    }
    if let Some(bundled) = find_bundled_model() {
        return Ok(bundled);
    }
    ensure_pinned_model_spec(dir, shipped_spec).await
}

/// Ensure the support-system model exists (either pre-bundled next to the
/// executable or under `dir`) and passes pinned SHA-256 integrity verification.
/// Downloads `functiongemma-270m-it-UD-Q6_K_XL.gguf` (273 MiB) first so the user
/// has an instant `< 500 MiB` RAM support assistant to inspect hardware readiness
/// and choose their next model (`LFM3-1.7B-GSQ` 64k/128k/256k or remote endpoints).
pub async fn ensure_model(dir: &Path) -> Result<PathBuf> {
    ensure_pinned_boot_assistant_model(dir).await
}

pub(crate) fn check_download_progress(
    downloaded: u64,
    chunk_len: usize,
    expected_size: u64,
) -> Result<u64> {
    let next = downloaded.saturating_add(chunk_len as u64);
    if next > expected_size {
        bail!(
            "model download exceeded expected size ({} > {} bytes); aborting stream",
            next,
            expected_size
        );
    }
    Ok(next)
}

pub(crate) fn check_download_complete(downloaded: u64, expected_size: u64) -> Result<()> {
    if downloaded != expected_size {
        bail!(
            "model download truncated ({} < {} bytes); refusing partial stream",
            downloaded,
            expected_size
        );
    }
    Ok(())
}

/// Render a deterministic progress bar line with percentage, MiB transferred,
/// throughput (`MiB/s`), and estimated remaining seconds (`ETA`).
pub fn format_download_progress_bar(downloaded: u64, total: u64, elapsed_secs: f64) -> String {
    format_resumed_download_progress_bar(downloaded, 0, total, elapsed_secs)
}

/// Variant of [`format_download_progress_bar`] that computes session throughput
/// strictly from bytes transferred after `resumed_from` (`AGENTS.md` Rule 4) and
/// annotates `[resumed @ X.X MiB]` when `resumed_from > 0`.
pub fn format_resumed_download_progress_bar(
    downloaded: u64,
    resumed_from: u64,
    total: u64,
    elapsed_secs: f64,
) -> String {
    let pct = if total > 0 {
        ((downloaded as f64 / total as f64) * 100.0).clamp(0.0, 100.0)
    } else {
        100.0
    };
    let width: usize = 24;
    let filled = ((pct / 100.0) * width as f64).round() as usize;
    let filled = filled.min(width);
    let bar = format!("{}{}", "█".repeat(filled), "░".repeat(width - filled));
    let dl_mib = downloaded as f64 / (1024.0 * 1024.0);
    let total_mib = total as f64 / (1024.0 * 1024.0);
    let session_mib = downloaded.saturating_sub(resumed_from) as f64 / (1024.0 * 1024.0);
    let speed_mibs = if elapsed_secs > 0.05 {
        session_mib / elapsed_secs
    } else {
        0.0
    };
    let eta_str = if downloaded >= total {
        "done".to_string()
    } else if speed_mibs > 0.05 {
        let rem_secs = ((total_mib - dl_mib).max(0.0) / speed_mibs).ceil() as u64;
        if rem_secs >= 60 {
            format!("ETA {}m{:02}s", rem_secs / 60, rem_secs % 60)
        } else {
            format!("ETA {}s", rem_secs)
        }
    } else {
        "ETA --".to_string()
    };
    let resume_tag = if resumed_from > 0 {
        format!(
            " [resumed @ {:.1} MiB]",
            resumed_from as f64 / (1024.0 * 1024.0)
        )
    } else {
        String::new()
    };
    format!(
        "  [{bar}] {pct:>5.1}%  {dl_mib:>6.1} / {total_mib:.1} MiB  ({speed_mibs:>5.1} MiB/s, {eta_str}){resume_tag}"
    )
}

/// Render a structured pre-flight card shown to the user before downloading a
/// local GGUF model, summarizing model specs, SHA256 pin, host RAM/disk checks,
/// and hardware-tailored optimization tips.
pub fn format_download_preflight_banner(
    spec: &BootModelSpec,
    dest: &Path,
    readiness: &ModelResourceReadiness,
) -> String {
    let size_mib = spec.size_bytes as f64 / (1024.0 * 1024.0);
    let short_sha = if spec.sha256.len() >= 16 {
        format!(
            "{}…{}",
            &spec.sha256[..8],
            &spec.sha256[spec.sha256.len() - 8..]
        )
    } else {
        spec.sha256.to_string()
    };
    let ram_badge = if !readiness.ram_measured {
        "UNMEASURED"
    } else if readiness.ram_ok {
        "PASS"
    } else {
        "WARN"
    };
    let disk_badge = if readiness.disk_simulated {
        "SIMULATED"
    } else if !readiness.disk_measured {
        "UNMEASURED"
    } else if readiness.disk_ok {
        "PASS"
    } else {
        "FAIL"
    };
    let ram_line = if readiness.ram_measured {
        format!(
            "  │ Host RAM:    [{}] {} MiB available (requires ~{} MiB RSS at {} ctx)",
            ram_badge,
            readiness.available_ram_mb,
            readiness.required_ram_mb,
            readiness.context_length
        )
    } else {
        format!(
            "  │ Host RAM:    [{}] available RAM unmeasured (requires ~{} MiB RSS at {} ctx)",
            ram_badge, readiness.required_ram_mb, readiness.context_length
        )
    };
    let disk_line = if readiness.disk_simulated {
        format!(
            "  │ Host Disk:   [{}] {} MiB simulated free (requires {} MiB incl. atomic buffer)",
            disk_badge, readiness.available_disk_mb, readiness.required_disk_mb
        )
    } else if readiness.disk_measured {
        format!(
            "  │ Host Disk:   [{}] {} MiB free (requires {} MiB incl. atomic buffer)",
            disk_badge, readiness.available_disk_mb, readiness.required_disk_mb
        )
    } else {
        format!(
            "  │ Host Disk:   [{}] free disk unmeasured / mount unknown (requires {} MiB incl. atomic buffer)",
            disk_badge, readiness.required_disk_mb
        )
    };
    let mut lines = vec![
        "  ┌─ Selfware Local Model Download ──────────────────────────────────────────".to_string(),
        format!("  │ Model:       {} ({})", spec.id, spec.file_name),
        format!("  │ Description: {}", spec.description),
        format!(
            "  │ Size & Pin:  {:.1} MiB ({} bytes) | SHA256 {}",
            size_mib, spec.size_bytes, short_sha
        ),
        format!("  │ Destination: {}", dest.display()),
        ram_line,
        disk_line,
        format!(
            "  │ Optimal Fit: {} (ctx {})",
            readiness.recommended_model_id, readiness.recommended_context_length
        ),
    ];
    for tip in &readiness.tips {
        lines.push(format!("  │ Tip:         {}", tip));
    }
    if spec.id == "boot-assistant" {
        lines.push(
            "  │ Next Step:   After the support assistant starts, run `selfware boot` to choose:"
                .to_string(),
        );
        lines.push(
            "  │              • Local LFM3-1.7B-GSQ (64k/128k/256k ctx, 1,580–2,040 MiB RAM)"
                .to_string(),
        );
        lines.push(
            "  │              • Cloud / Local Server (selfware-design, openrouter, ollama, vllm)"
                .to_string(),
        );
    }
    lines.push(
        "  └──────────────────────────────────────────────────────────────────────────".to_string(),
    );
    lines.join("\n")
}

struct TempFileGuard(Option<PathBuf>);

impl TempFileGuard {
    fn new(path: PathBuf) -> Self {
        Self(Some(path))
    }

    fn disarm(&mut self) {
        self.0 = None;
    }
}

impl Drop for TempFileGuard {
    fn drop(&mut self) {
        if let Some(path) = self.0.take() {
            let _ = crate::session::checkpoint::unlink_regular_file_nofollow(&path);
        }
    }
}

struct PartialDownloadCleanupGuard {
    paths: Vec<PathBuf>,
    armed: bool,
}

impl PartialDownloadCleanupGuard {
    fn new(paths: Vec<PathBuf>) -> Self {
        Self { paths, armed: true }
    }

    fn disarm(&mut self) {
        self.armed = false;
    }
}

impl Drop for PartialDownloadCleanupGuard {
    fn drop(&mut self) {
        if self.armed {
            for path in &self.paths {
                let _ = crate::session::checkpoint::unlink_regular_file_nofollow(path);
            }
        }
    }
}

/// Schema version for `<dest>.part.meta.json` partial model download receipts.
pub const PARTIAL_DOWNLOAD_META_SCHEMA_VERSION: u32 = 1;

/// Cryptographically verified sidecar metadata stored at `<dest>.part.meta.json`
/// alongside an in-progress or paused `<dest>.part` model download.
#[derive(Debug, Clone, serde::Serialize, serde::Deserialize, PartialEq, Eq)]
pub struct PartialDownloadMetadata {
    pub schema_version: u32,
    pub url: String,
    pub file_name: String,
    /// Pinned full-file SHA-256 hex digest (lowercase 64-hex).
    pub expected_sha256: String,
    pub expected_size_bytes: Option<u64>,
    pub etag: Option<String>,
    pub last_modified: Option<String>,
    pub persisted_bytes: u64,
    /// SHA-256 hex digest of bytes `0..persisted_bytes` currently synced in `<dest>.part`.
    pub prefix_sha256: String,
}

/// Callback notified with `(downloaded_bytes, expected_total_bytes)` as chunks stream to disk.
pub type DownloadProgressObserver =
    std::sync::Arc<dyn Fn(u64, Option<u64>) + Send + Sync + 'static>;

/// Cooperative pause/cancel control handle and live byte counters for resumable
/// verified model downloads (`P1.2`).
#[derive(Clone)]
pub struct DownloadControl {
    pub pause_requested: std::sync::Arc<std::sync::atomic::AtomicBool>,
    pub cancel_requested: std::sync::Arc<std::sync::atomic::AtomicBool>,
    pub discard_partial_on_cancel: bool,
    pub downloaded_bytes: std::sync::Arc<std::sync::atomic::AtomicU64>,
    pub resumed_from_bytes: std::sync::Arc<std::sync::atomic::AtomicU64>,
    progress_observer: Option<DownloadProgressObserver>,
    notify: std::sync::Arc<tokio::sync::Notify>,
}

impl std::fmt::Debug for DownloadControl {
    fn fmt(&self, f: &mut std::fmt::Formatter<'_>) -> std::fmt::Result {
        f.debug_struct("DownloadControl")
            .field("pause_requested", &self.is_pause_requested())
            .field("cancel_requested", &self.is_cancel_requested())
            .field("discard_partial_on_cancel", &self.discard_partial_on_cancel)
            .field("downloaded_bytes", &self.downloaded_bytes())
            .field("resumed_from_bytes", &self.resumed_from_bytes())
            .field("has_progress_observer", &self.progress_observer.is_some())
            .finish()
    }
}

impl Default for DownloadControl {
    fn default() -> Self {
        Self::new()
    }
}

impl DownloadControl {
    pub fn new() -> Self {
        Self {
            pause_requested: std::sync::Arc::new(std::sync::atomic::AtomicBool::new(false)),
            cancel_requested: std::sync::Arc::new(std::sync::atomic::AtomicBool::new(false)),
            discard_partial_on_cancel: true,
            downloaded_bytes: std::sync::Arc::new(std::sync::atomic::AtomicU64::new(0)),
            resumed_from_bytes: std::sync::Arc::new(std::sync::atomic::AtomicU64::new(0)),
            progress_observer: None,
            notify: std::sync::Arc::new(tokio::sync::Notify::new()),
        }
    }

    pub fn request_pause(&self) {
        self.pause_requested
            .store(true, std::sync::atomic::Ordering::SeqCst);
        self.notify.notify_waiters();
    }

    pub fn is_pause_requested(&self) -> bool {
        self.pause_requested
            .load(std::sync::atomic::Ordering::SeqCst)
    }

    pub fn clear_pause(&self) {
        self.pause_requested
            .store(false, std::sync::atomic::Ordering::SeqCst);
    }

    pub fn request_cancel(&self) {
        self.cancel_requested
            .store(true, std::sync::atomic::Ordering::SeqCst);
        self.notify.notify_waiters();
    }

    pub fn is_cancel_requested(&self) -> bool {
        self.cancel_requested
            .load(std::sync::atomic::Ordering::SeqCst)
    }

    pub fn clear_cancel(&self) {
        self.cancel_requested
            .store(false, std::sync::atomic::Ordering::SeqCst);
    }

    pub fn downloaded_bytes(&self) -> u64 {
        self.downloaded_bytes
            .load(std::sync::atomic::Ordering::SeqCst)
    }

    pub fn resumed_from_bytes(&self) -> u64 {
        self.resumed_from_bytes
            .load(std::sync::atomic::Ordering::SeqCst)
    }

    pub fn with_discard_partial_on_cancel(mut self, discard: bool) -> Self {
        self.discard_partial_on_cancel = discard;
        self
    }

    pub fn with_progress_observer<F>(mut self, observer: F) -> Self
    where
        F: Fn(u64, Option<u64>) + Send + Sync + 'static,
    {
        self.progress_observer = Some(std::sync::Arc::new(observer));
        self
    }

    /// Deterministically request cooperative pause as soon as total persisted
    /// bytes reach or exceed `threshold_bytes`.
    pub fn with_pause_after_bytes(self, threshold_bytes: u64) -> Self {
        let pause_flag = std::sync::Arc::clone(&self.pause_requested);
        let notify = std::sync::Arc::clone(&self.notify);
        let prev = self.progress_observer.clone();
        self.with_progress_observer(move |downloaded, expected| {
            if let Some(ref cb) = prev {
                cb(downloaded, expected);
            }
            if downloaded >= threshold_bytes {
                pause_flag.store(true, std::sync::atomic::Ordering::SeqCst);
                notify.notify_waiters();
            }
        })
    }

    fn record_progress(&self, downloaded: u64, expected_total: Option<u64>) {
        self.downloaded_bytes
            .store(downloaded, std::sync::atomic::Ordering::SeqCst);
        if let Some(ref cb) = self.progress_observer {
            cb(downloaded, expected_total);
        }
    }
}

tokio::task_local! {
    static AMBIENT_DOWNLOAD_CONTROL: DownloadControl;
}

/// Run `fut` with `control` installed as the task-local ambient [`DownloadControl`]
/// for any production model download invoked inside `fut` (`P1.2`).
pub async fn with_ambient_download_control<F, T>(control: DownloadControl, fut: F) -> T
where
    F: std::future::Future<Output = T>,
{
    AMBIENT_DOWNLOAD_CONTROL.scope(control, fut).await
}

static NEXT_ACTIVE_DOWNLOAD_ID: std::sync::atomic::AtomicU64 = std::sync::atomic::AtomicU64::new(1);

static ACTIVE_PRODUCTION_DOWNLOADS: std::sync::OnceLock<
    std::sync::Mutex<Vec<(u64, DownloadControl)>>,
> = std::sync::OnceLock::new();

fn active_production_downloads_registry() -> &'static std::sync::Mutex<Vec<(u64, DownloadControl)>>
{
    ACTIVE_PRODUCTION_DOWNLOADS.get_or_init(|| std::sync::Mutex::new(Vec::new()))
}

/// Return a clone of the most recently registered active production [`DownloadControl`],
/// if any model download is currently in flight.
pub fn active_production_download_control() -> Option<DownloadControl> {
    let guard = active_production_downloads_registry()
        .lock()
        .unwrap_or_else(|e| e.into_inner());
    guard.last().map(|(_, ctrl)| ctrl.clone())
}

#[cfg(test)]
pub(crate) fn active_production_download_count() -> usize {
    active_production_downloads_registry()
        .lock()
        .unwrap_or_else(|e| e.into_inner())
        .len()
}

/// Cooperatively request pause on all currently active production model downloads,
/// returning the number of active download controls signaled.
pub fn request_pause_active_downloads() -> usize {
    let controls: Vec<DownloadControl> = {
        let guard = active_production_downloads_registry()
            .lock()
            .unwrap_or_else(|e| e.into_inner());
        guard.iter().map(|(_, ctrl)| ctrl.clone()).collect()
    };
    let count = controls.len();
    for ctrl in controls {
        ctrl.request_pause();
    }
    count
}

/// RAII scope attaching an active [`DownloadControl`] (explicit, task-local ambient,
/// or fresh signal-connected production handle) to an in-flight model download and
/// automatically aborting the background `SIGINT`/shutdown watcher on `Drop`.
struct ProductionDownloadControlScope {
    registration_id: u64,
    control: DownloadControl,
    watcher_abort: Option<tokio::task::AbortHandle>,
}

impl ProductionDownloadControlScope {
    fn enter(explicit: Option<&DownloadControl>) -> Self {
        let (control, spawn_signal_watcher) = if let Some(ctrl) = explicit {
            (ctrl.clone(), false)
        } else if let Ok(ambient) = AMBIENT_DOWNLOAD_CONTROL.try_with(|c| c.clone()) {
            (ambient, true)
        } else {
            (DownloadControl::new(), true)
        };

        let registration_id =
            NEXT_ACTIVE_DOWNLOAD_ID.fetch_add(1, std::sync::atomic::Ordering::SeqCst);
        {
            let mut guard = active_production_downloads_registry()
                .lock()
                .unwrap_or_else(|e| e.into_inner());
            guard.push((registration_id, control.clone()));
        }

        let watcher_abort = if spawn_signal_watcher {
            let preexisting_shutdown = crate::shutdown_reason().is_some();
            tokio::runtime::Handle::try_current().ok().map(|handle| {
                let watcher_ctrl = control.clone();
                handle
                    .spawn(async move {
                        let ctrl_c_fut = async {
                            if tokio::signal::ctrl_c().await.is_ok() {
                                watcher_ctrl.request_pause();
                                crate::request_shutdown_with_reason(
                                    crate::ShutdownReason::UserInterrupt,
                                );
                            } else {
                                std::future::pending::<()>().await;
                            }
                        };
                        let shutdown_poll_fut = async {
                            if preexisting_shutdown {
                                std::future::pending::<()>().await;
                            } else {
                                loop {
                                    tokio::time::sleep(Duration::from_millis(25)).await;
                                    if crate::shutdown_reason().is_some() {
                                        watcher_ctrl.request_pause();
                                        break;
                                    }
                                }
                            }
                        };
                        tokio::select! {
                            _ = ctrl_c_fut => {}
                            _ = shutdown_poll_fut => {}
                        }
                    })
                    .abort_handle()
            })
        } else {
            None
        };

        Self {
            registration_id,
            control,
            watcher_abort,
        }
    }

    fn control(&self) -> &DownloadControl {
        &self.control
    }
}

impl Drop for ProductionDownloadControlScope {
    fn drop(&mut self) {
        if let Some(ref abort) = self.watcher_abort {
            abort.abort();
        }
        let mut guard = active_production_downloads_registry()
            .lock()
            .unwrap_or_else(|e| e.into_inner());
        guard.retain(|(id, _)| *id != self.registration_id);
    }
}

/// Structured outcome of [`download_verified_model_file_with_control`] (`AGENTS.md` Rule 3).
#[derive(Debug, Clone, PartialEq, Eq)]
pub enum ModelDownloadOutcome {
    Completed {
        path: PathBuf,
        total_bytes: u64,
        resumed_from_bytes: u64,
        sha256: String,
        from_cache: bool,
    },
    Paused {
        partial_path: PathBuf,
        meta_path: PathBuf,
        persisted_bytes: u64,
        expected_bytes: Option<u64>,
    },
}

/// Typed resumable pause error returned by non-outcome wrappers such as
/// [`download_verified_model_file`] when cooperative pause triggers.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct DownloadPausedError {
    pub partial_path: PathBuf,
    pub meta_path: PathBuf,
    pub persisted_bytes: u64,
    pub expected_bytes: Option<u64>,
}

impl std::fmt::Display for DownloadPausedError {
    fn fmt(&self, f: &mut std::fmt::Formatter<'_>) -> std::fmt::Result {
        match self.expected_bytes {
            Some(total) => write!(
                f,
                "model download paused at {} / {} bytes (verified partial saved at {}, metadata at {}). Re-run the same command to resume from verified byte offset {}.",
                self.persisted_bytes,
                total,
                self.partial_path.display(),
                self.meta_path.display(),
                self.persisted_bytes
            ),
            None => write!(
                f,
                "model download paused at {} bytes (expected_bytes=unknown; verified partial saved at {}, metadata at {}). Re-run the same command to resume from verified byte offset {}.",
                self.persisted_bytes,
                self.partial_path.display(),
                self.meta_path.display(),
                self.persisted_bytes
            ),
        }
    }
}

impl std::error::Error for DownloadPausedError {}

/// Derive the deterministic partial file path (`<dest>.part`) in `dest.parent()`.
pub fn partial_download_path(dest: &Path) -> PathBuf {
    let mut os = dest.as_os_str().to_os_string();
    os.push(".part");
    PathBuf::from(os)
}

/// Derive the deterministic sidecar metadata path (`<dest>.part.meta.json`) in `dest.parent()`.
pub fn partial_download_meta_path(dest: &Path) -> PathBuf {
    let mut os = dest.as_os_str().to_os_string();
    os.push(".part.meta.json");
    PathBuf::from(os)
}

/// Return `true` when `digest` is a valid 64-character hexadecimal SHA-256 string.
pub fn is_valid_sha256_hex(digest: &str) -> bool {
    let d = digest.trim();
    d.len() == 64 && d.bytes().all(|b| b.is_ascii_hexdigit())
}

/// Specification for a fail-closed, pre-swap SHA-256-verified model download.
#[derive(Debug, Clone)]
pub struct VerifiedDownloadSpec {
    pub id: String,
    pub file_name: String,
    pub url: String,
    pub expected_sha256: String,
    pub expected_size_bytes: Option<u64>,
    pub enforce_disk_reserve: bool,
    pub simulated_free_disk_mb: Option<u64>,
}

static SUPPRESS_STDOUT_PROGRESS: std::sync::atomic::AtomicBool =
    std::sync::atomic::AtomicBool::new(false);

/// Suppress download progress bars/banners on stdout (e.g. when `--json` is active).
pub fn set_suppress_stdout_progress(suppress: bool) {
    SUPPRESS_STDOUT_PROGRESS.store(suppress, std::sync::atomic::Ordering::Relaxed);
}

fn stdout_progress_suppressed() -> bool {
    crate::output::is_tui_active()
        || SUPPRESS_STDOUT_PROGRESS.load(std::sync::atomic::Ordering::Relaxed)
}

/// Enforce [`GUIDE_MIN_FREE_DISK_RESERVE_MB`] (`4,096 MiB`) post-download reserve
/// for any uncached model download of `size_bytes` (or `64 MiB` scratch when cached),
/// distinguishing measured vs explicitly simulated free disk space (`AGENTS.md` Rule 3).
pub fn check_download_disk_reserve_with_provenance(
    label: &str,
    size_bytes: u64,
    cached_on_disk: bool,
    avail_disk_mb: u64,
    disk_measured: bool,
    disk_simulated: bool,
) -> Result<()> {
    check_download_custom_disk_reserve_with_provenance(
        label,
        size_bytes,
        cached_on_disk,
        GUIDE_MIN_FREE_DISK_RESERVE_MB,
        avail_disk_mb,
        disk_measured,
        disk_simulated,
    )
}

fn check_download_custom_disk_reserve_with_provenance(
    label: &str,
    size_bytes: u64,
    cached_on_disk: bool,
    reserve_mb: u64,
    avail_disk_mb: u64,
    disk_measured: bool,
    disk_simulated: bool,
) -> Result<()> {
    let model_mb = size_bytes.div_ceil(1024 * 1024);
    if !disk_measured && !disk_simulated {
        bail!(
            "Disk space guard: cannot verify disk reserve for `{}` ({} MiB) because free disk space is unmeasured (requires {} MiB free reserve).",
            label,
            model_mb,
            if cached_on_disk { 64 } else { reserve_mb }
        );
    }
    if cached_on_disk {
        if avail_disk_mb < 64 {
            bail!(
                "Disk space guard: cached model `{}` requires at least 64 MiB free scratch disk space (available {} MiB).",
                label,
                avail_disk_mb
            );
        }
        return Ok(());
    }
    let required_free_mb = model_mb.saturating_add(reserve_mb);
    if avail_disk_mb < required_free_mb {
        bail!(
            "Disk space guard: downloading `{}` ({} MiB) requires keeping at least {} MiB ({:.1} GiB) free reserve (need {} MiB total free, available {} MiB). Run `selfware guide --clean unused` first.",
            label,
            model_mb,
            reserve_mb,
            reserve_mb as f64 / 1024.0,
            required_free_mb,
            avail_disk_mb
        );
    }
    Ok(())
}

/// Enforce [`GUIDE_MIN_FREE_DISK_RESERVE_MB`] (`4,096 MiB`) post-download reserve
/// for any uncached model download of `size_bytes` (or `64 MiB` scratch when cached).
pub fn check_download_disk_reserve_for_size_bytes(
    label: &str,
    size_bytes: u64,
    cached_on_disk: bool,
    avail_disk_mb: u64,
    disk_measured: bool,
) -> Result<()> {
    check_download_disk_reserve_with_provenance(
        label,
        size_bytes,
        cached_on_disk,
        avail_disk_mb,
        disk_measured,
        false,
    )
}

fn hf_auth_token_for_url(url: &str) -> Option<String> {
    let parsed = reqwest::Url::parse(url.trim()).ok()?;
    if parsed.scheme().eq_ignore_ascii_case("https")
        && parsed
            .host_str()
            .is_some_and(|h| h.eq_ignore_ascii_case("huggingface.co"))
    {
        for var in ["HF_TOKEN", "HUGGINGFACE_API_KEY"] {
            if let Ok(tok) = std::env::var(var) {
                let t = tok.trim();
                if !t.is_empty() {
                    return Some(t.to_string());
                }
            }
        }
    }
    None
}

pub(crate) fn open_regular_read_nofollow(path: &Path) -> std::io::Result<std::fs::File> {
    let meta = std::fs::symlink_metadata(path)?;
    if metadata_is_symlink_or_reparse(&meta) || !meta.file_type().is_file() {
        return Err(std::io::Error::new(
            std::io::ErrorKind::InvalidInput,
            format!("refusing symlink or non-regular file {}", path.display()),
        ));
    }
    let mut opts = std::fs::OpenOptions::new();
    opts.read(true);
    #[cfg(unix)]
    {
        use std::os::unix::fs::OpenOptionsExt;
        opts.custom_flags(libc::O_NOFOLLOW | libc::O_CLOEXEC);
    }
    #[cfg(windows)]
    {
        use std::os::windows::fs::OpenOptionsExt;
        opts.custom_flags(windows_sys::Win32::Storage::FileSystem::FILE_FLAG_OPEN_REPARSE_POINT);
    }
    let file = opts.open(path)?;
    let fmeta = file.metadata()?;
    if metadata_is_symlink_or_reparse(&fmeta) || !fmeta.file_type().is_file() {
        return Err(std::io::Error::new(
            std::io::ErrorKind::InvalidInput,
            format!("opened descriptor is not a regular file {}", path.display()),
        ));
    }
    Ok(file)
}

fn ensure_regular_file_or_not_found_nofollow(
    path: &Path,
    role: &str,
) -> Result<Option<std::fs::Metadata>> {
    validate_safe_host_target_path(path)?;
    match std::fs::symlink_metadata(path) {
        Ok(meta) => {
            if metadata_is_symlink_or_reparse(&meta) {
                bail!(
                    "refusing symlinked {role} at {} — remove the symlink manually and retry",
                    path.display()
                );
            }
            if !meta.file_type().is_file() {
                bail!(
                    "refusing non-regular {role} at {} — remove it manually and retry",
                    path.display()
                );
            }
            Ok(Some(meta))
        }
        Err(e) if e.kind() == std::io::ErrorKind::NotFound => Ok(None),
        Err(e) => Err(e).with_context(|| format!("inspecting {role} at {}", path.display())),
    }
}

fn unlink_if_exists_regular_nofollow(path: &Path, role: &str) -> Result<()> {
    if ensure_regular_file_or_not_found_nofollow(path, role)?.is_some() {
        match crate::session::checkpoint::unlink_regular_file_nofollow(path) {
            Ok(()) => {}
            Err(e) if e.kind() == std::io::ErrorKind::NotFound => {}
            Err(e) => {
                return Err(e).with_context(|| format!("unlinking {role} at {}", path.display()));
            }
        }
    }
    Ok(())
}

fn hash_regular_file_nofollow(path: &Path) -> Result<(u64, String, Sha256)> {
    let mut file = open_regular_read_nofollow(path)
        .with_context(|| format!("opening {} for SHA-256 verification", path.display()))?;
    let mut hasher = Sha256::new();
    let bytes_hashed = std::io::copy(&mut file, &mut hasher)
        .with_context(|| format!("reading {} for SHA-256 verification", path.display()))?;
    let digest = format!("{:x}", hasher.clone().finalize());
    Ok((bytes_hashed, digest, hasher))
}

fn open_partial_file_for_write_nofollow(path: &Path, offset: u64) -> Result<std::fs::File> {
    use std::io::{Seek, SeekFrom};

    ensure_regular_file_or_not_found_nofollow(path, "partial model file")?;
    let mut opts = std::fs::OpenOptions::new();
    if offset == 0 {
        opts.create(true).write(true).truncate(true);
    } else {
        opts.read(true).write(true).create(false);
    }
    #[cfg(unix)]
    {
        use std::os::unix::fs::OpenOptionsExt;
        opts.mode(0o600)
            .custom_flags(libc::O_NOFOLLOW | libc::O_CLOEXEC);
    }
    #[cfg(windows)]
    {
        use std::os::windows::fs::OpenOptionsExt;
        opts.custom_flags(windows_sys::Win32::Storage::FileSystem::FILE_FLAG_OPEN_REPARSE_POINT);
    }
    let mut file = opts
        .open(path)
        .with_context(|| format!("opening partial model file {}", path.display()))?;
    let fmeta = file
        .metadata()
        .with_context(|| format!("inspecting opened partial file {}", path.display()))?;
    if metadata_is_symlink_or_reparse(&fmeta) || !fmeta.file_type().is_file() {
        bail!(
            "refusing symlinked or non-regular partial model file at {}",
            path.display()
        );
    }
    #[cfg(unix)]
    {
        use std::os::unix::fs::PermissionsExt;
        let _ = file.set_permissions(std::fs::Permissions::from_mode(0o600));
    }
    if offset > 0 {
        if fmeta.len() != offset {
            bail!(
                "partial model file {} length changed unexpectedly (expected {} bytes, found {})",
                path.display(),
                offset,
                fmeta.len()
            );
        }
        file.seek(SeekFrom::Start(offset))
            .with_context(|| format!("seeking {} to resume offset {}", path.display(), offset))?;
    }
    Ok(file)
}

fn read_partial_download_metadata_nofollow(meta_path: &Path) -> Result<PartialDownloadMetadata> {
    use std::io::Read;

    let file = open_regular_read_nofollow(meta_path)
        .with_context(|| format!("opening partial metadata {}", meta_path.display()))?;
    let mut raw = Vec::with_capacity(512);
    file.take(64 * 1024 + 1)
        .read_to_end(&mut raw)
        .with_context(|| format!("reading partial metadata {}", meta_path.display()))?;
    if raw.len() > 64 * 1024 {
        bail!(
            "partial download metadata {} exceeds 64 KiB safety bound",
            meta_path.display()
        );
    }
    serde_json::from_slice::<PartialDownloadMetadata>(&raw)
        .with_context(|| format!("parsing partial metadata {}", meta_path.display()))
}

fn write_partial_download_metadata_nofollow(
    meta_path: &Path,
    meta: &PartialDownloadMetadata,
) -> Result<()> {
    ensure_regular_file_or_not_found_nofollow(meta_path, "partial download metadata")?;
    let mut json =
        serde_json::to_vec_pretty(meta).context("serializing PartialDownloadMetadata to JSON")?;
    json.push(b'\n');
    crate::session::checkpoint::write_bytes_atomically(meta_path, &json, 0o600)
        .with_context(|| format!("persisting partial metadata {}", meta_path.display()))
}

/// Inspect `<dest>.part` + `<dest>.part.meta.json` without modifying disk and return
/// the persisted byte count when a matching regular partial file + sidecar exist.
/// Full cryptographic `prefix_sha256` verification still runs fail-closed inside
/// `download_verified_model_file_core_with_disk_probe`.
pub(crate) fn resumable_partial_bytes_hint(
    dest: &Path,
    expected_sha256: &str,
    expected_size_bytes: Option<u64>,
) -> u64 {
    let partial_path = partial_download_path(dest);
    let meta_path = partial_download_meta_path(dest);
    let Ok(Some(pmeta)) =
        ensure_regular_file_or_not_found_nofollow(&partial_path, "partial model file")
    else {
        return 0;
    };
    let Ok(Some(_)) =
        ensure_regular_file_or_not_found_nofollow(&meta_path, "partial download metadata")
    else {
        return 0;
    };
    let plen = pmeta.len();
    if plen == 0 {
        return 0;
    }
    let Ok(meta) = read_partial_download_metadata_nofollow(&meta_path) else {
        return 0;
    };
    if meta.schema_version == PARTIAL_DOWNLOAD_META_SCHEMA_VERSION
        && meta.persisted_bytes == plen
        && is_valid_sha256_hex(&meta.expected_sha256)
        && meta
            .expected_sha256
            .eq_ignore_ascii_case(expected_sha256.trim())
        && is_valid_sha256_hex(&meta.prefix_sha256)
        && expected_size_bytes
            .is_none_or(|exp| plen <= exp && meta.expected_size_bytes.is_none_or(|m| m == exp))
    {
        plen
    } else {
        0
    }
}

fn is_valid_if_range_etag(etag: &str) -> bool {
    let t = etag.trim();
    t.len() >= 2
        && !t.starts_with("W/")
        && !t.starts_with("w/")
        && t.starts_with('"')
        && t.ends_with('"')
        && !t.chars().any(|c| c.is_control())
        && reqwest::header::HeaderValue::from_str(t).is_ok()
}

/// Strictly parse and validate an RFC 9110 `Content-Range: bytes <start>-<end>/<total|*>`
/// header on an HTTP `206 Partial Content` response.
pub(crate) fn parse_and_validate_http_206_content_range(
    header_val: Option<&str>,
    expected_offset: u64,
    spec_expected_total: Option<u64>,
    content_length: Option<u64>,
) -> Result<(u64, u64, Option<u64>)> {
    let Some(raw) = header_val.map(str::trim).filter(|s| !s.is_empty()) else {
        bail!(
            "refusing HTTP 206 Partial Content response missing Content-Range header (expected start offset {})",
            expected_offset
        );
    };
    let rest = if raw.len() >= 6 && raw[..5].eq_ignore_ascii_case("bytes") {
        let after_unit = &raw[5..];
        if !after_unit.starts_with(' ') && !after_unit.starts_with('\t') {
            bail!("malformed HTTP 206 Content-Range unit in `{raw}`");
        }
        after_unit.trim()
    } else {
        bail!("malformed HTTP 206 Content-Range `{raw}` (expected `bytes start-end/total`)");
    };

    let Some((range_part, total_part)) = rest.split_once('/') else {
        bail!("malformed HTTP 206 Content-Range `{raw}` (missing `/` separator)");
    };
    let Some((start_str, end_str)) = range_part.trim().split_once('-') else {
        bail!("malformed HTTP 206 Content-Range `{raw}` (missing `-` range separator)");
    };
    if start_str.is_empty()
        || end_str.is_empty()
        || !start_str.bytes().all(|b| b.is_ascii_digit())
        || !end_str.bytes().all(|b| b.is_ascii_digit())
    {
        bail!("malformed HTTP 206 Content-Range byte bounds in `{raw}`");
    }
    let start: u64 = start_str
        .parse()
        .with_context(|| format!("parsing Content-Range start in `{raw}`"))?;
    let end: u64 = end_str
        .parse()
        .with_context(|| format!("parsing Content-Range end in `{raw}`"))?;
    if start != expected_offset {
        bail!(
            "refusing malformed HTTP 206 Content-Range `{raw}`: start offset {} does not match verified partial offset {}",
            start,
            expected_offset
        );
    }
    if end < start {
        bail!(
            "refusing malformed HTTP 206 Content-Range `{raw}`: end {} < start {}",
            end,
            start
        );
    }
    let span = end
        .checked_sub(start)
        .and_then(|d| d.checked_add(1))
        .ok_or_else(|| anyhow::anyhow!("Content-Range span overflow in `{raw}`"))?;

    let total_trimmed = total_part.trim();
    let parsed_total = if total_trimmed == "*" {
        None
    } else {
        if total_trimmed.is_empty() || !total_trimmed.bytes().all(|b| b.is_ascii_digit()) {
            bail!("malformed HTTP 206 Content-Range total in `{raw}`");
        }
        let tot: u64 = total_trimmed
            .parse()
            .with_context(|| format!("parsing Content-Range total in `{raw}`"))?;
        if end >= tot {
            bail!(
                "refusing malformed HTTP 206 Content-Range `{raw}`: end {} >= total {}",
                end,
                tot
            );
        }
        if let Some(exp) = spec_expected_total {
            if tot != exp {
                bail!(
                    "refusing HTTP 206 Content-Range `{raw}`: total {} mismatches expected model size {} bytes",
                    tot,
                    exp
                );
            }
        }
        if end + 1 != tot {
            bail!(
                "refusing truncated HTTP 206 Content-Range `{raw}`: range end {} stops short of total {}",
                end,
                tot
            );
        }
        Some(tot)
    };

    if let Some(exp) = spec_expected_total {
        if end + 1 != exp {
            bail!(
                "refusing HTTP 206 Content-Range `{raw}`: range end {} does not match expected size {} bytes",
                end,
                exp
            );
        }
    }
    if let Some(cl) = content_length {
        if cl != span {
            bail!(
                "refusing HTTP 206 response: Content-Length {} mismatches Content-Range `{raw}` span ({} bytes)",
                cl,
                span
            );
        }
    }

    Ok((start, end, parsed_total))
}

fn open_nofollow_stderr_log(log_dir: &Path, stderr_log_path: &Path) -> Option<std::fs::File> {
    validate_safe_host_target_path(log_dir).ok()?;
    let _ = std::fs::create_dir_all(log_dir);
    let dir_meta = std::fs::symlink_metadata(log_dir).ok()?;
    if metadata_is_symlink_or_reparse(&dir_meta) || !dir_meta.is_dir() {
        return None;
    }
    validate_safe_host_target_path(stderr_log_path).ok()?;
    match std::fs::symlink_metadata(stderr_log_path) {
        Ok(meta) if metadata_is_symlink_or_reparse(&meta) || !meta.file_type().is_file() => {
            return None;
        }
        Ok(_) => {}
        Err(e) if e.kind() == std::io::ErrorKind::NotFound => {}
        Err(_) => return None,
    }
    let mut opts = std::fs::OpenOptions::new();
    opts.create(true).write(true).truncate(true);
    #[cfg(unix)]
    {
        use std::os::unix::fs::OpenOptionsExt;
        opts.mode(0o600)
            .custom_flags(libc::O_NOFOLLOW | libc::O_CLOEXEC);
    }
    let file = opts.open(stderr_log_path).ok()?;
    if !file.metadata().ok()?.file_type().is_file() {
        return None;
    }
    Some(file)
}

fn backup_existing_regular_file(src: &Path, backup_dest: &Path) -> Result<bool> {
    validate_safe_host_target_path(src)?;
    validate_safe_host_target_path(backup_dest)?;
    let Ok(meta) = std::fs::symlink_metadata(src) else {
        return Ok(false);
    };
    if metadata_is_symlink_or_reparse(&meta) {
        bail!(
            "refusing to back up symlinked model file at {}",
            src.display()
        );
    }
    if !meta.file_type().is_file() {
        return Ok(false);
    }
    match std::fs::symlink_metadata(backup_dest) {
        Ok(bmeta) => {
            if metadata_is_symlink_or_reparse(&bmeta) || !bmeta.file_type().is_file() {
                bail!(
                    "refusing to overwrite symlinked or non-regular backup target at {}",
                    backup_dest.display()
                );
            }
            let _ = crate::session::checkpoint::unlink_regular_file_nofollow(backup_dest);
        }
        Err(e) if e.kind() == std::io::ErrorKind::NotFound => {}
        Err(e) => {
            return Err(e)
                .with_context(|| format!("inspecting backup target {}", backup_dest.display()));
        }
    }
    if std::fs::hard_link(src, backup_dest).is_err() {
        let mut reader = open_regular_read_nofollow(src)
            .with_context(|| format!("opening {} for rollback backup", src.display()))?;
        let (tmp_path, mut tmp_file) =
            crate::session::checkpoint::create_atomic_temp_file(backup_dest, 0o600).with_context(
                || format!("creating temp backup beside {}", backup_dest.display()),
            )?;
        let copy_res = (|| -> Result<()> {
            std::io::copy(&mut reader, &mut tmp_file)?;
            tmp_file.sync_all()?;
            drop(tmp_file);
            crate::session::checkpoint::replace_atomically(&tmp_path, backup_dest)?;
            Ok(())
        })();
        if copy_res.is_err() {
            let _ = std::fs::remove_file(&tmp_path);
        }
        copy_res.with_context(|| {
            format!(
                "creating rollback backup of {} at {}",
                src.display(),
                backup_dest.display()
            )
        })?;
    }
    Ok(true)
}

/// Periodic OS free-disk re-probe interval (16 MiB) while streaming downloads.
pub const DISK_RESERVE_REPROBE_INTERVAL_BYTES: u64 = 16 * 1024 * 1024;

/// Bounded wait duration when reaping a terminated `llama-server` child process.
pub const LLAMA_SERVER_SHUTDOWN_WAIT_TIMEOUT: Duration = Duration::from_secs(2);

struct StreamingDiskReserveGuard<F> {
    label: String,
    target_dir: PathBuf,
    reserve_bytes: u64,
    initial_free_bytes: u64,
    bytes_written: u64,
    next_reprobe_bytes: u64,
    reprobe_interval_bytes: u64,
    disk_simulated: bool,
    probe_fn: F,
}

impl<F> StreamingDiskReserveGuard<F>
where
    F: FnMut(&Path) -> (u64, bool),
{
    fn new(
        label: &str,
        target_dir: &Path,
        reserve_bytes: u64,
        expected_size_bytes: Option<u64>,
        simulated_free_disk_mb: Option<u64>,
        reprobe_interval_bytes: u64,
        mut probe_fn: F,
    ) -> Result<Self> {
        let interval = reprobe_interval_bytes.max(1);
        let (initial_free_bytes, disk_simulated) = match simulated_free_disk_mb {
            Some(sim_mb) => (sim_mb.saturating_mul(1024 * 1024), true),
            None => {
                let (free_bytes, measured) = probe_fn(target_dir);
                if !measured {
                    let model_mb = expected_size_bytes.unwrap_or(0).div_ceil(1024 * 1024);
                    bail!(
                        "Disk space guard: cannot verify disk reserve for `{}` ({} MiB) because free disk space is unmeasured (requires {} MiB free reserve).",
                        label,
                        model_mb,
                        reserve_bytes.div_ceil(1024 * 1024)
                    );
                }
                (free_bytes, false)
            }
        };
        let expected_bytes = expected_size_bytes.unwrap_or(0);
        let required_free_bytes = reserve_bytes.saturating_add(expected_bytes);
        if initial_free_bytes < required_free_bytes {
            let model_mb = expected_bytes.div_ceil(1024 * 1024);
            let reserve_mb = reserve_bytes.div_ceil(1024 * 1024);
            let required_free_mb = required_free_bytes.div_ceil(1024 * 1024);
            let avail_mb = initial_free_bytes / (1024 * 1024);
            bail!(
                "Disk space guard: downloading `{}` ({} MiB) requires keeping at least {} MiB ({:.1} GiB) free reserve (need {} MiB total free, available {} MiB). Run `selfware guide --clean unused` first.",
                label,
                model_mb,
                reserve_mb,
                reserve_mb as f64 / 1024.0,
                required_free_mb,
                avail_mb
            );
        }
        Ok(Self {
            label: label.to_string(),
            target_dir: target_dir.to_path_buf(),
            reserve_bytes,
            initial_free_bytes,
            bytes_written: 0,
            next_reprobe_bytes: interval,
            reprobe_interval_bytes: interval,
            disk_simulated,
            probe_fn,
        })
    }

    fn before_write(&mut self, chunk_len: usize) -> Result<u64> {
        let chunk_u64 = chunk_len as u64;
        let next_written = self.bytes_written.saturating_add(chunk_u64);
        if self
            .initial_free_bytes
            .checked_sub(next_written)
            .is_none_or(|rem| rem < self.reserve_bytes)
        {
            bail!(
                "Disk space guard: streaming `{}` aborted at {:.2} MiB because writing chunk would dip below the {} MiB free disk reserve (initial free {} MiB).",
                self.label,
                next_written as f64 / (1024.0 * 1024.0),
                self.reserve_bytes.div_ceil(1024 * 1024),
                self.initial_free_bytes / (1024 * 1024)
            );
        }
        if !self.disk_simulated && next_written >= self.next_reprobe_bytes {
            let (live_free_bytes, measured) = (self.probe_fn)(&self.target_dir);
            if !measured {
                bail!(
                    "Disk space guard: streaming `{}` aborted at {:.2} MiB because live OS free disk re-probe became unmeasured (requires {} MiB free reserve).",
                    self.label,
                    next_written as f64 / (1024.0 * 1024.0),
                    self.reserve_bytes.div_ceil(1024 * 1024)
                );
            }
            if live_free_bytes
                .checked_sub(chunk_u64)
                .is_none_or(|rem| rem < self.reserve_bytes)
            {
                bail!(
                    "Disk space guard: streaming `{}` aborted at {:.2} MiB because live OS free space ({} MiB) would dip below the {} MiB free disk reserve.",
                    self.label,
                    next_written as f64 / (1024.0 * 1024.0),
                    live_free_bytes / (1024 * 1024),
                    self.reserve_bytes.div_ceil(1024 * 1024)
                );
            }
            while self.next_reprobe_bytes <= next_written {
                self.next_reprobe_bytes = self
                    .next_reprobe_bytes
                    .saturating_add(self.reprobe_interval_bytes);
            }
        }
        self.bytes_written = next_written;
        Ok(next_written)
    }
}

/// Download a model file to `<dest>.part` with cryptographically verified
/// prefix resume metadata (`<dest>.part.meta.json`), verify byte count and full
/// SHA-256 digest **before** `replace_atomically(&partial_path, dest)`, and
/// fsync the parent directory on Unix. Never follows or unlinks symlinks.
pub async fn download_verified_model_file(
    dir: &Path,
    dest: &Path,
    spec: &VerifiedDownloadSpec,
) -> Result<()> {
    download_verified_model_file_with_backup(dir, dest, spec, None).await?;
    Ok(())
}

/// Cooperative pause/resume variant of [`download_verified_model_file`] returning
/// structured [`ModelDownloadOutcome`] (`Completed` vs `Paused`) (`P1.2`).
pub async fn download_verified_model_file_with_control(
    spec: &VerifiedDownloadSpec,
    dest: &Path,
    disk_reserve_mb: Option<u64>,
    control: Option<&DownloadControl>,
) -> Result<ModelDownloadOutcome> {
    let Some(raw_parent) = dest.parent() else {
        bail!(
            "refusing unsafe model destination `{}` without parent directory",
            dest.display()
        );
    };
    let (dir, normalized_dest) = if raw_parent.as_os_str().is_empty() {
        let dot = Path::new(".");
        (dot, dot.join(dest))
    } else {
        (raw_parent, dest.to_path_buf())
    };
    if let Some(sim_mb) = spec.simulated_free_disk_mb {
        let reserve_for_sim = disk_reserve_mb.unwrap_or(GUIDE_MIN_FREE_DISK_RESERVE_MB);
        if reserve_for_sim > 0 {
            check_download_custom_disk_reserve_with_provenance(
                &spec.id,
                spec.expected_size_bytes.unwrap_or(0),
                false,
                reserve_for_sim,
                sim_mb,
                false,
                true,
            )?;
        }
        bail!(
            "simulated_inputs_require_dry_run: refusing live model download for `{}` with simulated_free_disk_mb",
            spec.id
        );
    }
    let control_scope = ProductionDownloadControlScope::enter(control);
    let (outcome, _) = download_verified_model_file_core_with_disk_probe(
        dir,
        &normalized_dest,
        spec,
        None,
        disk_reserve_mb,
        Some(control_scope.control()),
        DISK_RESERVE_REPROBE_INTERVAL_BYTES,
        detect_available_disk_bytes_measured,
    )
    .await?;
    Ok(outcome)
}

/// Variant of [`download_verified_model_file`] that optionally snapshots any
/// pre-existing regular file at `dest` to `backup_dest` *after* the new partial
/// download passes SHA-256 verification and *immediately before* `replace_atomically`.
pub async fn download_verified_model_file_with_backup(
    dir: &Path,
    dest: &Path,
    spec: &VerifiedDownloadSpec,
    backup_dest: Option<&Path>,
) -> Result<bool> {
    if let Some(sim_mb) = spec.simulated_free_disk_mb {
        check_download_disk_reserve_with_provenance(
            &spec.id,
            spec.expected_size_bytes.unwrap_or(0),
            false,
            sim_mb,
            false,
            true,
        )?;
        bail!(
            "simulated_inputs_require_dry_run: refusing live model download for `{}` with simulated_free_disk_mb",
            spec.id
        );
    }
    download_verified_model_file_with_disk_probe(
        dir,
        dest,
        spec,
        backup_dest,
        DISK_RESERVE_REPROBE_INTERVAL_BYTES,
        detect_available_disk_bytes_measured,
    )
    .await
}

pub(crate) async fn download_verified_model_file_with_disk_probe<F>(
    dir: &Path,
    dest: &Path,
    spec: &VerifiedDownloadSpec,
    backup_dest: Option<&Path>,
    reprobe_interval_bytes: u64,
    disk_probe: F,
) -> Result<bool>
where
    F: FnMut(&Path) -> (u64, bool),
{
    let control_scope = ProductionDownloadControlScope::enter(None);
    let (outcome, backed_up) = download_verified_model_file_core_with_disk_probe(
        dir,
        dest,
        spec,
        backup_dest,
        None,
        Some(control_scope.control()),
        reprobe_interval_bytes,
        disk_probe,
    )
    .await?;
    match outcome {
        ModelDownloadOutcome::Completed { .. } => Ok(backed_up),
        ModelDownloadOutcome::Paused {
            partial_path,
            meta_path,
            persisted_bytes,
            expected_bytes,
        } => Err(DownloadPausedError {
            partial_path,
            meta_path,
            persisted_bytes,
            expected_bytes,
        }
        .into()),
    }
}

#[allow(clippy::too_many_arguments)]
async fn download_verified_model_file_core_with_disk_probe<F>(
    dir: &Path,
    dest: &Path,
    spec: &VerifiedDownloadSpec,
    backup_dest: Option<&Path>,
    disk_reserve_mb: Option<u64>,
    control: Option<&DownloadControl>,
    reprobe_interval_bytes: u64,
    mut disk_probe: F,
) -> Result<(ModelDownloadOutcome, bool)>
where
    F: FnMut(&Path) -> (u64, bool),
{
    use futures::StreamExt;
    use std::io::IsTerminal;

    let clean_file_name = crate::boot::hf_hub::validate_safe_gguf_filename(&spec.file_name)?;
    if dest.parent() != Some(dir)
        || dest.file_name().and_then(|n| n.to_str()) != Some(clean_file_name.as_str())
    {
        bail!(
            "refusing unsafe model destination `{}` outside `{}`",
            dest.display(),
            dir.display()
        );
    }
    if let Some(bak) = backup_dest {
        if bak.parent() != Some(dir) {
            bail!(
                "refusing unsafe model backup destination `{}` outside `{}`",
                bak.display(),
                dir.display()
            );
        }
        validate_safe_host_target_path(bak)?;
    }
    if !is_valid_sha256_hex(&spec.expected_sha256) {
        bail!(
            "refusing unverified download for `{}`: missing valid 64-hex SHA-256 digest pin",
            spec.id
        );
    }
    let expected_sha_lower = spec.expected_sha256.trim().to_ascii_lowercase();
    let trimmed_url = spec.url.trim();
    if crate::boot::chat::url_has_embedded_credentials(trimmed_url) {
        bail!(
            "refusing download URL with embedded credentials for `{}`",
            spec.id
        );
    }
    let is_https_url = trimmed_url.to_ascii_lowercase().starts_with("https://");
    let is_local_url = crate::config::is_local_endpoint(trimmed_url);
    if !is_https_url && !is_local_url {
        bail!(
            "refusing insecure non-HTTPS remote model download URL for `{}`",
            spec.id
        );
    }

    let partial_path = partial_download_path(dest);
    let meta_path = partial_download_meta_path(dest);

    // Fail-closed path & symlink/reparse validation on `dir`, `dest`, `<dest>.part`,
    // and `<dest>.part.meta.json` BEFORE creating directories or touching disk.
    validate_safe_host_target_path(dir)?;
    ensure_regular_file_or_not_found_nofollow(dest, "model target")?;
    ensure_regular_file_or_not_found_nofollow(&partial_path, "partial model file")?;
    ensure_regular_file_or_not_found_nofollow(&meta_path, "partial download metadata")?;

    std::fs::create_dir_all(dir).with_context(|| format!("creating {}", dir.display()))?;
    let dir_meta = std::fs::symlink_metadata(dir)
        .with_context(|| format!("inspecting model directory {}", dir.display()))?;
    if metadata_is_symlink_or_reparse(&dir_meta) || !dir_meta.file_type().is_dir() {
        bail!(
            "refusing symlinked or non-directory model parent `{}`",
            dir.display()
        );
    }

    let dest_meta = ensure_regular_file_or_not_found_nofollow(dest, "model target")?;
    let partial_meta =
        ensure_regular_file_or_not_found_nofollow(&partial_path, "partial model file")?;
    let sidecar_meta =
        ensure_regular_file_or_not_found_nofollow(&meta_path, "partial download metadata")?;

    if let Some(ctrl) = control {
        ctrl.downloaded_bytes
            .store(0, std::sync::atomic::Ordering::SeqCst);
        ctrl.resumed_from_bytes
            .store(0, std::sync::atomic::Ordering::SeqCst);
        if ctrl.is_cancel_requested() {
            if ctrl.discard_partial_on_cancel {
                let _ = unlink_if_exists_regular_nofollow(&partial_path, "partial model file");
                let _ = unlink_if_exists_regular_nofollow(&meta_path, "partial download metadata");
            }
            bail!("model download cancelled for `{}`", spec.id);
        }
    }

    let spec_expected_bytes = spec.expected_size_bytes.filter(|&n| n > 0);
    let tui_active = stdout_progress_suppressed();

    // Fast path 0: `dest` already exists (`backup_dest.is_none()`) and passes full SHA-256 & size check.
    if backup_dest.is_none() {
        if let Some(ref dmeta) = dest_meta {
            let dlen = dmeta.len();
            if dlen > 0 && spec_expected_bytes.is_none_or(|exp| dlen == exp) {
                if let Ok(existing_sha) = sha256_file(dest) {
                    if existing_sha.eq_ignore_ascii_case(&expected_sha_lower) {
                        unlink_if_exists_regular_nofollow(&partial_path, "partial model file")?;
                        unlink_if_exists_regular_nofollow(&meta_path, "partial download metadata")?;
                        if let Some(ctrl) = control {
                            ctrl.record_progress(dlen, Some(dlen));
                        }
                        return Ok((
                            ModelDownloadOutcome::Completed {
                                path: dest.to_path_buf(),
                                total_bytes: dlen,
                                resumed_from_bytes: 0,
                                sha256: existing_sha.to_ascii_lowercase(),
                                from_cache: true,
                            },
                            false,
                        ));
                    }
                }
            }
        }
    }

    // Inspect any existing `<dest>.part` + `<dest>.part.meta.json` and cryptographically
    // verify `prefix_sha256` against actual on-disk bytes `0..existing_len`.
    let mut resume_offset: u64 = 0;
    let mut resume_meta: Option<PartialDownloadMetadata> = None;
    let mut seeded_hasher: Option<Sha256> = None;

    if let Some(pmeta) = partial_meta {
        let existing_len = pmeta.len();
        let verified_state: Option<(PartialDownloadMetadata, String, Sha256)> =
            if existing_len > 0 && sidecar_meta.is_some() {
                match (
                    read_partial_download_metadata_nofollow(&meta_path),
                    hash_regular_file_nofollow(&partial_path),
                ) {
                    (Ok(meta), Ok((hashed_len, actual_prefix_sha, hasher_state)))
                        if meta.schema_version == PARTIAL_DOWNLOAD_META_SCHEMA_VERSION
                            && meta.file_name == clean_file_name
                            && is_valid_sha256_hex(&meta.expected_sha256)
                            && meta
                                .expected_sha256
                                .eq_ignore_ascii_case(&expected_sha_lower)
                            && meta.persisted_bytes == existing_len
                            && hashed_len == existing_len
                            && is_valid_sha256_hex(&meta.prefix_sha256)
                            && actual_prefix_sha.eq_ignore_ascii_case(&meta.prefix_sha256)
                            && spec_expected_bytes.is_none_or(|exp| {
                                existing_len <= exp
                                    && meta.expected_size_bytes.is_none_or(|mexp| mexp == exp)
                            }) =>
                    {
                        Some((meta, actual_prefix_sha, hasher_state))
                    }
                    _ => None,
                }
            } else {
                None
            };

        match verified_state {
            Some((meta, actual_prefix_sha, hasher_state)) => {
                // Fast path 1: `<dest>.part` already holds 100% of `spec.expected_size_bytes`!
                if spec_expected_bytes == Some(existing_len) {
                    if actual_prefix_sha.eq_ignore_ascii_case(&expected_sha_lower) {
                        let backed_up = if let Some(bak) = backup_dest {
                            backup_existing_regular_file(dest, bak)?
                        } else {
                            false
                        };
                        crate::session::checkpoint::replace_atomically(&partial_path, dest)
                            .with_context(|| format!("moving {} into place", dest.display()))?;
                        unlink_if_exists_regular_nofollow(&meta_path, "partial download metadata")?;
                        sync_parent_dir_unix(dest);
                        if let Some(ctrl) = control {
                            ctrl.resumed_from_bytes
                                .store(existing_len, std::sync::atomic::Ordering::SeqCst);
                            ctrl.record_progress(existing_len, Some(existing_len));
                        }
                        if !tui_active {
                            println!(
                                "  [PASS] Verified SHA256 & promoted completed partial {} ({:.1} MiB)",
                                spec.file_name,
                                existing_len as f64 / (1024.0 * 1024.0)
                            );
                        }
                        return Ok((
                            ModelDownloadOutcome::Completed {
                                path: dest.to_path_buf(),
                                total_bytes: existing_len,
                                resumed_from_bytes: existing_len,
                                sha256: actual_prefix_sha.to_ascii_lowercase(),
                                from_cache: true,
                            },
                            backed_up,
                        ));
                    } else {
                        // 100% byte count reached in `.part`, but full SHA-256 mismatches pinned digest:
                        // discard invalid `.part` + `.part.meta.json` and download fresh from byte 0.
                        unlink_if_exists_regular_nofollow(&partial_path, "partial model file")?;
                        unlink_if_exists_regular_nofollow(&meta_path, "partial download metadata")?;
                    }
                } else {
                    resume_offset = existing_len;
                    resume_meta = Some(meta);
                    seeded_hasher = Some(hasher_state);
                }
            }
            None => {
                // Tampered, truncated, missing sidecar, or belongs to a different model SHA-256:
                // discard cleanly and start fresh from byte 0.
                unlink_if_exists_regular_nofollow(&partial_path, "partial model file")?;
                unlink_if_exists_regular_nofollow(&meta_path, "partial download metadata")?;
            }
        }
    } else if sidecar_meta.is_some() {
        // Orphan `<dest>.part.meta.json` with no `<dest>.part`: remove orphan sidecar.
        unlink_if_exists_regular_nofollow(&meta_path, "partial download metadata")?;
    }

    // Check pre-requested cooperative pause before opening network sockets.
    if let Some(ctrl) = control {
        if ctrl.is_pause_requested() {
            if resume_offset == 0 {
                let f = open_partial_file_for_write_nofollow(&partial_path, 0)?;
                f.sync_all()?;
                drop(f);
                let empty_sha = format!("{:x}", Sha256::digest(b""));
                let meta = PartialDownloadMetadata {
                    schema_version: PARTIAL_DOWNLOAD_META_SCHEMA_VERSION,
                    url: trimmed_url.to_string(),
                    file_name: clean_file_name,
                    expected_sha256: expected_sha_lower,
                    expected_size_bytes: spec_expected_bytes,
                    etag: None,
                    last_modified: None,
                    persisted_bytes: 0,
                    prefix_sha256: empty_sha,
                };
                write_partial_download_metadata_nofollow(&meta_path, &meta)?;
            } else {
                ctrl.resumed_from_bytes
                    .store(resume_offset, std::sync::atomic::Ordering::SeqCst);
                ctrl.downloaded_bytes
                    .store(resume_offset, std::sync::atomic::Ordering::SeqCst);
            }
            return Ok((
                ModelDownloadOutcome::Paused {
                    partial_path,
                    meta_path,
                    persisted_bytes: resume_offset,
                    expected_bytes: spec_expected_bytes,
                },
                false,
            ));
        }
    }

    if (crate::boot::offline_fallback::is_process_offline_mode()
        || crate::boot::offline_fallback::env_flag_truthy("SELFWARE_OFFLINE")
        || crate::boot::hf_hub::is_hf_offline_env())
        && !(cfg!(test) && crate::boot::offline_fallback::is_offline_loopback_url(trimmed_url))
    {
        return Err(crate::boot::offline_fallback::offline_egress_blocked_error(
            "boot_model_download",
            trimmed_url,
            format!(
                "Refusing outbound model download for `{}` while offline mode (`--offline` / `SELFWARE_OFFLINE` / `HF_HUB_OFFLINE`) is active.",
                spec.id
            ),
        ));
    }

    let default_enforce_reserve = spec.enforce_disk_reserve || spec.id != SHIPPED_BOOT_MODEL_ID;
    let preflight_reserve_mb: Option<u64> = match disk_reserve_mb {
        Some(0) => None,
        Some(mb) => Some(mb),
        None => {
            if default_enforce_reserve || spec_expected_bytes.is_none() {
                Some(GUIDE_MIN_FREE_DISK_RESERVE_MB)
            } else {
                None
            }
        }
    };
    if let Some(req_reserve_mb) = preflight_reserve_mb {
        let remaining_preflight_bytes = spec_expected_bytes
            .map(|exp| exp.saturating_sub(resume_offset))
            .unwrap_or(0);
        let (avail_disk_mb, disk_measured, disk_simulated) = match spec.simulated_free_disk_mb {
            Some(sim) => (sim, false, true),
            None => {
                let (avail_bytes, measured) = disk_probe(dir);
                (avail_bytes / (1024 * 1024), measured, false)
            }
        };
        check_download_custom_disk_reserve_with_provenance(
            &spec.id,
            remaining_preflight_bytes,
            false,
            req_reserve_mb,
            avail_disk_mb,
            disk_measured,
            disk_simulated,
        )?;
    }

    let mut builder = reqwest::Client::builder()
        .connect_timeout(Duration::from_secs(10))
        .read_timeout(Duration::from_secs(60))
        .timeout(Duration::from_secs(3600));
    if is_https_url {
        builder = builder.https_only(true);
    } else {
        builder = builder.no_proxy();
    }
    let client = builder.build()?;

    // Issue HTTP GET (with `Range: bytes=<offset>-` and optional `If-Range: <etag>` when
    // resuming a verified partial prefix, retrying once from byte 0 on HTTP 416).
    let mut attempt_with_range = resume_offset > 0;
    let (resp, active_resume_offset, effective_expected_bytes, resp_etag, resp_last_modified) = loop {
        let mut req = client.get(trimmed_url);
        if let Some(token) = hf_auth_token_for_url(trimmed_url) {
            req = req.bearer_auth(token);
        }
        if attempt_with_range && resume_offset > 0 {
            req = req.header(reqwest::header::RANGE, format!("bytes={resume_offset}-"));
            if let Some(etag) = resume_meta
                .as_ref()
                .and_then(|m| m.etag.as_deref())
                .filter(|e| is_valid_if_range_etag(e))
            {
                req = req.header(reqwest::header::IF_RANGE, etag);
            }
        }

        let resp = req.send().await.context("starting model download")?;
        let status = resp.status();
        let resp_etag = resp
            .headers()
            .get(reqwest::header::ETAG)
            .and_then(|v| v.to_str().ok())
            .map(|s| s.trim().to_string())
            .filter(|s| !s.is_empty());
        let resp_last_modified = resp
            .headers()
            .get(reqwest::header::LAST_MODIFIED)
            .and_then(|v| v.to_str().ok())
            .map(|s| s.trim().to_string())
            .filter(|s| !s.is_empty());

        if status == reqwest::StatusCode::RANGE_NOT_SATISFIABLE && attempt_with_range {
            // Case C (`416 Range Not Satisfiable`): remove stale `.part` + `.part.meta.json`
            // and retry once cleanly without `Range` from byte 0.
            unlink_if_exists_regular_nofollow(&partial_path, "partial model file")?;
            unlink_if_exists_regular_nofollow(&meta_path, "partial download metadata")?;
            resume_offset = 0;
            resume_meta = None;
            seeded_hasher = None;
            attempt_with_range = false;
            continue;
        }

        if status == reqwest::StatusCode::PARTIAL_CONTENT {
            if !attempt_with_range || resume_offset == 0 {
                bail!(
                        "model download returned unsolicited HTTP 206 Partial Content without Range request"
                    );
            }
            // Case A (`206 Partial Content`): strictly validate `Content-Range` before opening
            // `<dest>.part` for writing so a malformed 206 never corrupts `<dest>.part` or `dest`.
            let content_range_hdr = resp
                .headers()
                .get(reqwest::header::CONTENT_RANGE)
                .and_then(|v| v.to_str().ok());
            let raw_content_len = resp.content_length();
            let (_start, end, parsed_total) = parse_and_validate_http_206_content_range(
                content_range_hdr,
                resume_offset,
                spec_expected_bytes,
                raw_content_len,
            )?;
            let eff_expected = spec_expected_bytes
                .or(parsed_total)
                .or_else(|| end.checked_add(1));
            break (
                resp,
                resume_offset,
                eff_expected,
                resp_etag.or_else(|| resume_meta.as_ref().and_then(|m| m.etag.clone())),
                resp_last_modified
                    .or_else(|| resume_meta.as_ref().and_then(|m| m.last_modified.clone())),
            );
        }

        if status == reqwest::StatusCode::OK {
            // Case B (`200 OK` — fresh request, or server ignored `Range` / `If-Range` expired):
            // validate full Content-Length and reset offset to 0 (truncating `.part` on open).
            let raw_content_len = resp.content_length();
            if let (Some(expected_sz), Some(content_len)) = (spec_expected_bytes, raw_content_len) {
                if content_len != expected_sz {
                    bail!(
                        "model download reported unexpected Content-Length {} (expected {} bytes)",
                        content_len,
                        expected_sz
                    );
                }
            }
            if resume_offset > 0 {
                unlink_if_exists_regular_nofollow(&meta_path, "partial download metadata")?;
            }
            seeded_hasher = None;
            let eff_expected = spec_expected_bytes.or_else(|| raw_content_len.filter(|&n| n > 0));
            break (resp, 0, eff_expected, resp_etag, resp_last_modified);
        }

        bail!("model download returned HTTP {}", status);
    };

    let stream_reserve_mb: u64 = match disk_reserve_mb {
        Some(mb) => mb,
        None => {
            if default_enforce_reserve || effective_expected_bytes.is_none() {
                GUIDE_MIN_FREE_DISK_RESERVE_MB
            } else {
                0
            }
        }
    };
    let reserve_bytes = stream_reserve_mb.saturating_mul(1024 * 1024);
    let remaining_expected_bytes =
        effective_expected_bytes.map(|tot| tot.saturating_sub(active_resume_offset));
    let mut disk_guard = if reserve_bytes > 0 {
        Some(StreamingDiskReserveGuard::new(
            &spec.id,
            dir,
            reserve_bytes,
            remaining_expected_bytes,
            spec.simulated_free_disk_mb,
            reprobe_interval_bytes,
            disk_probe,
        )?)
    } else {
        None
    };

    let mut file = open_partial_file_for_write_nofollow(&partial_path, active_resume_offset)?;
    let mut cleanup_guard =
        PartialDownloadCleanupGuard::new(vec![partial_path.clone(), meta_path.clone()]);
    let mut stream_hasher = match seeded_hasher {
        Some(h) if active_resume_offset > 0 => h,
        _ => Sha256::new(),
    };

    if let Some(ctrl) = control {
        ctrl.resumed_from_bytes
            .store(active_resume_offset, std::sync::atomic::Ordering::SeqCst);
        ctrl.downloaded_bytes
            .store(active_resume_offset, std::sync::atomic::Ordering::SeqCst);
    }

    let is_tty = !tui_active && std::io::stdout().is_terminal();
    let start_instant = std::time::Instant::now();
    let total_for_progress = effective_expected_bytes.unwrap_or(0);
    let step_bytes = if total_for_progress > 0 {
        (total_for_progress / 10).max(16 * 1024 * 1024)
    } else {
        16 * 1024 * 1024
    };
    let max_bytes = effective_expected_bytes.unwrap_or(128 * 1024 * 1024 * 1024);

    enum StreamExit {
        Completed(u64),
        Paused(u64),
    }

    enum NextStreamItem<T> {
        Chunk(T),
        Interrupted,
        Eof,
    }

    let mut downloaded: u64 = active_resume_offset;
    let mut session_bytes_written: u64 = 0;
    let mut next_report: u64 = active_resume_offset.saturating_add(step_bytes);
    let mut last_tty_update = std::time::Instant::now();
    let mut stream = resp.bytes_stream();

    let stream_outcome: Result<StreamExit> = async {
        loop {
            let next_item = if let Some(ctrl) = control {
                let notified = ctrl.notify.notified();
                if ctrl.is_cancel_requested() || ctrl.is_pause_requested() {
                    NextStreamItem::Interrupted
                } else {
                    tokio::select! {
                        biased;
                        _ = async {
                            tokio::pin!(notified);
                            loop {
                                tokio::select! {
                                    _ = &mut notified => break,
                                    _ = tokio::time::sleep(Duration::from_millis(50)) => {
                                        if ctrl.is_cancel_requested() || ctrl.is_pause_requested() {
                                            break;
                                        }
                                    }
                                }
                            }
                        } => NextStreamItem::Interrupted,
                        maybe_chunk = stream.next() => match maybe_chunk {
                            Some(res) => NextStreamItem::Chunk(res),
                            None => NextStreamItem::Eof,
                        },
                    }
                }
            } else {
                match stream.next().await {
                    Some(res) => NextStreamItem::Chunk(res),
                    None => NextStreamItem::Eof,
                }
            };

            let chunk_res = match next_item {
                NextStreamItem::Eof => break,
                NextStreamItem::Interrupted => {
                    if let Some(ctrl) = control {
                        if ctrl.is_cancel_requested() {
                            if !ctrl.discard_partial_on_cancel && downloaded > 0 {
                                let _ = file.set_len(downloaded);
                                let _ = file.sync_all();
                                let prefix_sha = format!("{:x}", stream_hasher.clone().finalize());
                                let meta = PartialDownloadMetadata {
                                    schema_version: PARTIAL_DOWNLOAD_META_SCHEMA_VERSION,
                                    url: trimmed_url.to_string(),
                                    file_name: clean_file_name.clone(),
                                    expected_sha256: expected_sha_lower.clone(),
                                    expected_size_bytes: effective_expected_bytes,
                                    etag: resp_etag.clone(),
                                    last_modified: resp_last_modified.clone(),
                                    persisted_bytes: downloaded,
                                    prefix_sha256: prefix_sha,
                                };
                                if write_partial_download_metadata_nofollow(&meta_path, &meta)
                                    .is_ok()
                                {
                                    cleanup_guard.disarm();
                                }
                            }
                            bail!("model download cancelled for `{}`", spec.id);
                        }
                        if ctrl.is_pause_requested() {
                            return Ok(StreamExit::Paused(downloaded));
                        }
                    }
                    continue;
                }
                NextStreamItem::Chunk(res) => {
                    if let Some(ctrl) = control {
                        if ctrl.is_cancel_requested() {
                            if !ctrl.discard_partial_on_cancel && downloaded > 0 {
                                let _ = file.set_len(downloaded);
                                let _ = file.sync_all();
                                let prefix_sha = format!("{:x}", stream_hasher.clone().finalize());
                                let meta = PartialDownloadMetadata {
                                    schema_version: PARTIAL_DOWNLOAD_META_SCHEMA_VERSION,
                                    url: trimmed_url.to_string(),
                                    file_name: clean_file_name.clone(),
                                    expected_sha256: expected_sha_lower.clone(),
                                    expected_size_bytes: effective_expected_bytes,
                                    etag: resp_etag.clone(),
                                    last_modified: resp_last_modified.clone(),
                                    persisted_bytes: downloaded,
                                    prefix_sha256: prefix_sha,
                                };
                                if write_partial_download_metadata_nofollow(&meta_path, &meta)
                                    .is_ok()
                                {
                                    cleanup_guard.disarm();
                                }
                            }
                            bail!("model download cancelled for `{}`", spec.id);
                        }
                        if ctrl.is_pause_requested() {
                            return Ok(StreamExit::Paused(downloaded));
                        }
                    }
                    res
                }
            };

            let chunk = match chunk_res {
                Ok(bytes) => bytes,
                Err(net_err) => {
                    let base_err = anyhow::Error::new(net_err).context("model download stream");
                    if downloaded > 0 {
                        let _ = file.set_len(downloaded);
                        let _ = file.sync_all();
                        let prefix_sha = format!("{:x}", stream_hasher.clone().finalize());
                        let meta = PartialDownloadMetadata {
                            schema_version: PARTIAL_DOWNLOAD_META_SCHEMA_VERSION,
                            url: trimmed_url.to_string(),
                            file_name: clean_file_name.clone(),
                            expected_sha256: expected_sha_lower.clone(),
                            expected_size_bytes: effective_expected_bytes,
                            etag: resp_etag.clone(),
                            last_modified: resp_last_modified.clone(),
                            persisted_bytes: downloaded,
                            prefix_sha256: prefix_sha,
                        };
                        if write_partial_download_metadata_nofollow(&meta_path, &meta).is_ok() {
                            cleanup_guard.disarm();
                            return Err(base_err.context(format!(
                                "partial download saved ({downloaded} bytes); re-run to resume"
                            )));
                        }
                    }
                    return Err(base_err);
                }
            };

            let next_downloaded = check_download_progress(downloaded, chunk.len(), max_bytes)?;
            if let Some(ref mut dg) = disk_guard {
                dg.before_write(chunk.len())?;
            }
            file.write_all(&chunk)?;
            stream_hasher.update(&chunk);
            downloaded = next_downloaded;
            session_bytes_written = session_bytes_written.saturating_add(chunk.len() as u64);

            if let Some(ctrl) = control {
                ctrl.record_progress(downloaded, effective_expected_bytes);
                if ctrl.is_cancel_requested() {
                    if !ctrl.discard_partial_on_cancel && downloaded > 0 {
                        let _ = file.sync_all();
                        let prefix_sha = format!("{:x}", stream_hasher.clone().finalize());
                        let meta = PartialDownloadMetadata {
                            schema_version: PARTIAL_DOWNLOAD_META_SCHEMA_VERSION,
                            url: trimmed_url.to_string(),
                            file_name: clean_file_name.clone(),
                            expected_sha256: expected_sha_lower.clone(),
                            expected_size_bytes: effective_expected_bytes,
                            etag: resp_etag.clone(),
                            last_modified: resp_last_modified.clone(),
                            persisted_bytes: downloaded,
                            prefix_sha256: prefix_sha,
                        };
                        if write_partial_download_metadata_nofollow(&meta_path, &meta).is_ok() {
                            cleanup_guard.disarm();
                        }
                    }
                    bail!("model download cancelled for `{}`", spec.id);
                }
                if ctrl.is_pause_requested() {
                    // If this chunk already completed the entire expected download, finish promotion
                    // cleanly rather than leaving a 100%-complete download in Paused state.
                    let already_finished_all =
                        effective_expected_bytes.is_some_and(|exp| downloaded == exp);
                    if !already_finished_all {
                        return Ok(StreamExit::Paused(downloaded));
                    }
                }
            }

            if total_for_progress > 0 {
                let elapsed = start_instant.elapsed().as_secs_f64();
                if is_tty {
                    if last_tty_update.elapsed() >= Duration::from_millis(120)
                        || downloaded == total_for_progress
                    {
                        print!(
                            "\r{}",
                            format_resumed_download_progress_bar(
                                downloaded,
                                active_resume_offset,
                                total_for_progress,
                                elapsed,
                            )
                        );
                        let _ = std::io::stdout().flush();
                        last_tty_update = std::time::Instant::now();
                    }
                } else if !tui_active
                    && (downloaded >= next_report || downloaded == total_for_progress)
                {
                    println!(
                        "{}",
                        format_resumed_download_progress_bar(
                            downloaded,
                            active_resume_offset,
                            total_for_progress,
                            elapsed,
                        )
                    );
                    next_report = downloaded.saturating_add(step_bytes);
                }
            }
        }
        if is_tty && total_for_progress > 0 {
            println!();
        }
        if downloaded == 0 || session_bytes_written == 0 {
            bail!("model download produced an empty 0-byte stream; refusing partial/empty weights");
        }
        if let Some(expected_sz) = effective_expected_bytes {
            check_download_complete(downloaded, expected_sz)?;
        }
        Ok(StreamExit::Completed(downloaded))
    }
    .await;

    match stream_outcome? {
        StreamExit::Paused(persisted_bytes) => {
            file.sync_all()
                .with_context(|| format!("syncing paused partial {}", partial_path.display()))?;
            drop(file);
            let prefix_sha = format!("{:x}", stream_hasher.finalize());
            let meta = PartialDownloadMetadata {
                schema_version: PARTIAL_DOWNLOAD_META_SCHEMA_VERSION,
                url: trimmed_url.to_string(),
                file_name: clean_file_name,
                expected_sha256: expected_sha_lower,
                expected_size_bytes: effective_expected_bytes,
                etag: resp_etag,
                last_modified: resp_last_modified,
                persisted_bytes,
                prefix_sha256: prefix_sha,
            };
            write_partial_download_metadata_nofollow(&meta_path, &meta)?;
            cleanup_guard.disarm();
            sync_parent_dir_unix(&partial_path);
            Ok((
                ModelDownloadOutcome::Paused {
                    partial_path,
                    meta_path,
                    persisted_bytes,
                    expected_bytes: effective_expected_bytes,
                },
                false,
            ))
        }
        StreamExit::Completed(downloaded_bytes) => {
            file.sync_all()
                .with_context(|| format!("syncing completed partial {}", partial_path.display()))?;
            drop(file);

            // Rule 5: Verify full-file SHA-256 on `&partial_path` BEFORE `replace_atomically`.
            // `cleanup_guard` stays armed so any mismatch deletes BOTH `<dest>.part` and
            // `<dest>.part.meta.json` and leaves `dest` untouched.
            let actual_sha = sha256_file(&partial_path)?;
            if !actual_sha.eq_ignore_ascii_case(&expected_sha_lower) {
                bail!(
                    "downloaded model `{}` failed sha256 verification (expected {}, got {}) — preserving existing destination and removing partial temp file",
                    spec.file_name,
                    spec.expected_sha256,
                    actual_sha
                );
            }

            let backed_up = if let Some(bak) = backup_dest {
                backup_existing_regular_file(dest, bak)?
            } else {
                false
            };

            crate::session::checkpoint::replace_atomically(&partial_path, dest)
                .with_context(|| format!("moving {} into place", dest.display()))?;
            unlink_if_exists_regular_nofollow(&meta_path, "partial download metadata")?;
            cleanup_guard.disarm();
            sync_parent_dir_unix(dest);

            if !tui_active {
                if active_resume_offset > 0 {
                    println!(
                        "  [PASS] Verified SHA256 & installed {} ({:.1} MiB, resumed @ {:.1} MiB)",
                        spec.file_name,
                        downloaded_bytes as f64 / (1024.0 * 1024.0),
                        active_resume_offset as f64 / (1024.0 * 1024.0),
                    );
                } else {
                    println!(
                        "  [PASS] Verified SHA256 & installed {} ({:.1} MiB)",
                        spec.file_name,
                        downloaded_bytes as f64 / (1024.0 * 1024.0)
                    );
                }
            }
            Ok((
                ModelDownloadOutcome::Completed {
                    path: dest.to_path_buf(),
                    total_bytes: downloaded_bytes,
                    resumed_from_bytes: active_resume_offset,
                    sha256: actual_sha.to_ascii_lowercase(),
                    from_cache: false,
                },
                backed_up,
            ))
        }
    }
}

async fn download_model_spec(dir: &Path, dest: &Path, spec: &BootModelSpec) -> Result<()> {
    download_model_spec_with_options(dir, dest, spec, spec.id != SHIPPED_BOOT_MODEL_ID, None).await
}

/// Download a [`BootModelSpec`] with explicit disk-reserve strictness and optional
/// simulated free disk MiB (for `selfware models download` & `models upgrade`).
pub async fn download_model_spec_with_options(
    dir: &Path,
    dest: &Path,
    spec: &BootModelSpec,
    enforce_disk_reserve: bool,
    simulated_free_disk_mb: Option<u64>,
) -> Result<()> {
    validate_safe_host_target_path(dir)?;
    let default_ctx = resolve_boot_model_context(Some(spec.id), None);
    let mem = measure_memory_snapshot();
    let (avail_disk_mb, disk_measured, disk_simulated) = match simulated_free_disk_mb {
        Some(sim) => (sim, false, true),
        None => {
            let (avail, measured) = detect_available_disk_measured(dir);
            (avail, measured, false)
        }
    };
    let mut readiness = evaluate_model_resource_readiness_with_measurement(
        spec,
        default_ctx,
        false,
        mem.system_available_mb,
        mem.measured,
        avail_disk_mb,
        disk_measured,
    );
    if disk_simulated {
        readiness.disk_simulated = true;
        readiness.disk_ok = avail_disk_mb >= readiness.required_disk_mb;
    }
    let remaining_preflight_bytes = if disk_simulated {
        spec.size_bytes
    } else {
        spec.size_bytes.saturating_sub(resumable_partial_bytes_hint(
            dest,
            spec.sha256,
            Some(spec.size_bytes),
        ))
    };
    if enforce_disk_reserve {
        check_download_disk_reserve_with_provenance(
            spec.id,
            remaining_preflight_bytes,
            false,
            avail_disk_mb,
            disk_measured,
            disk_simulated,
        )?;
    } else {
        validate_download_disk_preflight(spec, dir, &readiness)?;
    }
    let host_hw = crate::engine::probe_hardware();
    if simulated_free_disk_mb.is_some() || host_hw.simulated {
        bail!(
            "simulated_inputs_require_dry_run: refusing live model download for `{}` with simulated hardware or simulated_free_disk_mb",
            spec.id
        );
    }
    if !mem.measured {
        bail!(
            "unmeasured_host_ram: refusing live model download for `{}` because host available RAM could not be measured",
            spec.id
        );
    }
    if !disk_measured {
        bail!(
            "unmeasured_host_disk: refusing live model download for `{}` because free disk space could not be measured",
            spec.id
        );
    }
    if !readiness.ram_ok && !host_hw.can_fit_cohort_model(spec.id, default_ctx) {
        bail!(
            "insufficient_ram_or_vram: refusing live model download for `{}` (requires {} MiB usable RAM/VRAM, measured {} MiB host RAM)",
            spec.id,
            readiness.required_ram_mb,
            mem.system_available_mb
        );
    }
    std::fs::create_dir_all(dir).with_context(|| format!("creating {}", dir.display()))?;
    if !stdout_progress_suppressed() {
        println!(
            "{}",
            format_download_preflight_banner(spec, dest, &readiness)
        );
    }
    let verified_spec = VerifiedDownloadSpec {
        id: spec.id.to_string(),
        file_name: spec.file_name.to_string(),
        url: spec.url.to_string(),
        expected_sha256: spec.sha256.to_string(),
        expected_size_bytes: Some(spec.size_bytes),
        enforce_disk_reserve,
        simulated_free_disk_mb: None,
    };
    download_verified_model_file(dir, dest, &verified_spec).await
}

/// Select the best pinned local model from [`BOOT_MODELS`] (4-tier cohort) that
/// fits inside `available_ram_mb` using [`required_ram_mb_for_spec`] thresholds:
/// - Tier 1 (`< 1,580` MiB): `boot-assistant` (`functiongemma-270m-it`, `520 MiB` req)
/// - Tier 2 (`1,580..2,610` MiB): `lfm3-1.7b-gsq-1gb` (`1,580–2,040 MiB` req)
/// - Tier 2 SLQ (`2,610..8,192` MiB): `lfm3-1.7b-gsq-slq` (`2,150–2,610 MiB` req)
/// - Tier 3 (`8,192..12,288` MiB): `ternary-bonsai-2.5-27b-ptq1` (`7,450–7,700 MiB` req)
/// - Tier 4 (`>= 12,288` MiB): `inkling-2-mini-gsq-rco-q2k-xl` (`10,900–11,600 MiB` req)
pub fn pick_boot_model_for_memory(available_ram_mb: u64) -> &'static BootModelSpec {
    if available_ram_mb < 1580 {
        find_boot_model_spec("boot-assistant").expect("boot-assistant spec exists")
    } else if available_ram_mb < 2610 {
        find_boot_model_spec("lfm3-1.7b-gsq-1gb").expect("lfm3-1.7b-gsq-1gb spec exists")
    } else if available_ram_mb < 8192 {
        find_boot_model_spec("lfm3-1.7b-gsq-slq").expect("lfm3-1.7b-gsq-slq spec exists")
    } else if available_ram_mb < 12_288 {
        find_boot_model_spec(BONSAI_27B_MODEL_ID).expect("ternary-bonsai-2.5-27b-ptq1 spec exists")
    } else {
        find_boot_model_spec(INKLING_2_MINI_MODEL_ID)
            .expect("inkling-2-mini-gsq-rco-q2k-xl spec exists")
    }
}

/// Measure effective `(available_mb, total_mb, measured)` host RAM via `sysinfo`,
/// clamping to Linux cgroup memory limits (`sys.cgroup_limits()`) when running
/// inside a memory-bounded container, and never substituting `total_memory()`
/// when `available_memory() == 0` (uses `total.saturating_sub(used)` instead).
fn query_effective_memory_mb(sys: &sysinfo::System) -> (u64, u64, bool) {
    let (cg_total, cg_free, cg_rss) = sys
        .cgroup_limits()
        .map(|cg| (cg.total_memory, cg.free_memory, cg.rss))
        .unwrap_or((0, 0, 0));
    let (total_mb, avail_mb, measured) = crate::engine::clamp_memory_to_cgroup(
        sys.total_memory(),
        sys.available_memory(),
        sys.used_memory(),
        cg_total,
        cg_free,
        cg_rss,
    );
    (avail_mb, total_mb, measured)
}

/// Detect available system RAM in MiB via `sysinfo` (honoring Linux cgroup limits;
/// returns `0` if memory cannot be measured).
pub fn detect_available_memory_mb() -> u64 {
    use sysinfo::{MemoryRefreshKind, RefreshKind, System};
    let mut sys = System::new_with_specifics(
        RefreshKind::nothing().with_memory(MemoryRefreshKind::everything()),
    );
    sys.refresh_memory();
    let (avail_mb, _, _) = query_effective_memory_mb(&sys);
    avail_mb
}

/// Strip Windows extended-length verbatim prefixes (`\\?\UNC\server\share` ->
/// `\\server\share`, `\\?\D:\...` -> `D:\...`) so `Path::starts_with` matches
/// `sysinfo::Disk::mount_point()` (`D:\` / `C:\`).
pub(crate) fn strip_windows_verbatim_prefix(path: &Path) -> PathBuf {
    let raw = path.to_string_lossy();
    if let Some(unc) = raw.strip_prefix(r"\\?\UNC\") {
        PathBuf::from(format!(r"\\{unc}"))
    } else if let Some(rest) = raw.strip_prefix(r"\\?\") {
        PathBuf::from(rest)
    } else {
        path.to_path_buf()
    }
}

/// Cross-platform mount-point prefix check handling Windows `\\?\` verbatim
/// paths and case-insensitive drive letters (`d:\a\...` vs `D:\`).
pub(crate) fn path_matches_disk_mount(path: &Path, mount_point: &Path) -> bool {
    let clean_path = strip_windows_verbatim_prefix(path);
    let clean_mount = strip_windows_verbatim_prefix(mount_point);
    #[cfg(not(windows))]
    {
        clean_path.starts_with(&clean_mount)
    }
    #[cfg(windows)]
    {
        if clean_path.starts_with(&clean_mount) {
            return true;
        }
        let p = clean_path
            .to_string_lossy()
            .replace('/', "\\")
            .to_ascii_lowercase();
        let mut m = clean_mount
            .to_string_lossy()
            .replace('/', "\\")
            .to_ascii_lowercase();
        if !m.is_empty() && !m.ends_with('\\') {
            if p == m {
                return true;
            }
            m.push('\\');
        }
        !m.is_empty() && p.starts_with(&m)
    }
}

/// Detect `(available_disk_bytes, measured)` on the mount point containing
/// `target_dir` via `sysinfo::Disks` (picks the longest matching mount prefix).
/// Returns `(0, false)` when no mount matches `target_dir` or the mount reports
/// zero total capacity, so callers never mistake an unknown/unmounted path for `FITS`.
pub fn detect_available_disk_bytes_measured(target_dir: &Path) -> (u64, bool) {
    use sysinfo::Disks;

    let mut probe_path = target_dir.to_path_buf();
    let canonical = loop {
        if let Ok(canon) = probe_path.canonicalize() {
            break strip_windows_verbatim_prefix(&canon);
        }
        if !probe_path.pop() {
            break strip_windows_verbatim_prefix(target_dir);
        }
    };

    let disks = Disks::new_with_refreshed_list();
    let best_match = disks
        .list()
        .iter()
        .filter(|d| path_matches_disk_mount(&canonical, d.mount_point()))
        .max_by_key(|d| d.mount_point().as_os_str().len());

    match best_match {
        Some(disk) if disk.total_space() > 0 => (disk.available_space(), true),
        _ => (0, false),
    }
}

/// Detect `(available_disk_mb, measured)` on the mount point containing
/// `target_dir` via `sysinfo::Disks` (picks the longest matching mount prefix).
/// Returns `(0, false)` when no mount matches `target_dir` or the mount reports
/// zero total capacity, so callers never mistake an unknown/unmounted path for `FITS`.
pub fn detect_available_disk_measured(target_dir: &Path) -> (u64, bool) {
    let (bytes, measured) = detect_available_disk_bytes_measured(target_dir);
    (bytes / (1024 * 1024), measured)
}

/// Detect available disk space in MiB on the mount point containing `target_dir`
/// via `sysinfo::Disks` (picks the longest matching mount prefix).
pub fn detect_available_disk_mb(target_dir: &Path) -> u64 {
    detect_available_disk_measured(target_dir).0
}

/// Pre-flight RAM and disk-space readiness report for a local bundled model
/// (`LFM3-1.7B-GSQ` 64k/128k/256k, `FunctionGemma 270M` 32k, `Bonsai 27B`, or
/// `Inkling-2-Mini`), including whether host RAM and disk were genuinely measured.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct ModelResourceReadiness {
    pub model_id: &'static str,
    pub file_name: &'static str,
    pub context_length: usize,
    pub model_already_downloaded: bool,
    pub required_ram_mb: u64,
    pub available_ram_mb: u64,
    pub ram_measured: bool,
    pub ram_ok: bool,
    pub required_disk_mb: u64,
    pub available_disk_mb: u64,
    pub disk_measured: bool,
    pub disk_simulated: bool,
    pub disk_ok: bool,
    pub recommended_model_id: &'static str,
    pub recommended_context_length: usize,
    pub tips: Vec<String>,
}

impl ModelResourceReadiness {
    /// Whether both RAM and disk checks were measured and passed.
    pub fn is_ready(&self) -> bool {
        self.ram_measured && self.disk_measured && self.ram_ok && self.disk_ok
    }

    /// Concise one-line status summary for `boot --check` and `llm-doctor`.
    pub fn summary_line(&self) -> String {
        let ram_status = if !self.ram_measured {
            "UNMEASURED"
        } else if self.ram_ok {
            "OK"
        } else {
            "LOW"
        };
        let disk_note = if !self.disk_measured {
            if self.model_already_downloaded {
                "cached (free disk unmeasured)".to_string()
            } else {
                format!("unknown / {} MiB req to download", self.required_disk_mb)
            }
        } else if self.model_already_downloaded {
            format!("{} MiB free (cached)", self.available_disk_mb)
        } else {
            format!(
                "{} / {} MiB free to download",
                self.available_disk_mb, self.required_disk_mb
            )
        };
        let disk_status = if !self.disk_measured {
            "UNMEASURED"
        } else if self.disk_ok {
            "OK"
        } else {
            "LOW"
        };
        format!(
            "{} (ctx {}): RAM {} / {} MiB req [{}], Disk {} [{}] — optimal for host: {} (ctx {})",
            self.model_id,
            self.context_length,
            self.available_ram_mb,
            self.required_ram_mb,
            ram_status,
            disk_note,
            disk_status,
            self.recommended_model_id,
            self.recommended_context_length,
        )
    }
}

/// Measured combined RSS / VRAM required for `spec` at `ctx_size`:
/// - `boot-assistant` (`functiongemma-270m-it-UD-Q6_K_XL.gguf`): `520 MiB` (measured `476 MiB` at 32k `q8_0` KV + `44 MiB` `selfware`)
/// - `lfm3-1.7b-gsq-1gb` (`LFM3-1.7B-GSQ-1GB-IQ4_XS_RCO.gguf`):
///   - `<= 64k` (`65536`, `q8_0` KV): `1,580 MiB` (measured `1,530 + 46 = 1,576 MiB`)
///   - `<= 128k` (`131072`, `q8_0` KV): `1,980 MiB` (measured `1,927 + 46 = 1,973 MiB`)
///   - `> 128k` (`262144`, `q4_0` KV): `2,040 MiB` (measured `1,984 + 46 = 2,030 MiB`)
/// - `lfm3-1.7b-gsq-slq` (`LFM3-1.7B-GSQ-Q6_K_SLQ.gguf`):
///   - `<= 64k`: `2,150 MiB`, `<= 128k`: `2,550 MiB`, `> 128k`: `2,610 MiB`
/// - `ternary-bonsai-2.5-27b-ptq1` (`Ternary-Bonsai-2.5-27B-PTQ1_0.gguf`, 5.58 GiB weights + 0.15 GiB GDN state + KV + ~0.6 GiB buf, `-np 1`):
///   - `<= 16k` (F16 KV): `7,450 MiB`, `<= 32k` (`q8_0` KV): `7,600 MiB`, `> 32k` (`q4_0` KV): `7,700 MiB` (all `< 8 GiB`)
/// - `inkling-2-mini-gsq-rco-q2k-xl` (`Inkling-2-Mini-GSQ-RCO-Q2_K_XL.gguf`, 9.12 GiB weights + bounded SWA `LLAMA_ARG_SWA_FULL=0` KV + ~0.8 GiB buf, `-np 1`):
///   - `<= 32k` (`q8_0` KV): `10,900 MiB`, `<= 64k` (`q8_0` KV): `11,450 MiB`, `> 64k` (`q4_0` KV): `11,600 MiB` (`12+ GiB` VRAM / `16+ GiB` unified RAM)
pub fn required_ram_mb_for_spec(spec: &BootModelSpec, ctx_size: usize) -> u64 {
    match spec.id {
        "boot-assistant" => 520,
        "lfm3-1.7b-gsq-slq" => {
            if ctx_size > LFM3_CTX_128K {
                2610
            } else if ctx_size > LFM3_CTX_64K {
                2550
            } else {
                2150
            }
        }
        LFM3_LOOPED_MODEL_ID => {
            if ctx_size > LFM3_CTX_64K {
                2750
            } else if ctx_size > 32_768 {
                2350
            } else {
                2050
            }
        }
        BONSAI_27B_MODEL_ID => {
            if ctx_size > BONSAI_CTX_32K {
                7700
            } else if ctx_size > BONSAI_CTX_16K {
                7600
            } else {
                7450
            }
        }
        INKLING_2_MINI_MODEL_ID => {
            if ctx_size > INKLING_CTX_64K {
                11_600
            } else if ctx_size > INKLING_CTX_32K {
                11_450
            } else {
                10_900
            }
        }
        _ => {
            if ctx_size > LFM3_CTX_128K {
                2040
            } else if ctx_size > LFM3_CTX_64K {
                1980
            } else {
                1580
            }
        }
    }
}

/// Pure, deterministic evaluation of RAM + disk readiness and optimization tips.
/// Treats `available_ram_mb == 0` or `available_disk_mb == 0` as unmeasured/insufficient
/// rather than silently reporting `FITS` (`AGENTS.md` Rule 3).
pub fn evaluate_model_resource_readiness(
    spec: &BootModelSpec,
    ctx_size: usize,
    model_already_downloaded: bool,
    available_ram_mb: u64,
    available_disk_mb: u64,
) -> ModelResourceReadiness {
    evaluate_model_resource_readiness_with_measurement(
        spec,
        ctx_size,
        model_already_downloaded,
        available_ram_mb,
        available_ram_mb > 0,
        available_disk_mb,
        available_disk_mb > 0,
    )
}

/// Pure check enforcing [`GUIDE_MIN_FREE_DISK_RESERVE_MB`] (`4,096 MiB`)
/// post-download free disk reserve for uncached GGUF downloads and `64 MiB`
/// scratch disk for already-cached GGUF files (always failing closed when
/// `disk_measured` is false).
pub fn check_download_disk_reserve_with_measurement(
    spec: &BootModelSpec,
    cached_on_disk: bool,
    avail_disk_mb: u64,
    disk_measured: bool,
) -> Result<()> {
    let model_mb = spec.size_bytes.div_ceil(1024 * 1024);
    if !disk_measured {
        bail!(
            "Disk space guard: cannot verify disk reserve for `{}` ({} MiB) because free disk space is unmeasured (requires {} MiB free reserve).",
            spec.id,
            model_mb,
            if cached_on_disk {
                64
            } else {
                GUIDE_MIN_FREE_DISK_RESERVE_MB
            }
        );
    }
    if cached_on_disk {
        if avail_disk_mb < 64 {
            bail!(
                "Disk space guard: cached model `{}` requires at least 64 MiB free scratch disk space (available {} MiB).",
                spec.id,
                avail_disk_mb
            );
        }
        return Ok(());
    }
    let required_free_mb = model_mb.saturating_add(GUIDE_MIN_FREE_DISK_RESERVE_MB);
    if avail_disk_mb < required_free_mb {
        bail!(
            "Disk space guard: downloading `{}` ({} MiB) requires keeping at least {} MiB ({:.1} GiB) free reserve (need {} MiB total free, available {} MiB). Run `selfware guide --clean unused` first.",
            spec.id,
            model_mb,
            GUIDE_MIN_FREE_DISK_RESERVE_MB,
            GUIDE_MIN_FREE_DISK_RESERVE_MB as f64 / 1024.0,
            required_free_mb,
            avail_disk_mb
        );
    }
    Ok(())
}

pub(crate) fn validate_download_disk_preflight(
    spec: &BootModelSpec,
    dir: &Path,
    readiness: &ModelResourceReadiness,
) -> Result<()> {
    if !readiness.disk_measured && !readiness.disk_simulated {
        bail!(
            "cannot download {} into {}: free disk space is unmeasured (need at least {} MiB verified free space) — verify mount accessibility or set SELFWARE_BOOT_MODEL to an existing GGUF path",
            spec.file_name,
            dir.display(),
            readiness.required_disk_mb
        );
    }
    if !readiness.disk_ok {
        bail!(
            "insufficient disk space in {} to download {} (need {} MiB including temporary buffer, available {} MiB) — free disk space or set SELFWARE_BOOT_MODEL to an existing GGUF path",
            dir.display(),
            spec.file_name,
            readiness.required_disk_mb,
            readiness.available_disk_mb
        );
    }
    if spec.id != SHIPPED_BOOT_MODEL_ID {
        check_download_disk_reserve_with_provenance(
            spec.id,
            spec.size_bytes,
            false,
            readiness.available_disk_mb,
            readiness.disk_measured,
            readiness.disk_simulated,
        )?;
    }
    Ok(())
}

/// Enforce [`GUIDE_MIN_FREE_DISK_RESERVE_MB`] for `spec` in `dir` before
/// triggering a download (no-op if the verified GGUF is already cached).
pub fn ensure_download_disk_reserve(spec: &BootModelSpec, dir: &Path) -> Result<()> {
    let dest = dir.join(spec.file_name);
    let cached_on_disk = verify_model_file_spec(&dest, spec).unwrap_or(false);
    let (avail_disk_mb, disk_measured) = detect_available_disk_measured(dir);
    check_download_disk_reserve_with_measurement(spec, cached_on_disk, avail_disk_mb, disk_measured)
}

/// Pure evaluation of RAM + disk readiness with explicit `ram_measured` and
/// `disk_measured` flags so callers can distinguish `0 MiB free on a full disk`
/// from `mount point unmeasured`.
pub fn evaluate_model_resource_readiness_with_measurement(
    spec: &BootModelSpec,
    ctx_size: usize,
    model_already_downloaded: bool,
    available_ram_mb: u64,
    ram_measured: bool,
    available_disk_mb: u64,
    disk_measured: bool,
) -> ModelResourceReadiness {
    let required_ram_mb = required_ram_mb_for_spec(spec, ctx_size);
    let model_mb = spec.size_bytes.div_ceil(1024 * 1024);
    let required_disk_mb = if model_already_downloaded {
        64
    } else {
        model_mb.saturating_add(64)
    };
    let ram_ok = ram_measured && available_ram_mb >= required_ram_mb;
    let disk_ok = disk_measured && available_disk_mb >= required_disk_mb;

    let (recommended_model_id, recommended_context_length) =
        if !ram_measured || available_ram_mb < 520 {
            ("openrouter-free", 1_000_000)
        } else if available_ram_mb < 1580 {
            ("boot-assistant", FUNCTIONGEMMA_CTX_32K)
        } else if available_ram_mb < 1980 {
            ("lfm3-1.7b-gsq-64k", LFM3_CTX_64K)
        } else if available_ram_mb < 2040 {
            ("lfm3-1.7b-gsq-128k", LFM3_CTX_128K)
        } else if available_ram_mb < 8192 {
            ("lfm3-1.7b-gsq-256k", LFM3_CTX_256K)
        } else if available_ram_mb < 12_288 {
            (BONSAI_27B_MODEL_ID, BONSAI_CTX_32K)
        } else {
            (INKLING_2_MINI_MODEL_ID, INKLING_CTX_32K)
        };

    let mut tips = Vec::new();
    if !ram_measured {
        tips.push(
            "Host available RAM could not be measured: verify container/OS memory headroom or use a remote endpoint (`selfware-design` / `openrouter-free`)."
                .to_string(),
        );
    } else if !ram_ok {
        if spec.id == INKLING_2_MINI_MODEL_ID && available_ram_mb >= 7600 {
            tips.push(format!(
                "RAM/VRAM low for {} (need {} MiB, have {} MiB): step down to Tier 3 `ternary-bonsai-2.5-27b-ptq1` (7,600 MiB / ~7.42 GiB at 32k q8_0 KV, <8 GiB tier).",
                spec.id, required_ram_mb, available_ram_mb
            ));
        } else if (spec.id == BONSAI_27B_MODEL_ID || spec.id == INKLING_2_MINI_MODEL_ID)
            && available_ram_mb >= 1580
        {
            tips.push(format!(
                "RAM/VRAM low for {} (need {} MiB, have {} MiB): switch to Tier 2 `lfm3-1.7b-gsq-64k` (1,580 MiB / ~1.54 GiB RSS, <2 GiB tier).",
                spec.id, required_ram_mb, available_ram_mb
            ));
        } else if spec.id.starts_with("lfm3") && ctx_size > LFM3_CTX_64K && available_ram_mb >= 1580
        {
            tips.push(format!(
                "RAM low for {} at {} ctx (need {} MiB, have {} MiB): lower `context_length = 65536` (recipe card `local-lfm3-64k`) to cut required RSS to 1,580 MiB.",
                spec.id, ctx_size, required_ram_mb, available_ram_mb
            ));
        } else if available_ram_mb >= 520 {
            tips.push(format!(
                "RAM low for {} (need {} MiB, have {} MiB): switch to base `boot-assistant` (`functiongemma-270m-it-UD-Q6_K_XL.gguf`, recipe card `local-bundled`) which requires 520 MiB combined RSS (~476 MiB server) and 273 MiB disk with a 32k context window.",
                spec.id, required_ram_mb, available_ram_mb
            ));
        } else {
            tips.push(format!(
                "Host available RAM ({} MiB) is below 520 MiB: use a zero-local-RAM remote endpoint card (`selfware-design` or `openrouter-free`) via `selfware boot`.",
                available_ram_mb
            ));
        }
    }
    if !disk_measured {
        if model_already_downloaded {
            tips.push(format!(
                "Disk space unmeasured for cached `{}` (need {} MiB runtime scratch floor; mount point returned 0 / unknown): verify mount free space.",
                spec.file_name, required_disk_mb
            ));
        } else {
            tips.push(format!(
                "Disk space unmeasured for `{}` (need {} MiB; mount point returned 0 / unknown): verify free space or set `SELFWARE_BOOT_MODEL` to an existing GGUF path.",
                spec.file_name, required_disk_mb
            ));
        }
    } else if !disk_ok {
        tips.push(format!(
            "Disk space low (need {} MiB to store `{}`, have {} MiB): free disk space, use `boot-assistant` (`functiongemma-270m-it`, 273 MiB), or point `SELFWARE_BOOT_MODEL` to an external volume.",
            required_disk_mb, spec.file_name, available_disk_mb
        ));
    }
    if ram_ok && disk_ok {
        if spec.id == "boot-assistant" && available_ram_mb >= 1580 {
            tips.push(format!(
                "Optimal tip: Your host has {} MiB available RAM — you can run `lfm3-1.7b-gsq-64k` (1,580 MiB req) or `{}` (ctx {}) for higher multi-turn coding quality.",
                available_ram_mb, recommended_model_id, recommended_context_length
            ));
        } else if spec.id.starts_with("lfm3")
            && ctx_size == LFM3_CTX_64K
            && available_ram_mb >= 2040
        {
            tips.push(format!(
                "Optimal tip: 64k context (`q8_0` KV, 1,580 MiB req) gives the fastest prefill/decode; your {} MiB free RAM also supports `local-lfm3-128k` (1,980 MiB), `local-lfm3-256k` (2,040 MiB), or `{}`.",
                available_ram_mb, recommended_model_id
            ));
        } else if spec.id.starts_with("lfm3") && ctx_size >= LFM3_CTX_256K {
            tips.push(
                "Optimal tip: 256k context uses `q4_0` KV cache (2,040 MiB / ~1.99 GiB req) to fit in <2 GiB RAM; switch to `local-lfm3-64k` (`q8_0` KV, 1,580 MiB req) if you want faster token/s speed and lower memory.".to_string(),
            );
        } else if spec.id == BONSAI_27B_MODEL_ID {
            tips.push(
                "Tier 3 (<8 GiB): Ternary-Bonsai-2.5-27B PTQ1_0 uses `-np 1 -fa on --min-p 0` with PrismML llama.cpp (type ID 143) to stay within 7,450–7,700 MiB (<8 GiB VRAM/RSS) across 16k–64k ctx.".to_string(),
            );
        } else if spec.id == INKLING_2_MINI_MODEL_ID {
            tips.push(
                "Tier 4 (Largest Cohort): Inkling-2-Mini GSQ-RCO Q2_K_XL enforces bounded SWA (`LLAMA_ARG_SWA_FULL=0`, `-np 1`) to fit within 10,900–11,600 MiB (12+ GiB VRAM / 16+ GiB unified RAM).".to_string(),
            );
        }
    }

    ModelResourceReadiness {
        model_id: spec.id,
        file_name: spec.file_name,
        context_length: ctx_size,
        model_already_downloaded,
        required_ram_mb,
        available_ram_mb,
        ram_measured,
        ram_ok,
        required_disk_mb,
        available_disk_mb,
        disk_measured,
        disk_simulated: false,
        disk_ok,
        recommended_model_id,
        recommended_context_length,
        tips,
    }
}

/// Inspect live host RAM (including any already-resident `llama-server` RSS) and
/// free disk space in `dir` to verify whether `model_id` at `ctx_size` can run
/// safely on this machine.
pub fn check_model_resource_readiness(
    model_id: Option<&str>,
    ctx_size: Option<usize>,
    dir: &Path,
) -> ModelResourceReadiness {
    let spec = model_id
        .and_then(find_boot_model_spec)
        .unwrap_or_else(shipped_boot_model_spec);
    let effective_ctx = resolve_boot_model_context(model_id.or(Some(spec.id)), ctx_size);
    let model_path = dir.join(spec.file_name);
    let model_already_downloaded = verify_catalog_model_file_cached(&model_path, spec)
        || bundled_model_candidates(
            std::env::current_exe()
                .ok()
                .and_then(|p| p.parent().map(Path::to_path_buf))
                .as_deref(),
            std::env::var("SELFWARE_BOOT_MODEL").ok().as_deref(),
        )
        .into_iter()
        .any(|p| verify_catalog_model_file_cached(&p, spec));

    let mem = measure_memory_snapshot();
    // If our own llama-server child is already holding the model in RAM, credit its
    // current RSS back to available RAM so a running server isn't double-charged.
    let effective_avail_ram_mb = mem
        .system_available_mb
        .saturating_add(mem.llama_server_rss_mb.unwrap_or(0));
    let (avail_disk_mb, disk_measured) = detect_available_disk_measured(dir);

    evaluate_model_resource_readiness_with_measurement(
        spec,
        effective_ctx,
        model_already_downloaded,
        effective_avail_ram_mb,
        mem.measured,
        avail_disk_mb,
        disk_measured,
    )
}

/// Measured resident-set memory (RSS) snapshot for `selfware`, the active
/// local `llama-server` child (if running), and the host machine.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct BootMemorySnapshot {
    /// Resident memory (RSS) of the current `selfware` process in MiB.
    pub selfware_rss_mb: u64,
    /// OS PID of the background `llama-server` child, if one is running.
    pub llama_server_pid: Option<u32>,
    /// Resident memory (RSS) of the background `llama-server` child in MiB, if running.
    pub llama_server_rss_mb: Option<u64>,
    /// Active context window (`-c`) of the background `llama-server`, if running.
    pub llama_server_ctx: Option<usize>,
    /// Combined RSS (`selfware_rss_mb + llama_server_rss_mb.unwrap_or(0)`) in MiB.
    pub combined_rss_mb: u64,
    /// Available host/cgroup RAM in MiB.
    pub system_available_mb: u64,
    /// Total host/cgroup RAM in MiB.
    pub system_total_mb: u64,
    /// Whether host/cgroup memory figures were genuinely measured (`false` if OS query returned 0).
    pub measured: bool,
}

impl BootMemorySnapshot {
    /// Human-readable one-line summary of the measured memory footprint.
    pub fn summary_line(&self) -> String {
        let host_note = if self.measured {
            format!(
                "host avail: {} / {} MiB",
                self.system_available_mb, self.system_total_mb
            )
        } else {
            "host avail: unmeasured".to_string()
        };
        match (
            self.llama_server_rss_mb,
            self.llama_server_pid,
            self.llama_server_ctx,
        ) {
            (Some(srv_mb), Some(pid), Some(ctx)) => format!(
                "selfware {} MiB + llama-server {} MiB (PID {}, ctx {}) = {} MiB RSS ({})",
                self.selfware_rss_mb, srv_mb, pid, ctx, self.combined_rss_mb, host_note
            ),
            _ => format!(
                "selfware {} MiB RSS (no local llama-server child; {})",
                self.selfware_rss_mb, host_note
            ),
        }
    }
}

/// Measure the live resident memory (RSS) of `selfware`, its background
/// `llama-server` child (if active), and the host/cgroup available & total RAM.
/// Refreshes only the two specific PIDs (`selfware` and `llama-server`) so
/// measurement completes in `< 1 ms`.
pub fn measure_memory_snapshot() -> BootMemorySnapshot {
    use sysinfo::{
        MemoryRefreshKind, Pid, ProcessRefreshKind, ProcessesToUpdate, RefreshKind, System,
    };

    let mut sys = System::new_with_specifics(
        RefreshKind::nothing().with_memory(MemoryRefreshKind::everything()),
    );
    sys.refresh_memory();
    let (system_available_mb, system_total_mb, measured) = query_effective_memory_mb(&sys);

    let self_pid = sysinfo::get_current_pid().ok();
    let child_info = background_server_slot()
        .lock()
        .ok()
        .and_then(|slot| slot.as_ref().map(|g| (g.child.id(), g.ctx_size)));

    let mut pids_to_refresh = Vec::with_capacity(2);
    if let Some(pid) = self_pid {
        pids_to_refresh.push(pid);
    }
    if let Some((cid, _)) = child_info {
        pids_to_refresh.push(Pid::from_u32(cid));
    }
    if !pids_to_refresh.is_empty() {
        sys.refresh_processes_specifics(
            ProcessesToUpdate::Some(&pids_to_refresh),
            true,
            ProcessRefreshKind::nothing().with_memory(),
        );
    }

    let selfware_rss_mb = self_pid
        .and_then(|pid| sys.process(pid))
        .map(|p| p.memory() / (1024 * 1024))
        .unwrap_or(0);

    let (llama_server_pid, llama_server_rss_mb, llama_server_ctx) =
        if let Some((cid, ctx)) = child_info {
            let rss_mb = sys
                .process(Pid::from_u32(cid))
                .map(|p| p.memory() / (1024 * 1024));
            (Some(cid), rss_mb, Some(ctx))
        } else {
            (None, None, None)
        };

    let combined_rss_mb = selfware_rss_mb + llama_server_rss_mb.unwrap_or(0);

    BootMemorySnapshot {
        selfware_rss_mb,
        llama_server_pid,
        llama_server_rss_mb,
        llama_server_ctx,
        combined_rss_mb,
        system_available_mb,
        system_total_mb,
        measured,
    }
}

/// argv for the boot-assistant server (without the binary path). CPU-safe
/// 2GB-RAM-friendly defaults: no `-ngl` (works on machines without a GPU),
/// 8k context with `q8_0` quantized KV cache (`-ctk q8_0 -ctv q8_0`) and
/// bounded micro-batch (`-b 256 -ub 128`) so total RSS stays under 2 GB.
pub fn build_server_args(model: &Path, port: u16) -> Vec<String> {
    build_server_args_with_alias(model, SERVER_ALIAS, port)
}

/// argv for `llama-server` with an explicit model alias (e.g. `lfm3-1.7b-gsq-1gb`,
/// `lfm3-1.7b-gsq-slq`, or `boot-assistant`).
pub fn build_server_args_with_alias(model: &Path, alias: &str, port: u16) -> Vec<String> {
    build_server_args_with_context(model, alias, port, 8192)
}

/// argv for `llama-server` with an explicit model alias and context window
/// (`8192`, `65536` / 64k, `131072` / 128k, or `262144` / 256k):
/// - `-np 1 --no-repack` avoids allocating 4 parallel slots or a duplicate
///   614 MiB `CPU_REPACK` tensor buffer, keeping RSS low across macOS, Linux,
///   and Windows.
/// - Context windows `<= 131072` (up to 128k) use `q8_0` KV-cache quantization
///   (`-ctk q8_0 -ctv q8_0`, measured 1.49 GiB RSS at 64k and 1.89 GiB RSS at 128k).
/// - Context windows `> 131072` (e.g. 256k = `262144`) use `q4_0` KV-cache
///   quantization (`-ctk q4_0 -ctv q4_0`, measured 1.95 GiB RSS at 256k) so
///   even a full 256k context window fits inside a 2 GiB RAM budget.
pub fn build_server_args_with_context(
    model: &Path,
    alias: &str,
    port: u16,
    ctx_size: usize,
) -> Vec<String> {
    let kv_type = if ctx_size > LFM3_CTX_128K {
        "q4_0"
    } else {
        "q8_0"
    };
    vec![
        "-m".into(),
        model.to_string_lossy().into_owned(),
        "--alias".into(),
        alias.into(),
        "--host".into(),
        "127.0.0.1".into(),
        "--port".into(),
        port.to_string(),
        "-np".into(),
        "1".into(),
        "--no-repack".into(),
        "-fa".into(),
        "on".into(),
        "-c".into(),
        ctx_size.to_string(),
        "-ctk".into(),
        kv_type.into(),
        "-ctv".into(),
        kv_type.into(),
        "-b".into(),
        "256".into(),
        "-ub".into(),
        "128".into(),
        "--jinja".into(),
        "--reasoning".into(),
        "off".into(),
        "--reasoning-budget".into(),
        "0".into(),
    ]
}

/// Default port range (`8787..=8797`) for the local bundled `llama-server`.
/// If port `8787` is occupied by an unrelated local service (e.g. a dev web
/// server), `selfware` transparently falls back to the next available loopback
/// port in this range.
pub const BOOT_PORT_RANGE: std::ops::RangeInclusive<u16> = 8787..=8797;

/// Whether `endpoint` targets the local bundled boot-assistant server port range (`8787..=8797`).
pub fn is_boot_server_endpoint(endpoint: &str) -> bool {
    let trimmed = endpoint.trim().trim_end_matches('/');
    let without_v1 = trimmed.strip_suffix("/v1").unwrap_or(trimmed);
    let Some(port_str) = without_v1
        .strip_prefix("http://127.0.0.1:")
        .or_else(|| without_v1.strip_prefix("http://localhost:"))
    else {
        return false;
    };
    port_str
        .parse::<u16>()
        .is_ok_and(|port| BOOT_PORT_RANGE.contains(&port))
}

/// Verify that a `/health` response body actually came from a real neural
/// `llama-server` (`{"status":"ok"}`) rather than an unrelated HTTP server
/// (e.g. a local SPA returning `200 OK` with `<!doctype html>`) or the
/// non-neural `StubHarness` (`"is_stub": true` / `"neural_inference": false`).
pub fn is_llama_health_json(body: &str) -> bool {
    let Ok(v) = serde_json::from_str::<serde_json::Value>(body) else {
        return false;
    };
    if is_stub_json_value(&v) {
        return false;
    }
    v.get("status")
        .and_then(|s| s.as_str())
        .is_some_and(|s| s.eq_ignore_ascii_case("ok"))
}

/// Verify that a `/health` response body came from the non-neural `StubHarness`
/// (`"status": "ok"` AND `"is_stub": true` or `"neural_inference": false`).
pub fn is_stub_health_json(body: &str) -> bool {
    let Ok(v) = serde_json::from_str::<serde_json::Value>(body) else {
        return false;
    };
    v.get("status")
        .and_then(|s| s.as_str())
        .is_some_and(|s| s.eq_ignore_ascii_case("ok"))
        && is_stub_json_value(&v)
}

/// Return `true` when a `/health` or `/v1/models` JSON payload advertises
/// `"is_stub": true` or `"neural_inference": false` (either top-level or inside
/// a `data` model entry).
pub fn is_stub_json_value(v: &serde_json::Value) -> bool {
    if v.get("is_stub").and_then(|b| b.as_bool()) == Some(true)
        || v.get("neural_inference").and_then(|b| b.as_bool()) == Some(false)
    {
        return true;
    }
    v.get("data").and_then(|d| d.as_array()).is_some_and(|arr| {
        arr.iter().any(|item| {
            item.get("is_stub").and_then(|b| b.as_bool()) == Some(true)
                || item.get("neural_inference").and_then(|b| b.as_bool()) == Some(false)
        })
    })
}

/// Find the first port in [`BOOT_PORT_RANGE`] (`8787..=8797`) that can be bound
/// on `127.0.0.1`.
pub fn find_available_boot_port() -> Option<u16> {
    BOOT_PORT_RANGE
        .into_iter()
        .find(|&port| std::net::TcpListener::bind(("127.0.0.1", port)).is_ok())
}

/// Return `true` when a `/health` JSON object carries llama-server slot
/// telemetry (`slots_idle` / `slots_processing`) or pure-Rust native-engine
/// telemetry (`engine == "selfware-rust-native"`, `neural_inference == true`,
/// and non-empty `model`) beyond a generic `{"status":"ok"}`.
pub(crate) fn has_llama_health_proof(v: &serde_json::Value) -> bool {
    if is_stub_json_value(v) {
        return false;
    }
    let has_slots = v.get("slots_idle").and_then(|n| n.as_u64()).is_some()
        || v.get("slots_processing").and_then(|n| n.as_u64()).is_some();
    has_slots || is_native_engine_health(v)
}

pub(crate) fn is_native_engine_health(v: &serde_json::Value) -> bool {
    !is_stub_json_value(v)
        && v.get("engine").and_then(|s| s.as_str()).is_some_and(|s| {
            s.eq_ignore_ascii_case(crate::engine::native_server::NATIVE_ENGINE_LABEL)
        })
        && v.get("neural_inference").and_then(|b| b.as_bool()) == Some(true)
        && v.get("model")
            .and_then(|s| s.as_str())
            .is_some_and(|s| !s.trim().is_empty())
}

/// Return `true` when a single `/v1/models` `data` entry carries genuine
/// Return `true` when a single `/v1/models` `data` entry carries genuine
/// `llama-server` or `selfware-rust-native` engine ownership (`owned_by`)
/// rather than a bare or meta-only placeholder catalog item.
pub(crate) fn has_llama_model_entry_proof(item: &serde_json::Value) -> bool {
    if is_stub_json_value(item) {
        return false;
    }
    item.get("owned_by")
        .and_then(|s| s.as_str())
        .map(str::trim)
        .is_some_and(|owner| {
            owner.eq_ignore_ascii_case("llamacpp")
                || owner.eq_ignore_ascii_case("llama.cpp")
                || owner.eq_ignore_ascii_case(crate::engine::native_server::NATIVE_ENGINE_LABEL)
        })
}

fn model_id_matches_boot_expectation(
    candidate: &str,
    expected_model: Option<&str>,
    is_native_engine: bool,
) -> bool {
    let candidate = candidate.trim();
    if candidate.is_empty() {
        return false;
    }
    if let Some(expected) = expected_model.map(str::trim).filter(|s| !s.is_empty()) {
        if candidate.eq_ignore_ascii_case(expected) {
            return true;
        }
        return match (
            find_boot_model_spec(candidate),
            find_boot_model_spec(expected),
        ) {
            (Some(a), Some(b)) => a.id == b.id,
            _ => false,
        };
    }
    if is_native_engine {
        return true;
    }
    find_boot_model_spec(candidate).is_some()
}

async fn verify_boot_server_ready(
    client: &reqwest::Client,
    port: u16,
    expected_model: Option<&str>,
) -> bool {
    let health = format!("http://127.0.0.1:{}/health", port);
    let Ok(resp) = client.get(&health).send().await else {
        return false;
    };
    if !resp.status().is_success() {
        return false;
    }
    let Ok(body) = resp.text().await else {
        return false;
    };
    if !is_llama_health_json(&body) {
        return false;
    }
    let Ok(health_val) = serde_json::from_str::<serde_json::Value>(&body) else {
        return false;
    };

    let mut health_engine_proof = has_llama_health_proof(&health_val);
    let is_native_engine = is_native_engine_health(&health_val);
    let mut health_model = health_val
        .get("model")
        .and_then(|s| s.as_str())
        .map(str::trim)
        .filter(|s| !s.is_empty())
        .map(String::from);

    let models_url = format!("http://127.0.0.1:{}/v1/models", port);
    let Ok(models_resp) = client.get(&models_url).send().await else {
        return false;
    };
    if !models_resp.status().is_success() {
        return false;
    };
    let Ok(models_val) = models_resp.json::<serde_json::Value>().await else {
        return false;
    };
    if is_stub_json_value(&models_val) {
        return false;
    }
    let Some(arr) = models_val.get("data").and_then(|d| d.as_array()) else {
        return false;
    };
    let entries: Vec<(&str, bool)> = arr
        .iter()
        .filter(|item| !is_stub_json_value(item))
        .filter_map(|item| {
            let id = item
                .get("id")
                .and_then(|s| s.as_str())
                .map(str::trim)
                .filter(|s| !s.is_empty())?;
            Some((id, has_llama_model_entry_proof(item)))
        })
        .collect();

    if entries.is_empty() {
        return false;
    }

    if !health_engine_proof
        && !is_native_engine
        && entries.iter().any(|&(_, entry_proof)| entry_proof)
    {
        let props_url = format!("http://127.0.0.1:{}/props", port);
        if let Some(props_id) = query_llama_server_props_identity(client, &props_url, None).await {
            let agrees_with_health = match health_model.as_deref() {
                Some(hm) => {
                    hm.eq_ignore_ascii_case(&props_id.model)
                        || model_id_matches_boot_expectation(&props_id.model, Some(hm), false)
                }
                None => {
                    health_model = Some(props_id.model.clone());
                    true
                }
            };
            if agrees_with_health {
                health_engine_proof = true;
            }
        }
    }

    // Both `/health` and `/v1/models` must succeed: `/health` (or verified
    // upstream `llama-server` `/props` telemetry carrying `total_slots > 0`)
    // must supply BOTH engine proof (`slots_*`, native `selfware-rust-native` +
    // `neural_inference: true`, or verified `/props` with `total_slots > 0`) AND
    // a non-empty model identity agreeing with the accepted `/v1/models` row
    // (`owned_by` or an arbitrary `build_info` string alone is never sufficient).
    if !health_engine_proof {
        return false;
    }
    let Some(ref hm) = health_model else {
        return false;
    };
    entries.iter().any(|&(id, _entry_proof)| {
        model_id_matches_boot_expectation(id, expected_model, is_native_engine)
            && (hm.eq_ignore_ascii_case(id)
                || model_id_matches_boot_expectation(hm, Some(id), is_native_engine))
    })
}

#[derive(Debug, Clone, PartialEq, Eq)]
pub(crate) struct LlamaPropsIdentity {
    pub model: String,
    pub n_ctx: usize,
}

/// Extract verified upstream `llama-server` model identity and active `n_ctx`
/// from a `/props` JSON payload (`n_ctx > 0`, numeric `total_slots > 0` proof,
/// and `model_alias`, `model`, `model_path`, or
/// `default_generation_settings.model` / `model_path`).
pub(crate) fn extract_llama_props_identity(json: &serde_json::Value) -> Option<LlamaPropsIdentity> {
    let n_ctx = extract_llama_props_n_ctx(json)?;
    let has_llama_props_proof = json
        .get("total_slots")
        .and_then(|v| v.as_u64())
        .is_some_and(|slots| slots > 0);
    if !has_llama_props_proof {
        return None;
    }
    let direct = [
        json.get("model_alias").and_then(|v| v.as_str()),
        json.get("model").and_then(|v| v.as_str()),
        json.get("default_generation_settings")
            .and_then(|s| s.get("model"))
            .and_then(|v| v.as_str()),
    ]
    .into_iter()
    .flatten()
    .map(str::trim)
    .find(|s| !s.is_empty())
    .map(String::from);
    let from_path = [
        json.get("model_path").and_then(|v| v.as_str()),
        json.get("default_generation_settings")
            .and_then(|s| s.get("model_path"))
            .and_then(|v| v.as_str()),
    ]
    .into_iter()
    .flatten()
    .map(str::trim)
    .filter(|s| !s.is_empty())
    .find_map(|p| {
        std::path::Path::new(p)
            .file_name()
            .and_then(|f| f.to_str())
            .map(str::trim)
            .filter(|s| !s.is_empty())
            .map(String::from)
    });
    let model = direct.or(from_path)?;
    Some(LlamaPropsIdentity { model, n_ctx })
}

pub(crate) async fn query_llama_server_props_identity(
    client: &reqwest::Client,
    props_url: &str,
    timeout: Option<Duration>,
) -> Option<LlamaPropsIdentity> {
    let mut req = client.get(props_url);
    if let Some(t) = timeout {
        req = req.timeout(t);
    }
    let resp = req.send().await.ok()?;
    if !resp.status().is_success() {
        return None;
    }
    let json = resp.json::<serde_json::Value>().await.ok()?;
    extract_llama_props_identity(&json)
}

/// Extract the active `llama-server` context window (`n_ctx`) from a `/props`
/// JSON response (`default_generation_settings.n_ctx` or top-level `n_ctx`),
/// ignoring non-neural stub payloads.
pub(crate) fn extract_llama_props_n_ctx(json: &serde_json::Value) -> Option<usize> {
    if is_stub_json_value(json) {
        return None;
    }
    json.get("default_generation_settings")
        .and_then(|s| s.get("n_ctx"))
        .or_else(|| json.get("n_ctx"))
        .and_then(|v| v.as_u64())
        .and_then(|v| usize::try_from(v).ok())
        .filter(|&v| v > 0)
}

/// Build `{scheme}://{host_port}/props` preserving the exact scheme, host
/// (`127.0.0.1`, `localhost`, `[::1]`, etc.), and port of `base_url`.
pub(crate) fn derive_llama_server_props_url(base_url: &str) -> Option<String> {
    let mut url = url::Url::parse(base_url.trim()).ok()?;
    if !matches!(url.scheme(), "http" | "https")
        || url.host_str().is_none()
        || !url.username().is_empty()
        || url.password().is_some()
    {
        return None;
    }
    url.set_query(None);
    url.set_fragment(None);
    url.set_path("/props");
    Some(url.to_string())
}

/// Query `{scheme}://{host_port}/props` on the exact probed endpoint for the
/// live `n_ctx` window allocated by `llama-server` (`AGENTS.md` Rule 4).
pub(crate) async fn query_llama_server_props_n_ctx_for_endpoint(
    client: &reqwest::Client,
    base_url: &str,
) -> Option<usize> {
    let url = derive_llama_server_props_url(base_url)?;
    let resp = client.get(&url).send().await.ok()?;
    if !resp.status().is_success() {
        return None;
    }
    let json = resp.json::<serde_json::Value>().await.ok()?;
    extract_llama_props_n_ctx(&json)
}

/// Query `http://127.0.0.1:<port>/props` for the live `n_ctx` window allocated
/// by `llama-server` (`AGENTS.md` Rule 4: record measured active `-c` window
/// rather than assuming the requested argument).
pub(crate) async fn query_llama_server_props_n_ctx(
    client: &reqwest::Client,
    port: u16,
) -> Option<usize> {
    query_llama_server_props_n_ctx_for_endpoint(client, &format!("http://127.0.0.1:{port}")).await
}

pub(crate) async fn is_boot_server_healthy_for_model(
    port: u16,
    expected_model: Option<&str>,
) -> bool {
    let Ok(client) = reqwest::Client::builder()
        .no_proxy()
        .redirect(reqwest::redirect::Policy::none())
        .timeout(Duration::from_millis(500))
        .build()
    else {
        return false;
    };
    verify_boot_server_ready(&client, port, expected_model).await
}

pub(crate) async fn find_healthy_boot_server_port(expected_model: Option<&str>) -> Option<u16> {
    let Ok(client) = reqwest::Client::builder()
        .no_proxy()
        .redirect(reqwest::redirect::Policy::none())
        .timeout(Duration::from_millis(350))
        .build()
    else {
        return None;
    };
    let ports: Vec<u16> = BOOT_PORT_RANGE.collect();
    let probes = ports.iter().copied().map(|port| {
        let client = client.clone();
        async move {
            if verify_boot_server_ready(&client, port, expected_model).await {
                Some(port)
            } else {
                None
            }
        }
    });
    futures::future::join_all(probes)
        .await
        .into_iter()
        .flatten()
        .next()
}

/// Fast health probe against a running local neural `llama-server` or
/// in-process pure-Rust engine. Rejects both `StubHarness` and unrelated HTTP
/// services that return a bare `{"status":"ok"}` without llama/native engine
/// telemetry and a verified loaded boot model.
pub async fn is_boot_server_healthy(port: u16) -> bool {
    is_boot_server_healthy_for_model(port, None).await
}

/// Fast health probe specifically for the in-process non-neural `StubHarness`
/// listener. Never treats a neural `llama-server` or HTML SPA as the stub.
pub async fn is_stub_server_healthy(port: u16) -> bool {
    let Ok(client) = reqwest::Client::builder()
        .no_proxy()
        .redirect(reqwest::redirect::Policy::none())
        .timeout(Duration::from_millis(500))
        .build()
    else {
        return false;
    };
    let health = format!("http://127.0.0.1:{}/health", port);
    let Ok(resp) = client.get(&health).send().await else {
        return false;
    };
    if !resp.status().is_success() {
        return false;
    }
    resp.text()
        .await
        .map(|body| is_stub_health_json(&body))
        .unwrap_or(false)
}

struct NativeBootServerGuard {
    handle: crate::engine::NativeServerHandle,
    alias: String,
    ctx_size: usize,
    model_path: PathBuf,
}

#[derive(Debug, Clone, Default, PartialEq)]
pub struct BootServerRuntimeSnapshot {
    pub kind: Option<crate::engine::EngineKind>,
    pub model_id: Option<String>,
    pub ctx_size: Option<usize>,
    pub port: Option<u16>,
    pub endpoint_v1: Option<String>,
    pub model_path: Option<PathBuf>,
}

/// Capture the currently active process-managed local boot server state so
/// failed upgrades or guide transitions can cleanly restore it.
pub fn snapshot_active_boot_server() -> BootServerRuntimeSnapshot {
    let kind = active_boot_server_kind();
    if let Ok(slot) = background_native_server_slot().lock() {
        if let Some(ref g) = *slot {
            let port = g.handle.port();
            return BootServerRuntimeSnapshot {
                kind: kind.or(Some(crate::engine::EngineKind::InProcessRust)),
                model_id: Some(g.alias.clone()),
                ctx_size: Some(g.ctx_size),
                port: Some(port),
                endpoint_v1: Some(g.handle.base_url()),
                model_path: Some(g.model_path.clone()),
            };
        }
    }
    if let Ok(slot) = background_server_slot().lock() {
        if let Some(ref g) = *slot {
            return BootServerRuntimeSnapshot {
                kind: kind.or(Some(crate::engine::EngineKind::ManagedLlamaUpstream)),
                model_id: Some(g.alias.clone()),
                ctx_size: Some(g.ctx_size),
                port: Some(g.port),
                endpoint_v1: Some(g.base_url()),
                model_path: g.model_path.clone(),
            };
        }
    }
    let stub_port = embedded_stub_port();
    if kind == Some(crate::engine::EngineKind::StubHarness) || stub_port != 0 {
        return BootServerRuntimeSnapshot {
            kind: Some(crate::engine::EngineKind::StubHarness),
            model_id: Some(SERVER_ALIAS.to_string()),
            ctx_size: None,
            port: (stub_port != 0).then_some(stub_port),
            endpoint_v1: (stub_port != 0).then(|| format!("http://127.0.0.1:{stub_port}/v1")),
            model_path: None,
        };
    }
    BootServerRuntimeSnapshot {
        kind,
        ..Default::default()
    }
}

/// Restore a previously snapshotted local boot server after shutting down any
/// failed candidate server.
pub async fn restore_boot_server_snapshot(
    snap: &BootServerRuntimeSnapshot,
) -> Result<Option<String>> {
    shutdown_native_boot_server_async().await;
    shutdown_background_boot_server();

    match snap.kind {
        None => Ok(None),
        Some(crate::engine::EngineKind::StubHarness) => {
            let url = ensure_embedded_functiongemma_server().await?;
            Ok(Some(url))
        }
        Some(crate::engine::EngineKind::InProcessRust) => {
            if let Some(ref path) = snap.model_path {
                if path.is_file() {
                    let alias = snap.model_id.as_deref().unwrap_or(SERVER_ALIAS);
                    let ctx = snap
                        .ctx_size
                        .unwrap_or_else(|| resolve_boot_model_context(Some(alias), None));
                    let port = find_available_boot_port().unwrap_or(SERVER_PORT);
                    let url =
                        spawn_native_boot_server_with_provenance(path, alias, port, ctx, false)
                            .await?;
                    return Ok(Some(url));
                }
            }
            if let Some(ref id) = snap.model_id {
                let url = ensure_background_boot_server_for_model_with_context_provenance(
                    Some(id.as_str()),
                    snap.ctx_size,
                    false,
                )
                .await?;
                return Ok(Some(url));
            }
            Ok(None)
        }
        Some(_) => {
            if let Some(ref id) = snap.model_id {
                let url = ensure_background_boot_server_for_model_with_context_provenance(
                    Some(id.as_str()),
                    snap.ctx_size,
                    false,
                )
                .await?;
                return Ok(Some(url));
            }
            Ok(None)
        }
    }
}

static BACKGROUND_BOOT_SERVER: std::sync::OnceLock<std::sync::Mutex<Option<LlamaServerGuard>>> =
    std::sync::OnceLock::new();

static BACKGROUND_NATIVE_SERVER: std::sync::OnceLock<
    std::sync::Mutex<Option<NativeBootServerGuard>>,
> = std::sync::OnceLock::new();

static BACKGROUND_NATIVE_PORT: std::sync::atomic::AtomicU16 = std::sync::atomic::AtomicU16::new(0);

static PENDING_NATIVE_SHUTDOWN_OUTCOME: std::sync::OnceLock<
    std::sync::Mutex<Option<LlamaShutdownOutcome>>,
> = std::sync::OnceLock::new();

static LATCHED_DEGRADED_BOOT_SHUTDOWN: std::sync::OnceLock<
    std::sync::Mutex<Option<LlamaShutdownOutcome>>,
> = std::sync::OnceLock::new();

static EMBEDDED_FUNCTIONGEMMA_PORT: std::sync::atomic::AtomicU16 =
    std::sync::atomic::AtomicU16::new(0);

static EMBEDDED_SERVER_INIT_LOCK: std::sync::OnceLock<tokio::sync::Mutex<()>> =
    std::sync::OnceLock::new();

static EMBEDDED_SERVER_SHUTDOWN: std::sync::OnceLock<
    std::sync::Mutex<Option<tokio::sync::watch::Sender<bool>>>,
> = std::sync::OnceLock::new();

static ACTIVE_BOOT_SERVER_KIND: std::sync::OnceLock<
    std::sync::Mutex<Option<crate::engine::EngineKind>>,
> = std::sync::OnceLock::new();

fn background_native_server_slot() -> &'static std::sync::Mutex<Option<NativeBootServerGuard>> {
    BACKGROUND_NATIVE_SERVER.get_or_init(|| std::sync::Mutex::new(None))
}

/// Return the currently bound port of the in-process pure-Rust neural server
/// (`0` when inactive).
pub fn native_boot_server_port() -> u16 {
    BACKGROUND_NATIVE_PORT.load(std::sync::atomic::Ordering::SeqCst)
}

/// Return the actual effective context window of the active boot server
/// (either in-process pure-Rust `NativeBootServerGuard.ctx_size` or external
/// `LlamaServerGuard.ctx_size` verified via `/props` `n_ctx`), if one is running.
pub fn active_native_boot_server_context() -> Option<usize> {
    if matches!(
        active_boot_server_kind(),
        Some(
            crate::engine::EngineKind::ManagedLlamaUpstream
                | crate::engine::EngineKind::ManagedLlamaPrism
        )
    ) {
        return background_server_slot()
            .lock()
            .ok()
            .and_then(|slot| slot.as_ref().map(|g| g.ctx_size))
            .or_else(|| {
                background_native_server_slot()
                    .lock()
                    .ok()
                    .and_then(|slot| slot.as_ref().map(|g| g.ctx_size))
            });
    }
    background_native_server_slot()
        .lock()
        .ok()
        .and_then(|slot| slot.as_ref().map(|g| g.ctx_size))
        .or_else(|| {
            background_server_slot()
                .lock()
                .ok()
                .and_then(|slot| slot.as_ref().map(|g| g.ctx_size))
        })
}

fn take_native_boot_server() -> Option<NativeBootServerGuard> {
    BACKGROUND_NATIVE_PORT.store(0, std::sync::atomic::Ordering::SeqCst);
    BACKGROUND_NATIVE_SERVER
        .get()
        .and_then(|mutex| mutex.lock().ok().and_then(|mut slot| slot.take()))
}

fn pending_native_shutdown_slot() -> &'static std::sync::Mutex<Option<LlamaShutdownOutcome>> {
    PENDING_NATIVE_SHUTDOWN_OUTCOME.get_or_init(|| std::sync::Mutex::new(None))
}

fn latched_degraded_boot_shutdown_slot() -> &'static std::sync::Mutex<Option<LlamaShutdownOutcome>>
{
    LATCHED_DEGRADED_BOOT_SHUTDOWN.get_or_init(|| std::sync::Mutex::new(None))
}

fn record_degraded_boot_shutdown_outcome(outcome: &LlamaShutdownOutcome) {
    if !outcome.is_degraded_fault_or_leak() {
        return;
    }
    if let Ok(mut slot) = latched_degraded_boot_shutdown_slot().lock() {
        *slot = Some(match slot.take() {
            Some(prev) => prev.aggregate_worst(outcome.clone()),
            None => outcome.clone(),
        });
    }
}

#[cfg(test)]
fn clear_latched_boot_shutdown_outcomes_for_tests() {
    if let Ok(mut slot) = pending_native_shutdown_slot().lock() {
        *slot = None;
    }
    if let Ok(mut slot) = latched_degraded_boot_shutdown_slot().lock() {
        *slot = None;
    }
}

pub(crate) async fn shutdown_native_boot_server_async() -> Option<LlamaShutdownOutcome> {
    let guard = take_native_boot_server()?;
    let native_outcome = guard
        .handle
        .shutdown_with_timeout(LLAMA_SERVER_SHUTDOWN_WAIT_TIMEOUT)
        .await;
    if !native_outcome.is_clean() {
        tracing::warn!(
            alias = %guard.alias,
            ?native_outcome,
            "background native boot server shutdown did not complete cleanly"
        );
    }
    let mapped = LlamaShutdownOutcome::from_native(native_outcome);
    record_degraded_boot_shutdown_outcome(&mapped);
    if !mapped.is_clean() {
        if let Ok(mut slot) = pending_native_shutdown_slot().lock() {
            *slot = Some(match slot.take() {
                Some(prev) => prev.aggregate_worst(mapped.clone()),
                None => mapped.clone(),
            });
        }
    }
    Some(mapped)
}

fn embedded_init_lock() -> &'static tokio::sync::Mutex<()> {
    EMBEDDED_SERVER_INIT_LOCK.get_or_init(|| tokio::sync::Mutex::new(()))
}

fn embedded_shutdown_slot() -> &'static std::sync::Mutex<Option<tokio::sync::watch::Sender<bool>>> {
    EMBEDDED_SERVER_SHUTDOWN.get_or_init(|| std::sync::Mutex::new(None))
}

/// Return the currently bound port of the in-process `StubHarness` listener (`0` when inactive).
pub fn embedded_stub_port() -> u16 {
    EMBEDDED_FUNCTIONGEMMA_PORT.load(std::sync::atomic::Ordering::SeqCst)
}

fn shutdown_embedded_functiongemma_server() {
    EMBEDDED_FUNCTIONGEMMA_PORT.store(0, std::sync::atomic::Ordering::SeqCst);
    if let Ok(mut slot) = embedded_shutdown_slot().lock() {
        if let Some(tx) = slot.take() {
            let _ = tx.send(true);
        }
    }
}

fn active_kind_slot() -> &'static std::sync::Mutex<Option<crate::engine::EngineKind>> {
    ACTIVE_BOOT_SERVER_KIND.get_or_init(|| std::sync::Mutex::new(None))
}

fn set_active_boot_server_kind(kind: Option<crate::engine::EngineKind>) {
    if let Ok(mut slot) = active_kind_slot().lock() {
        *slot = kind;
    }
}

/// Honestly report which local inference engine kind is currently backing the
/// process-managed boot server (`None` if not started, `StubHarness` if running
/// the non-neural offline fallback, `InProcessRust` if running the pure-Rust
/// in-process neural server, or `ManagedLlamaUpstream` / `ManagedLlamaPrism`).
pub fn active_boot_server_kind() -> Option<crate::engine::EngineKind> {
    active_kind_slot().lock().ok().and_then(|s| *s)
}

fn background_server_slot() -> &'static std::sync::Mutex<Option<LlamaServerGuard>> {
    BACKGROUND_BOOT_SERVER.get_or_init(|| std::sync::Mutex::new(None))
}

const MAX_STUB_HEADER_BYTES: usize = 16 * 1024;
const MAX_STUB_BODY_BYTES: usize = 256 * 1024;

enum StubHttpReadError {
    ClosedOrMalformed,
    PayloadTooLarge,
}

async fn read_stub_http_request(
    stream: &mut tokio::net::TcpStream,
) -> std::result::Result<(String, Vec<u8>), StubHttpReadError> {
    use tokio::io::AsyncReadExt;

    let mut buf = Vec::with_capacity(4096);
    let mut chunk = [0u8; 4096];
    let header_end_and_sep = loop {
        if let Some(pos) = buf.windows(4).position(|w| w == b"\r\n\r\n") {
            break (pos, 4usize);
        }
        if let Some(pos) = buf.windows(2).position(|w| w == b"\n\n") {
            break (pos, 2usize);
        }
        if buf.len() >= MAX_STUB_HEADER_BYTES {
            return Err(StubHttpReadError::PayloadTooLarge);
        }
        let n = stream
            .read(&mut chunk)
            .await
            .map_err(|_| StubHttpReadError::ClosedOrMalformed)?;
        if n == 0 {
            return Err(StubHttpReadError::ClosedOrMalformed);
        }
        buf.extend_from_slice(&chunk[..n]);
    };

    let (header_end, sep_len) = header_end_and_sep;
    let body_offset = header_end + sep_len;
    let header_str = String::from_utf8_lossy(&buf[..header_end]).into_owned();
    let first_line = header_str.lines().next().unwrap_or("").trim().to_string();
    if first_line.is_empty() {
        return Err(StubHttpReadError::ClosedOrMalformed);
    }

    let mut content_len = 0usize;
    for line in header_str.lines().skip(1) {
        if let Some((k, v)) = line.split_once(':') {
            if k.trim().eq_ignore_ascii_case("content-length") {
                content_len = v
                    .trim()
                    .parse::<usize>()
                    .map_err(|_| StubHttpReadError::ClosedOrMalformed)?;
                if content_len > MAX_STUB_BODY_BYTES {
                    return Err(StubHttpReadError::PayloadTooLarge);
                }
            }
        }
    }

    let required_total = body_offset + content_len;
    while buf.len() < required_total {
        let to_read = (required_total - buf.len()).min(chunk.len());
        let n = stream
            .read(&mut chunk[..to_read])
            .await
            .map_err(|_| StubHttpReadError::ClosedOrMalformed)?;
        if n == 0 {
            break;
        }
        buf.extend_from_slice(&chunk[..n]);
    }

    let actual_end = required_total.min(buf.len());
    let body = if actual_end >= body_offset {
        buf[body_offset..actual_end].to_vec()
    } else {
        Vec::new()
    };
    Ok((first_line, body))
}

fn extract_chat_message_content(content: &serde_json::Value) -> String {
    if let Some(s) = content.as_str() {
        return s.to_string();
    }
    if let Some(arr) = content.as_array() {
        let mut parts = Vec::new();
        for item in arr {
            if let Some(s) = item.as_str() {
                parts.push(s.to_string());
            } else if let Some(text) = item.get("text").and_then(|v| v.as_str()) {
                parts.push(text.to_string());
            }
        }
        return parts.join("\n");
    }
    String::new()
}

async fn handle_embedded_stub_connection(stream: &mut tokio::net::TcpStream) {
    use tokio::io::AsyncWriteExt;

    let read_res =
        tokio::time::timeout(Duration::from_secs(5), read_stub_http_request(stream)).await;
    let (first_line, body_bytes) = match read_res {
        Ok(Ok(pair)) => pair,
        Ok(Err(StubHttpReadError::PayloadTooLarge)) => {
            let err_body = r#"{"error":{"message":"Request payload exceeds 256 KiB stub limit","type":"invalid_request_error"}}"#;
            let resp = format!(
                "HTTP/1.1 413 Payload Too Large\r\nContent-Type: application/json\r\nContent-Length: {}\r\nConnection: close\r\n\r\n{}",
                err_body.len(),
                err_body
            );
            let _ = stream.write_all(resp.as_bytes()).await;
            return;
        }
        _ => return,
    };

    if first_line.starts_with("GET /health") {
        let body = r#"{"status":"ok","engine":"stub-harness-non-neural","model":"boot-assistant","is_stub":true,"neural_inference":false}"#;
        let resp = format!(
            "HTTP/1.1 200 OK\r\nContent-Type: application/json\r\nContent-Length: {}\r\nConnection: close\r\n\r\n{}",
            body.len(),
            body
        );
        let _ = stream.write_all(resp.as_bytes()).await;
        return;
    }

    if first_line.starts_with("GET /v1/models") || first_line.starts_with("GET /models") {
        let body = r#"{"object":"list","is_stub":true,"neural_inference":false,"data":[{"id":"boot-assistant","object":"model","max_model_len":32768,"is_stub":true,"neural_inference":false},{"id":"functiongemma-270m-it","object":"model","max_model_len":32768,"is_stub":true,"neural_inference":false}]}"#;
        let resp = format!(
            "HTTP/1.1 200 OK\r\nContent-Type: application/json\r\nContent-Length: {}\r\nConnection: close\r\n\r\n{}",
            body.len(),
            body
        );
        let _ = stream.write_all(resp.as_bytes()).await;
        return;
    }

    let parsed: serde_json::Value = serde_json::from_slice(&body_bytes).unwrap_or_default();
    let is_stream = parsed
        .get("stream")
        .and_then(|v| v.as_bool())
        .unwrap_or(false);

    let mut all_prompt_text = String::new();
    let mut last_user_msg = String::new();
    if let Some(arr) = parsed.get("messages").and_then(|m| m.as_array()) {
        for msg in arr {
            if let Some(content_val) = msg.get("content") {
                let text = extract_chat_message_content(content_val);
                if !text.is_empty() {
                    if !all_prompt_text.is_empty() {
                        all_prompt_text.push('\n');
                    }
                    all_prompt_text.push_str(&text);
                }
                if msg
                    .get("role")
                    .and_then(|r| r.as_str())
                    .is_some_and(|r| r == "user")
                {
                    last_user_msg = text;
                }
            }
        }
    }

    let reply_text = build_embedded_functiongemma_reply(&last_user_msg);

    if is_stream {
        let chunk = serde_json::json!({
            "id": "chatcmpl-stub-harness",
            "object": "chat.completion.chunk",
            "model": "boot-assistant",
            "is_stub": true,
            "neural_inference": false,
            "choices": [{
                "index": 0,
                "delta": { "role": "assistant", "content": reply_text },
                "finish_reason": "stop"
            }]
        });
        let sse_body = format!("data: {}\n\ndata: [DONE]\n\n", chunk);
        let resp = format!(
            "HTTP/1.1 200 OK\r\nContent-Type: text/event-stream\r\nCache-Control: no-cache\r\nContent-Length: {}\r\nConnection: close\r\n\r\n{}",
            sse_body.len(),
            sse_body
        );
        let _ = stream.write_all(resp.as_bytes()).await;
    } else {
        let prompt_tokens = crate::token_count::estimate_content_tokens(&all_prompt_text).max(1);
        let completion_tokens = crate::token_count::estimate_content_tokens(&reply_text).max(1);
        let total_tokens = prompt_tokens + completion_tokens;
        let json_resp = serde_json::json!({
            "id": "chatcmpl-stub-harness",
            "object": "chat.completion",
            "model": "boot-assistant",
            "is_stub": true,
            "neural_inference": false,
            "choices": [{
                "index": 0,
                "message": { "role": "assistant", "content": reply_text },
                "finish_reason": "stop"
            }],
            "usage": {
                "prompt_tokens": prompt_tokens,
                "completion_tokens": completion_tokens,
                "total_tokens": total_tokens
            }
        });
        let body_str = json_resp.to_string();
        let resp = format!(
            "HTTP/1.1 200 OK\r\nContent-Type: application/json\r\nContent-Length: {}\r\nConnection: close\r\n\r\n{}",
            body_str.len(),
            body_str
        );
        let _ = stream.write_all(resp.as_bytes()).await;
    }
}

/// Start (or reuse) the `[NON-NEURAL OFFLINE STUB — EngineKind::StubHarness]`
/// HTTP listener on `127.0.0.1:8787..=8797`.
///
/// NOTE (`AGENTS.md` Rule 3): This server executes ZERO neural weights. Both
/// `/health` and `/v1/models` explicitly advertise `"is_stub":true,"neural_inference":false`,
/// and [`is_llama_health_json`] / [`is_boot_server_healthy`] reject it so it is
/// never mistaken for a live `llama-server` or persisted into `selfware.toml`.
pub async fn ensure_embedded_functiongemma_server() -> Result<String> {
    use std::sync::atomic::Ordering;

    let _init_guard = embedded_init_lock().lock().await;

    let existing_port = EMBEDDED_FUNCTIONGEMMA_PORT.load(Ordering::SeqCst);
    if existing_port != 0 && is_stub_server_healthy(existing_port).await {
        set_active_boot_server_kind(Some(crate::engine::EngineKind::StubHarness));
        return Ok(format!("http://127.0.0.1:{}/v1", existing_port));
    }

    shutdown_embedded_functiongemma_server();

    let listener = if let Some(port) = find_available_boot_port() {
        match tokio::net::TcpListener::bind(("127.0.0.1", port)).await {
            Ok(l) => l,
            Err(_) => tokio::net::TcpListener::bind(("127.0.0.1", 0)).await?,
        }
    } else {
        tokio::net::TcpListener::bind(("127.0.0.1", 0)).await?
    };
    let bound_port = listener.local_addr()?.port();
    let (shutdown_tx, mut shutdown_rx) = tokio::sync::watch::channel(false);
    if let Ok(mut slot) = embedded_shutdown_slot().lock() {
        *slot = Some(shutdown_tx);
    }
    EMBEDDED_FUNCTIONGEMMA_PORT.store(bound_port, Ordering::SeqCst);
    set_active_boot_server_kind(Some(crate::engine::EngineKind::StubHarness));

    tokio::spawn(async move {
        loop {
            let accepted = tokio::select! {
                biased;
                _ = shutdown_rx.changed() => break,
                res = listener.accept() => res,
            };
            let Ok((mut stream, _)) = accepted else {
                break;
            };
            tokio::spawn(async move {
                handle_embedded_stub_connection(&mut stream).await;
            });
        }
    });

    Ok(format!("http://127.0.0.1:{}/v1", bound_port))
}

/// Build an interactive Model Fit Survey & Upgrade Guide based on measured host
/// hardware (`crate::engine::probe_hardware()`), cgroup-aware RAM, and free disk
/// (`AGENTS.md` Rule 3 & Rule 4: measured, not estimated; honest status when unmeasured).
pub fn format_model_fit_survey_and_upgrade_guide(user_answer: Option<&str>) -> String {
    let hw = crate::engine::probe_hardware();
    let mem = measure_memory_snapshot();
    let (disk_free_mb, disk_measured) = detect_available_disk_measured(&boot_dir());

    let gemma_spec = shipped_boot_model_spec();
    let rco_spec =
        find_boot_model_spec("lfm3-1.7b-gsq-1gb").unwrap_or_else(shipped_boot_model_spec);
    let bonsai_spec =
        find_boot_model_spec(BONSAI_27B_MODEL_ID).unwrap_or_else(shipped_boot_model_spec);
    let inkling_spec =
        find_boot_model_spec(INKLING_2_MINI_MODEL_ID).unwrap_or_else(shipped_boot_model_spec);

    let readiness_gemma = evaluate_model_resource_readiness_with_measurement(
        gemma_spec,
        FUNCTIONGEMMA_CTX_32K,
        false,
        mem.system_available_mb,
        mem.measured,
        disk_free_mb,
        disk_measured,
    );
    let readiness_64k = evaluate_model_resource_readiness_with_measurement(
        rco_spec,
        LFM3_CTX_64K,
        false,
        mem.system_available_mb,
        mem.measured,
        disk_free_mb,
        disk_measured,
    );
    let readiness_256k = evaluate_model_resource_readiness_with_measurement(
        rco_spec,
        LFM3_CTX_256K,
        false,
        mem.system_available_mb,
        mem.measured,
        disk_free_mb,
        disk_measured,
    );
    let readiness_bonsai = evaluate_model_resource_readiness_with_measurement(
        bonsai_spec,
        BONSAI_CTX_32K,
        false,
        mem.system_available_mb,
        mem.measured,
        disk_free_mb,
        disk_measured,
    );
    let readiness_inkling = evaluate_model_resource_readiness_with_measurement(
        inkling_spec,
        INKLING_CTX_32K,
        false,
        mem.system_available_mb,
        mem.measured,
        disk_free_mb,
        disk_measured,
    );

    let hw_rec = hw.recommended_cohort_model_id();
    let fully_measured = !hw.simulated && mem.measured && disk_measured;
    let trust_badge = if hw.simulated {
        "`[TRUST: SIMULATED_UNVERIFIED_HARDWARE]`"
    } else if fully_measured {
        "`[TRUST: MEASURED_HARDWARE]`"
    } else {
        "`[TRUST: PARTIAL_UNMEASURED_HARDWARE]`"
    };

    let fit_verdict = if hw.simulated {
        "⚠️ SIMULATED (UNVERIFIED) hardware profile active (`SELFWARE_SIMULATE_HARDWARE_JSON`) — unset simulation to run real measured RAM/disk fit checks before downloading GGUF weights"
    } else if !fully_measured {
        "⚠️ Hardware resources partially unmeasured (RAM or disk mount unknown) — verify free disk/RAM before downloading GGUF weights"
    } else if (hw_rec == INKLING_2_MINI_MODEL_ID || readiness_inkling.ram_ok)
        && readiness_inkling.disk_ok
    {
        "✅ FITS Tier 4 Flagship Inkling-2-Mini (32k–128k ctx, 10,900 MiB req) + Tiers 1–3"
    } else if (matches!(hw_rec, INKLING_2_MINI_MODEL_ID | BONSAI_27B_MODEL_ID)
        || readiness_bonsai.ram_ok)
        && readiness_bonsai.disk_ok
    {
        "✅ FITS Tier 3 Ternary-Bonsai-2.5-27B (< 8 GiB, 7,600 MiB req at 32k ctx) + Tiers 1–2"
    } else if readiness_256k.is_ready() {
        "✅ FITS Tier 2 LFM3-1.7B Q4 RCO up to 256k context (2,040 MiB / ~1.99 GiB req)"
    } else if readiness_64k.is_ready() {
        "✅ FITS Tier 2 LFM3-1.7B Q4 RCO 64k context (1,580 MiB / ~1.54 GiB req)"
    } else if readiness_gemma.is_ready() {
        "✅ FITS Tier 1 FunctionGemma 270M Base Model (520 MiB req, 32k ctx) — RAM/disk below Tier 2"
    } else {
        "⚠️ Low RAM/Disk — connect a remote or LAN endpoint (`selfware-design`, `openrouter-free`, or `/endpoint scout`)"
    };

    let answer_note = match user_answer.map(|s| s.trim().to_ascii_lowercase()).as_deref() {
        Some("1" | "basic" | "gemma" | "270m") => {
            "\n👉 **Survey Selection (Option 1 — Basic / Minimal RAM)**: Staying on Base Model `functiongemma-270m-it-UD-Q6_K_XL.gguf` (273 MiB, 520 MiB req RSS, 32k ctx)."
        }
        Some("2" | "q4" | "rco" | "lfm" | "lfm3" | "1gb" | "2gb" | "64k") => {
            "\n👉 **Survey Selection (Option 2 — Under 2 GB Q4 Upgrade)**: Selected `LFM3-1.7B-GSQ-1GB-IQ4_XS_RCO.gguf` (`kaitchup/LFM3-1.7B-GSQ-GGUF`, 954 MiB / 1.00 GB Q4 RCO, 1,580 MiB req RSS at 64k)."
        }
        Some("3" | "256k" | "long") => {
            "\n👉 **Survey Selection (Option 3 — 256k Repo Context Under 2 GB)**: Selected `LFM3-1.7B-GSQ-1GB-IQ4_XS_RCO.gguf` with `-c 262144 -ctk q4_0 -ctv q4_0` (2,040 MiB / ~1.99 GiB req RSS)."
        }
        Some("4" | "bonsai" | "27b" | "8gb" | "ptq1") => {
            "\n👉 **Survey Selection (Option 4 — Under 8 GB Tier: Ternary-Bonsai-2.5-27B)**: Selected `Ternary-Bonsai-2.5-27B-PTQ1_0.gguf` (`prism-ml/Ternary-Bonsai-2.5-27B-GGUF`, 5.58 GiB, `-np 1 --min-p 0`, 7,600 MiB req at 32k ctx)."
        }
        Some("5" | "inkling" | "inkling2" | "largest" | "flagship") => {
            "\n👉 **Survey Selection (Option 5 — Largest Cohort Flagship: Inkling-2-Mini)**: Selected `Inkling-2-Mini-GSQ-RCO-Q2_K_XL.gguf` (`ISTA-DASLab/Inkling-2-Mini-GSQ-RCO-GGUF`, 9.12 GiB, `-np 1` + bounded SWA `LLAMA_ARG_SWA_FULL=0`, 10,900 MiB req at 32k ctx)."
        }
        Some("6" | "remote" | "lan" | "hf") => {
            "\n👉 **Survey Selection (Option 6 — External / LAN / HuggingFace Compute)**: Run `/endpoint scout` or `/endpoint providers` to connect your GPU server."
        }
        _ => "",
    };

    let ram_desc = if mem.measured {
        format!(
            "`{}` free / `{}` total MiB RAM",
            mem.system_available_mb, mem.system_total_mb
        )
    } else {
        "`unmeasured` RAM".to_string()
    };
    let disk_desc = if disk_measured {
        format!("`{}` MiB free disk", disk_free_mb)
    } else {
        "`unmeasured` disk (mount unknown)".to_string()
    };
    let gpu_desc = match hw.primary_gpu() {
        Some(g) => format!(
            "`{}` ({} MiB{})",
            g.name,
            g.vram_total_mb,
            if g.unified_memory {
                " unified"
            } else {
                " VRAM"
            }
        ),
        None => format!("`CPU only` ({})", hw.preferred_backend().as_str()),
    };

    // NOTE: Never emit bracketed `[1]`..`[6]` here so `parse_functiongemma_selected_index`
    // cannot mistake survey prose for `SELECT [1]` if routed unexpectedly.
    format!(
        "📋 **Selfware Local Cohort Fit Survey & Upgrade Guide** ({trust_badge})\n\
         • **Host Hardware**: {ram_desc} · {disk_desc} · Accelerator: {gpu_desc}\n\
         • **Hardware Fit Verdict**: {fit_verdict}{answer_note}\n\n\
         **Quick Survey — Reply `/survey 1`..`/survey 6` (or `/upgrade lfm3|bonsai|inkling`):**\n\
         1. **Option 1 — Tier 1 Base Model (520 MiB req RSS)**:\n\
            `functiongemma-270m-it-UD-Q6_K_XL.gguf` (`273 MiB` file · `32k` ctx) — Setup Q&A, endpoint scouting & hardware guidance.\n\
         2. **Option 2 — Tier 2 Q4 Coding Upgrade (1,580–1,980 MiB req RSS · 64k/128k Context)**:\n\
            **`LFM3-1.7B-GSQ-1GB-IQ4_XS_RCO.gguf`** (`954 MiB` / `1.00 GB` file · `IQ4_XS_RCO` Q4 · `1,580 MiB` req RSS at 64k)\n\
            Source: `https://huggingface.co/kaitchup/LFM3-1.7B-GSQ-GGUF?show_file_info=LFM3-1.7B-GSQ-1GB-IQ4_XS_RCO.gguf`\n\
         3. **Option 3 — Tier 2 Max 256k Context (2,040 MiB req RSS · 256k Context)**:\n\
            **`LFM3-1.7B-GSQ-1GB-IQ4_XS_RCO.gguf`** with `q4_0` KV cache (`2,040 MiB` / `~1.99 GiB` req RSS).\n\
         4. **Option 4 — Tier 3 Dense 27B Ternary Coder (7,450–7,700 MiB req · 16k/32k/64k Context)**:\n\
            **`Ternary-Bonsai-2.5-27B-PTQ1_0.gguf`** (`5.58 GiB` · `PTQ1_0` ID 143 · `-np 1 --min-p 0`, `7,600 MiB` req at 32k)\n\
            Source: `https://huggingface.co/prism-ml/Ternary-Bonsai-2.5-27B-GGUF?show_file_info=Ternary-Bonsai-2.5-27B-PTQ1_0.gguf`\n\
         5. **Option 5 — Tier 4 Largest Cohort Flagship (10,900–11,600 MiB req · 12+ GiB VRAM / 16+ GiB Unified)**:\n\
            **`Inkling-2-Mini-GSQ-RCO-Q2_K_XL.gguf`** (`9.12 GiB` · 24->48 looped MoE 128E/8A · `-np 1` + bounded SWA `LLAMA_ARG_SWA_FULL=0`)\n\
            Source: `https://huggingface.co/ISTA-DASLab/Inkling-2-Mini-GSQ-RCO-GGUF?show_file_info=Inkling-2-Mini-GSQ-RCO-Q2_K_XL.gguf`\n\
         6. **Option 6 — Sovereign LAN / Cloud / HuggingFace GPU Provider**:\n\
            Connect vLLM, SGLang, Ollama, MLX, LM Studio, or HuggingFace Router (`/endpoint scout`).\n\n\
         **One-Step Upgrade Commands:**\n\
         • **In Chat**: `/upgrade lfm3` · `/upgrade lfm3-256k` · `/upgrade bonsai` · `/upgrade inkling` · `/upgrade gemma`\n\
         • **CLI Engine & Cohort**: `selfware engine probe` · `selfware models list` · `selfware models fit`\n\
         • **Linux/macOS (`bash`/`zsh`)**: `SELFWARE_BOOT_MODEL=lfm3-1.7b-gsq-1gb selfware`\n\
         • **Windows (`PowerShell`)**: `$env:SELFWARE_BOOT_MODEL=\"lfm3-1.7b-gsq-1gb\"; selfware`\n\
         • **Windows (`cmd.exe`)**: `set \"SELFWARE_BOOT_MODEL=lfm3-1.7b-gsq-1gb\" && selfware`",
    )
}

fn parse_scout_choice_token(words: &[String]) -> Option<&'static str> {
    for w in words {
        match w.as_str() {
            "q4" | "rco" | "lfm" | "lfm3" | "1gb" | "2gb" | "64k" => return Some("q4"),
            "256k" | "long" | "lfm3-256k" => return Some("256k"),
            "bonsai" | "27b" | "8gb" | "ptq1" => return Some("bonsai"),
            "inkling" | "inkling2" | "largest" | "flagship" => return Some("inkling"),
            "basic" | "gemma" | "270m" => return Some("gemma"),
            "remote" | "lan" | "hf" => return Some("remote"),
            "1" => return Some("1"),
            "2" => return Some("2"),
            "3" => return Some("3"),
            "4" => return Some("4"),
            "5" => return Some("5"),
            "6" => return Some("6"),
            _ => {}
        }
    }
    None
}

fn parse_scout_metric_usize(haystack: &str, key: &str) -> Option<usize> {
    let bytes = haystack.as_bytes();
    for (idx, _) in haystack.match_indices(key) {
        if idx > 0 {
            let prev = bytes[idx - 1];
            if prev.is_ascii_alphanumeric() || prev == b'_' || prev == b'-' {
                continue;
            }
        }
        let after = &haystack[idx + key.len()..];
        let rest = after.trim_start_matches(' ');
        let rest = rest
            .strip_prefix('=')
            .or_else(|| rest.strip_prefix(':'))
            .map(|s| s.trim_start_matches(' '))
            .unwrap_or(rest);
        if rest.len() == after.len() {
            continue;
        }
        let digits: String = rest.chars().take_while(|c| c.is_ascii_digit()).collect();
        if let Ok(val) = digits.parse::<usize>() {
            return Some(val);
        }
    }
    None
}

fn build_embedded_functiongemma_reply(user_prompt: &str) -> String {
    // 1. Endpoint Scout selection prompt (`Scouted endpoint candidates:`, `Verified live candidates:`, or `Probed healthy endpoints:`)
    if user_prompt.contains("Scouted endpoint candidates:")
        || user_prompt.contains("Verified live candidates:")
        || user_prompt.contains("Probed healthy endpoints:")
    {
        let preferred_model = user_prompt
            .lines()
            .find_map(|l| {
                let lower = l.to_ascii_lowercase();
                lower
                    .find("preferred model:")
                    .map(|pos| lower[pos + "preferred model:".len()..].trim().to_string())
            })
            .filter(|s| !s.is_empty())
            .unwrap_or_default();

        let mut best_idx: Option<usize> = None;
        let mut best_score = (0u8, 0u8, 0u8, 0u8, 0usize, std::cmp::Reverse(u64::MAX));
        for line in user_prompt.lines() {
            let trimmed = line.trim();
            if let Some(rest) = trimmed.strip_prefix('[') {
                if let Some((idx_str, details)) = rest.split_once(']') {
                    if let Ok(idx) = idx_str.trim().parse::<usize>() {
                        let details_lower = details.to_ascii_lowercase();
                        let is_boot = (details_lower.contains("127.0.0.1:878")
                            || details_lower.contains("localhost:878")
                            || details_lower.contains("bundled functiongemma"))
                            && (details_lower.contains("boot-assistant")
                                || details_lower.contains("functiongemma"));
                        let exact_model_match = if preferred_model.is_empty() {
                            0u8
                        } else if let Some(m) = details
                            .split("model=")
                            .nth(1)
                            .and_then(|s| s.split('|').next())
                            .map(|s| s.trim().to_ascii_lowercase())
                        {
                            u8::from(m == preferred_model)
                        } else if let Some(models_part) = details_lower.split("models:").nth(1) {
                            let matched = models_part
                                .split('"')
                                .skip(1)
                                .step_by(2)
                                .any(|m| m.trim() == preferred_model);
                            u8::from(matched)
                        } else {
                            0u8
                        };
                        let has_profile = u8::from(details.contains("provider=Profile ["));
                        let endpoint_url = details
                            .split("endpoint=")
                            .nth(1)
                            .and_then(|s| s.split('|').next())
                            .map(str::trim)
                            .filter(|s| !s.is_empty())
                            .or_else(|| {
                                let start = details
                                    .find("https://")
                                    .or_else(|| details.find("http://"))?;
                                details[start..]
                                    .split(|c: char| {
                                        c.is_ascii_whitespace()
                                            || matches!(c, ')' | ']' | ',' | '|' | '"' | '\'')
                                    })
                                    .next()
                                    .filter(|s| !s.is_empty())
                            })
                            .unwrap_or("");
                        let locality_rank =
                            crate::boot::endpoint_scout::endpoint_locality_rank(endpoint_url);
                        let ctx = parse_scout_metric_usize(&details_lower, "context_length")
                            .or_else(|| parse_scout_metric_usize(&details_lower, "ctx"))
                            .unwrap_or(0);
                        let latency_ms = details
                            .split("latency_ms=")
                            .nth(1)
                            .and_then(|s| s.split(|c: char| !c.is_ascii_digit()).next())
                            .and_then(|s| s.parse::<u64>().ok())
                            .or_else(|| {
                                details
                                    .split("latency ")
                                    .nth(1)
                                    .and_then(|s| s.split("ms").next())
                                    .and_then(|s| s.trim().parse::<u64>().ok())
                            })
                            .unwrap_or(1_000);
                        let score = (
                            u8::from(!is_boot),
                            exact_model_match,
                            has_profile,
                            locality_rank,
                            ctx,
                            std::cmp::Reverse(latency_ms),
                        );
                        if best_idx.is_none() || score > best_score {
                            best_score = score;
                            best_idx = Some(idx);
                        }
                    }
                }
            }
        }
        if let Some(chosen_idx) = best_idx {
            return format!(
                "SELECT [{chosen_idx}] {{\"selected_index\":{chosen_idx},\"is_stub\":true,\"reason\":\"Deterministic ranker selection via non-neural StubHarness.\"}}"
            );
        }
    }

    // 2. Standalone-word intent matching for Model Fit Survey / Upgrade request
    // (Never substring-match `.contains("fit")` against words like "benefit", "profit", "outfit".)
    let words: Vec<String> = user_prompt
        .split(|c: char| !c.is_ascii_alphanumeric() && c != '-')
        .filter(|t| !t.is_empty())
        .map(|t| t.to_ascii_lowercase())
        .collect();

    let is_survey_or_upgrade = words.iter().any(|w| {
        matches!(
            w.as_str(),
            "survey"
                | "upgrade"
                | "fit"
                | "lfm"
                | "lfm3"
                | "lfm3-256k"
                | "rco"
                | "slq"
                | "2gb"
                | "bonsai"
                | "ptq1"
                | "inkling"
                | "inkling2"
        )
    });

    if is_survey_or_upgrade {
        let choice = parse_scout_choice_token(&words);
        return format!(
            "[NON-NEURAL OFFLINE STUB — EngineKind::StubHarness]\n{}",
            format_model_fit_survey_and_upgrade_guide(choice)
        );
    }

    // 3. Default honest offline StubHarness response (never claims neural 270M weights ran,
    // and never emits bracketed `[1]` tokens).
    format!(
        "[NON-NEURAL OFFLINE STUB — EngineKind::StubHarness]\n\
         Local neural `llama-server` is not currently active; this reply comes from Selfware's deterministic offline setup stub (zero neural weights).\n\n\
         • **Start Guided Setup (`selfware boot`)**: Configure a verified recipe card (`local-bundled`, `local-lfm3-64k`, `local-bonsai-27b`, `local-inkling-2-mini`, `ollama`, `selfware-design`, or `openrouter-free`).\n\
         • **Take the Model Fit Survey (`/survey`)**: Check measured host RAM, VRAM, and disk fit across all 4 local tiers.\n\
         • **Upgrade to Real Local Neural Inference (`/upgrade lfm3`)**: Download & launch `llama-server` (`b12859`) with `LFM3-1.7B-GSQ-1GB-IQ4_XS_RCO.gguf` or `FunctionGemma 270M` (`/upgrade gemma`).\n\
         • **Connect Sovereign LAN / Cloud Compute (`/endpoint scout`)**: Probe local Ollama, vLLM, SGLang, MLX, or LM Studio servers.\n\n{}",
        format_model_fit_survey_and_upgrade_guide(None)
    )
}

/// Ensure the bundled/boot `llama-server` on port 8787 is running in the
/// background for the lifetime of the current process.
/// Returns the OpenAI-compatible base URL (`http://127.0.0.1:8787/v1`).
pub async fn ensure_background_boot_server() -> Result<String> {
    ensure_background_boot_server_for_model(None).await
}

/// Ensure the bundled/boot `llama-server` is running for the requested
/// `model_id` (e.g. `Some("lfm3-1.7b-gsq-1gb")`, `Some("lfm3-1.7b-gsq-slq")`,
/// or `Some("boot-assistant")`).
pub async fn ensure_background_boot_server_for_model(model_id: Option<&str>) -> Result<String> {
    ensure_background_boot_server_for_model_with_context(model_id, None).await
}

fn env_flag_enabled(var: &str) -> bool {
    std::env::var(var).ok().is_some_and(|v| {
        matches!(
            v.trim().to_ascii_lowercase().as_str(),
            "1" | "true" | "yes" | "on"
        )
    })
}

fn env_flag_disabled_str(raw: &str) -> bool {
    matches!(
        raw.trim().to_ascii_lowercase().as_str(),
        "0" | "false" | "off" | "no"
    )
}

/// Return `true` when the user explicitly opted into spawning an external
/// `llama-server` binary via `SELFWARE_USE_LLAMA_SERVER=1` (instead of
/// Selfware's built-in pure-Rust in-process neural engine).
pub(crate) fn should_prefer_external_llama_server() -> bool {
    env_flag_enabled("SELFWARE_USE_LLAMA_SERVER")
}

/// Resolve [`crate::engine::NativeServerConfig`] for `spawn_native_boot_server`:
/// - `prefix_cache` defaults to `true` (multi-turn KV prefix reuse active out of the box),
///   disabled when `SELFWARE_PREFIX_CACHE` (or `SELFWARE_NATIVE_PREFIX_CACHE`) is
///   `0`, `false`, `off`, or `no`.
/// - `prefix_cache_idle_timeout` defaults to `DEFAULT_PREFIX_CACHE_IDLE_SECS` (300s),
///   overridden by `SELFWARE_PREFIX_CACHE_IDLE_SECS` (or
///   `SELFWARE_NATIVE_PREFIX_CACHE_IDLE_SECS`).
pub(crate) fn resolve_native_boot_server_config_from<F>(
    lookup: F,
) -> crate::engine::NativeServerConfig
where
    F: Fn(&str) -> Option<String>,
{
    let mut cfg = crate::engine::NativeServerConfig {
        prefix_cache: true,
        prefix_cache_idle_timeout: Duration::from_secs(
            crate::engine::DEFAULT_PREFIX_CACHE_IDLE_SECS,
        ),
    };
    if let Some(raw) =
        lookup("SELFWARE_PREFIX_CACHE").or_else(|| lookup("SELFWARE_NATIVE_PREFIX_CACHE"))
    {
        if env_flag_disabled_str(&raw) {
            cfg.prefix_cache = false;
        } else if matches!(
            raw.trim().to_ascii_lowercase().as_str(),
            "1" | "true" | "yes" | "on"
        ) {
            cfg.prefix_cache = true;
        }
    }
    if let Some(raw) = lookup("SELFWARE_PREFIX_CACHE_IDLE_SECS")
        .or_else(|| lookup("SELFWARE_NATIVE_PREFIX_CACHE_IDLE_SECS"))
    {
        if let Ok(secs) = raw.trim().parse::<u64>() {
            cfg.prefix_cache_idle_timeout = Duration::from_secs(secs);
        }
    }
    cfg
}

/// Recommend the optimal sub-byte compressed [`crate::engine::KvPrecision`]
/// (`GsqQ4_0` Group-Salient Quantization or `TurboQuant` `RotatedQ4K2V` /
/// `RotatedQ2_0`) for a curated local model at `ctx_size`.
pub fn recommended_compressed_kv_for_model(
    model_id: &str,
    ctx_size: usize,
) -> crate::engine::KvPrecision {
    use crate::engine::KvPrecision;

    let lower = model_id.trim().to_ascii_lowercase();
    if lower == "boot-assistant"
        || lower.contains("boot-assistant")
        || lower.contains("functiongemma")
    {
        KvPrecision::GsqQ4_0
    } else if lower == LFM3_LOOPED_MODEL_ID
        || lower == "lfm3-looped"
        || lower == "lfm3-omni"
        || lower == "local-lfm3-omni-looped-128k"
    {
        KvPrecision::RotatedQ4K2V
    } else if lower.starts_with("lfm3") && lower.contains("slq") {
        if ctx_size >= LFM3_CTX_256K {
            KvPrecision::RotatedQ4K2V
        } else {
            KvPrecision::GsqQ4_0
        }
    } else if lower.starts_with("lfm3") {
        if ctx_size >= LFM3_CTX_256K {
            KvPrecision::RotatedQ2_0
        } else {
            KvPrecision::RotatedQ4K2V
        }
    } else if lower.contains("bonsai") || lower.contains("ptq1") {
        if ctx_size > BONSAI_CTX_32K {
            KvPrecision::RotatedQ4K2V
        } else {
            KvPrecision::GsqQ4_0
        }
    } else if lower.contains("inkling") {
        if ctx_size > INKLING_CTX_64K {
            KvPrecision::RotatedQ4K2V
        } else {
            KvPrecision::GsqQ4_0
        }
    } else {
        KvPrecision::GsqQ4_0
    }
}

/// Resolve the adaptive expanded context window and compressed
/// [`crate::engine::KvPrecision`] unlocked by `GSQ-Q4` / `TurboQuant` for
/// `spec` given measured `usable_ram_mb` (always staying within each model's
/// verified GGUF `n_ctx_train` ceiling).
pub fn adaptive_compressed_context_for_spec(
    spec: &BootModelSpec,
    usable_ram_mb: u64,
    ram_measured: bool,
) -> (usize, crate::engine::KvPrecision) {
    use crate::engine::KvPrecision;

    if !ram_measured {
        let base_ctx = resolve_boot_model_context(Some(spec.id), None);
        return (
            base_ctx,
            recommended_compressed_kv_for_model(spec.id, base_ctx),
        );
    }

    match spec.id {
        "boot-assistant" => (FUNCTIONGEMMA_CTX_32K, KvPrecision::GsqQ4_0),
        "lfm3-1.7b-gsq-1gb" => {
            if usable_ram_mb >= 2_040 {
                (LFM3_CTX_256K, KvPrecision::RotatedQ2_0)
            } else if usable_ram_mb >= 1_720 {
                (LFM3_CTX_128K, KvPrecision::RotatedQ4K2V)
            } else {
                (LFM3_CTX_64K, KvPrecision::RotatedQ4K2V)
            }
        }
        "lfm3-1.7b-gsq-slq" => {
            if usable_ram_mb >= 2_610 {
                (LFM3_CTX_256K, KvPrecision::RotatedQ4K2V)
            } else if usable_ram_mb >= 2_280 {
                (LFM3_CTX_128K, KvPrecision::GsqQ4_0)
            } else {
                (LFM3_CTX_64K, KvPrecision::GsqQ4_0)
            }
        }
        LFM3_LOOPED_MODEL_ID => {
            if usable_ram_mb >= 2_750 {
                (LFM3_LOOPED_CTX_128K, KvPrecision::RotatedQ4K2V)
            } else {
                (LFM3_CTX_64K, KvPrecision::RotatedQ4K2V)
            }
        }
        BONSAI_27B_MODEL_ID => {
            if usable_ram_mb >= 8_400 {
                (BONSAI_CTX_128K, KvPrecision::RotatedQ4K2V)
            } else if usable_ram_mb >= 7_700 {
                (BONSAI_CTX_64K, KvPrecision::RotatedQ4K2V)
            } else {
                (BONSAI_CTX_32K, KvPrecision::GsqQ4_0)
            }
        }
        INKLING_2_MINI_MODEL_ID => {
            if usable_ram_mb >= 11_600 {
                (INKLING_CTX_128K, KvPrecision::RotatedQ4K2V)
            } else if usable_ram_mb >= 11_450 {
                (INKLING_CTX_64K, KvPrecision::GsqQ4_0)
            } else {
                (INKLING_CTX_32K, KvPrecision::GsqQ4_0)
            }
        }
        _ => {
            let base_ctx = resolve_boot_model_context(Some(spec.id), None);
            (
                base_ctx,
                recommended_compressed_kv_for_model(spec.id, base_ctx),
            )
        }
    }
}

/// Resolve an optional explicit [`crate::engine::KvPrecision`] override from
/// `SELFWARE_KV_PRECISION` (`auto` -> `None`, `gsq` -> `GsqQ4_0`,
/// `turboquant`/`q4k2v` -> `RotatedQ4K2V`, `q2_rot` -> `RotatedQ2_0`,
/// `q4_rot`/`q4_0` -> `RotatedQ4_0`, `q8_0` -> `Q8_0`, `f16` -> `F16`, `f32` -> `F32`).
pub(crate) fn resolve_kv_precision_override_from<F>(lookup: F) -> Option<crate::engine::KvPrecision>
where
    F: Fn(&str) -> Option<String>,
{
    let raw = lookup("SELFWARE_KV_PRECISION")?;
    let trimmed = raw.trim();
    if trimmed.is_empty() || trimmed.eq_ignore_ascii_case("auto") {
        return None;
    }
    crate::engine::KvPrecision::from_cli_str(trimmed)
}

/// Return `true` when `arch` (from GGUF `general.architecture`) is supported
/// directly by Selfware's zero-dependency in-process pure-Rust neural engine
/// (`EngineKind::InProcessRust`).
pub fn is_natively_supported_architecture(arch: &str) -> bool {
    matches!(
        arch.trim().to_ascii_lowercase().as_str(),
        "gemma3"
            | "lfm3"
            | "qwen35"
            | "inkling2_loop"
            | "inkling2"
            | "llama"
            | "qwen2"
            | "qwen3"
            | "mistral"
    )
}

/// Decide whether `selfware boot` should launch the in-process pure-Rust neural
/// engine (`EngineKind::InProcessRust`) instead of spawning an external
/// `llama-server` binary.
///
/// Pure-Rust `InProcessRust` is the first-class default for every natively
/// supported GGUF architecture (`gemma3`, `lfm3`, `qwen35`, `inkling2_loop`,
/// `llama`, `qwen2`, `qwen3`, `mistral`)
/// even when an external `llama-server` binary is installed on `PATH`, unless
/// external `llama-server` execution is explicitly requested via
/// `SELFWARE_USE_LLAMA_SERVER=1` or `SELFWARE_FORCE_LLAMA_DOWNLOAD=1`.
pub(crate) fn should_use_in_process_rust_boot(
    force_native_env: bool,
    force_llama_download_env: bool,
    _has_external_llama_server: bool,
    gguf_arch_natively_supported: bool,
) -> bool {
    if !gguf_arch_natively_supported {
        return false;
    }
    if force_native_env {
        return true;
    }
    if force_llama_download_env {
        return false;
    }
    true
}

/// Return `true` when `alias` names the single-head MQA FunctionGemma 270M
/// router (`boot-assistant` / `functiongemma*`), where `None` KV override lets
/// `NativeGemma3Engine`'s `resolve_compressed_auto_kv_plan_with_provenance`
/// choose `GsqQ4_0` (`gsq_q4_0`) when RAM fits (avoiding 2-bit V logit drift)
/// and step down along the compressed ladder on tight RAM.
pub(crate) fn is_functiongemma_router_alias(alias: &str) -> bool {
    let lower = alias.trim().to_ascii_lowercase();
    lower == "boot-assistant" || lower.contains("boot-assistant") || lower.contains("functiongemma")
}

/// Resolve the KV cache precision override for `spawn_native_boot_server_with_options`.
pub(crate) fn resolve_boot_kv_override(
    alias: &str,
    effective_ctx: usize,
    explicit_kv: Option<crate::engine::KvPrecision>,
    env_kv: Option<&str>,
) -> Option<crate::engine::KvPrecision> {
    if let Some(kv) = explicit_kv {
        return Some(kv);
    }
    if let Some(raw) = env_kv.map(str::trim).filter(|s| !s.is_empty()) {
        return resolve_kv_precision_override_from(|_| Some(raw.to_string()));
    }
    if is_functiongemma_router_alias(alias) {
        None
    } else {
        Some(recommended_compressed_kv_for_model(alias, effective_ctx))
    }
}

/// Load a natively supported GGUF model in-process (on a blocking thread so the
/// Tokio reactor stays responsive) and launch Selfware's pure-Rust OpenAI HTTP
/// server on `127.0.0.1:<target_port>`, recording `EngineKind::InProcessRust`.
#[allow(dead_code)]
pub(crate) async fn spawn_native_boot_server(
    model_path: &Path,
    alias: &str,
    target_port: u16,
    effective_ctx: usize,
) -> Result<String> {
    spawn_native_boot_server_with_provenance(model_path, alias, target_port, effective_ctx, false)
        .await
}

pub(crate) async fn spawn_native_boot_server_with_provenance(
    model_path: &Path,
    alias: &str,
    target_port: u16,
    effective_ctx: usize,
    context_explicit: bool,
) -> Result<String> {
    spawn_native_boot_server_with_options(
        model_path,
        alias,
        target_port,
        effective_ctx,
        context_explicit,
        None,
        None,
    )
    .await
}

struct ScopedEngineDeviceGuard {
    previous: Option<std::ffi::OsString>,
}

impl ScopedEngineDeviceGuard {
    fn set(pref: crate::engine::ComputeDevicePreference) -> Self {
        let previous = std::env::var_os("SELFWARE_ENGINE_DEVICE");
        std::env::set_var("SELFWARE_ENGINE_DEVICE", pref.to_string());
        Self { previous }
    }
}

impl Drop for ScopedEngineDeviceGuard {
    fn drop(&mut self) {
        match &self.previous {
            Some(val) => std::env::set_var("SELFWARE_ENGINE_DEVICE", val),
            None => std::env::remove_var("SELFWARE_ENGINE_DEVICE"),
        }
    }
}

/// Verify on-disk GGUF v3 header + measured KV cache + weight memory budget
/// against a measured [`crate::engine::HardwareProfile`] (`P1 #6a`,
/// `AGENTS.md` Rules 3 & 4).
///
/// Refuses symlinks, non-regular files, corrupt/zero-tensor GGUF headers,
/// simulated hardware profiles (`SELFWARE_SIMULATE_HARDWARE_JSON`), unmeasured
/// host RAM/VRAM, and any model whose measured tensor bytes + KV cache +
/// compute scratch exceed `preflight_budget_fits_hardware` (including discrete
/// GPU host-resident KV + scratch RAM for `InProcessRust`).
pub(crate) fn verify_measured_gguf_budget_fits_hardware_profile(
    model_path: &Path,
    alias: &str,
    effective_ctx: usize,
    kv_override: Option<crate::engine::KvPrecision>,
    in_process_rust: bool,
    hw: &crate::engine::HardwareProfile,
) -> Result<crate::engine::GgufPreflight> {
    if effective_ctx == 0 {
        bail!(
            "cannot launch `{alias}` ({}) with zero context window (`ctx_size == 0`)",
            model_path.display()
        );
    }
    let meta = std::fs::symlink_metadata(model_path)
        .with_context(|| format!("stat GGUF model path {}", model_path.display()))?;
    if metadata_is_symlink_or_reparse(&meta) {
        bail!(
            "refusing symlinked GGUF model path at {}",
            model_path.display()
        );
    }
    if !meta.file_type().is_file() {
        bail!(
            "refusing non-regular GGUF model path at {}",
            model_path.display()
        );
    }
    if hw.simulated {
        bail!(
            "refusing live model startup for `{alias}` ({}) under simulated hardware profile (`SELFWARE_SIMULATE_HARDWARE_JSON`); unset `SELFWARE_SIMULATE_HARDWARE_JSON` to measure real host capacity",
            model_path.display()
        );
    }
    let pf = crate::engine::inspect_gguf_file(model_path)
        .with_context(|| format!("inspecting on-disk GGUF header {}", model_path.display()))?;
    if pf.tensor_count == 0 || pf.total_tensor_bytes == 0 {
        bail!(
            "GGUF `{}` contains zero tensors (`tensor_count={}`, `total_tensor_bytes={}`) and cannot be verified for live startup",
            model_path.display(),
            pf.tensor_count,
            pf.total_tensor_bytes
        );
    }

    let kv_dtype = match kv_override {
        Some(crate::engine::KvPrecision::F32 | crate::engine::KvPrecision::F16) => {
            crate::engine::KvCacheDtype::F16
        }
        Some(crate::engine::KvPrecision::Q8_0) => crate::engine::KvCacheDtype::Q8_0,
        Some(
            crate::engine::KvPrecision::GsqQ4_0
            | crate::engine::KvPrecision::RotatedQ4_0
            | crate::engine::KvPrecision::RotatedQ4K2V
            | crate::engine::KvPrecision::TurboQuantK3V2
            | crate::engine::KvPrecision::RotatedQ2_0,
        ) => crate::engine::KvCacheDtype::Q4_0,
        None => {
            if pf.requires_prism_runtime() {
                if effective_ctx > BONSAI_CTX_32K {
                    crate::engine::KvCacheDtype::Q4_0
                } else if effective_ctx > BONSAI_CTX_16K {
                    crate::engine::KvCacheDtype::Q8_0
                } else {
                    crate::engine::KvCacheDtype::F16
                }
            } else if pf.is_inkling2_loop() {
                if effective_ctx > INKLING_CTX_64K {
                    crate::engine::KvCacheDtype::Q4_0
                } else {
                    crate::engine::KvCacheDtype::Q8_0
                }
            } else if effective_ctx > LFM3_CTX_128K {
                crate::engine::KvCacheDtype::Q4_0
            } else {
                crate::engine::KvCacheDtype::Q8_0
            }
        }
    };
    let ubatch = if !in_process_rust && (pf.requires_prism_runtime() || pf.is_inkling2_loop()) {
        512
    } else {
        128
    };
    let swa_full = !pf.is_inkling2_loop();
    let budget = pf.estimate_memory_budget(effective_ctx, kv_dtype, 1, swa_full, ubatch);
    if budget.defaults_used {
        bail!(
            "incomplete_gguf_kv_metadata: refusing live startup for `{alias}` ({}): GGUF header omits mandatory KV/scratch geometry (`defaults_used=true`); heuristic KV fallbacks cannot authorize live model startup",
            model_path.display()
        );
    }
    if !crate::cli::engine_cmd::preflight_budget_fits_hardware(hw, &budget) {
        let kv_mib = budget.kv_cache_bytes.div_ceil(1024 * 1024);
        let weight_mib = budget.weights_bytes.div_ceil(1024 * 1024);
        bail!(
            "measured GGUF memory budget for `{alias}` ({}) at ctx={effective_ctx} ({} MiB total: {weight_mib} MiB weights + {kv_mib} MiB KV cache + scratch) does not fit measured host hardware (available RAM: {} MiB [measured={}], usable discrete VRAM: {} MiB)",
            model_path.display(),
            budget.total_mib(),
            hw.ram_available_mb,
            hw.ram_available_measured,
            hw.usable_discrete_vram_mb()
        );
    }

    let file_weight_mb = meta.len().div_ceil(1024 * 1024);
    if file_weight_mb >= 128 {
        let discrete_vram_mb = if hw.preferred_backend().is_gpu() {
            hw.usable_discrete_vram_mb()
        } else {
            0
        };
        let usable_mem_mb = if hw.ram_available_measured {
            hw.ram_available_mb.max(discrete_vram_mb)
        } else {
            discrete_vram_mb
        };
        let min_weight_budget_mb = file_weight_mb.saturating_add(128);
        if usable_mem_mb < min_weight_budget_mb {
            bail!(
                "insufficient measured available RAM/VRAM to load `{alias}` ({}): measured weight bytes + runtime safety reserve ({min_weight_budget_mb} MiB) exceed available memory ({usable_mem_mb} MiB)",
                model_path.display()
            );
        }
    }

    if in_process_rust
        && hw.preferred_backend().is_gpu()
        && hw.primary_gpu().is_some_and(|g| !g.unified_memory)
    {
        if !hw.ram_available_measured {
            bail!(
                "refusing in-process native startup for `{alias}` ({}): host available RAM is unmeasured for host-resident KV cache + scratch",
                model_path.display()
            );
        }
        let host_resident_mib = budget
            .kv_cache_bytes
            .saturating_add(budget.compute_scratch_bytes)
            .div_ceil(1024 * 1024)
            .saturating_add(256);
        let safe_host_ram_mib = hw.ram_available_mb.saturating_mul(9) / 10;
        if host_resident_mib > safe_host_ram_mib {
            bail!(
                "insufficient measured host RAM for in-process native KV cache + compute scratch of `{alias}` ({}) at ctx={effective_ctx}: requires {host_resident_mib} MiB host RAM, safe available limit is {safe_host_ram_mib} MiB ({} MiB measured)",
                model_path.display(),
                hw.ram_available_mb
            );
        }
    }

    Ok(pf)
}

pub(crate) fn verify_measured_gguf_budget_fits_live_hardware(
    model_path: &Path,
    alias: &str,
    effective_ctx: usize,
    kv_override: Option<crate::engine::KvPrecision>,
    in_process_rust: bool,
) -> Result<crate::engine::GgufPreflight> {
    let hw = crate::engine::hardware_probe::try_probe_hardware()?;
    verify_measured_gguf_budget_fits_hardware_profile(
        model_path,
        alias,
        effective_ctx,
        kv_override,
        in_process_rust,
        &hw,
    )
}

/// Verify measured on-disk GGUF geometry against `hw`, unlinking `newly_staged_weight`
/// if the newly downloaded `.gguf` fails verification (`P1 #6a` rollback guarantee).
pub(crate) fn verify_and_rollback_staged_boot_gguf_with_profile(
    model_path: &Path,
    newly_staged_weight: Option<&Path>,
    alias: &str,
    effective_ctx: usize,
    kv_override: Option<crate::engine::KvPrecision>,
    in_process_rust: bool,
    hw: &crate::engine::HardwareProfile,
) -> Result<crate::engine::GgufPreflight> {
    match verify_measured_gguf_budget_fits_hardware_profile(
        model_path,
        alias,
        effective_ctx,
        kv_override,
        in_process_rust,
        hw,
    ) {
        Ok(pf) => Ok(pf),
        Err(err) => {
            if let Some(staged) = newly_staged_weight {
                if let Ok(meta) = std::fs::symlink_metadata(staged) {
                    if !meta.file_type().is_symlink() && meta.file_type().is_file() {
                        let _ = std::fs::remove_file(staged);
                    }
                }
            }
            Err(err)
        }
    }
}

pub(crate) async fn spawn_native_boot_server_with_options(
    model_path: &Path,
    alias: &str,
    target_port: u16,
    effective_ctx: usize,
    context_explicit: bool,
    explicit_kv: Option<crate::engine::KvPrecision>,
    explicit_device: Option<crate::engine::ComputeDevicePreference>,
) -> Result<String> {
    shutdown_native_boot_server_async().await;
    let env_kv = std::env::var("SELFWARE_KV_PRECISION").ok();
    let kv_override =
        resolve_boot_kv_override(alias, effective_ctx, explicit_kv, env_kv.as_deref());
    // Live startup measured GGUF header + KV cache + weight capacity gate (`P1 #6a`):
    // always inspect the real on-disk `.gguf` header and enforce `preflight_budget_fits_hardware`
    // against measured host RAM/VRAM before opening model weights.
    let _verified_preflight = verify_measured_gguf_budget_fits_live_hardware(
        model_path,
        alias,
        effective_ctx,
        kv_override,
        true,
    )?;
    let path_owned = model_path.to_path_buf();
    let server_config = resolve_native_boot_server_config_from(|k| std::env::var(k).ok());
    let engine = tokio::task::spawn_blocking(move || -> Result<Box<dyn crate::engine::NativeCausalModel>> {
        let _dev_lock = explicit_device.map(|_| {
            ENGINE_DEVICE_ENV_LOCK
                .lock()
                .unwrap_or_else(|poisoned| poisoned.into_inner())
        });
        let _dev_guard = explicit_device.map(ScopedEngineDeviceGuard::set);
        let pf = crate::engine::inspect_gguf_file(&path_owned)?;
        match pf.architecture.trim().to_ascii_lowercase().as_str() {
            "gemma3" => Ok(Box::new(crate::engine::NativeGemma3Engine::load_with_kv_opts(
                &path_owned,
                effective_ctx,
                kv_override,
                context_explicit,
            )?)),
            "lfm3" => Ok(Box::new(crate::engine::NativeLfm3Engine::load_with_kv_opts(
                &path_owned,
                effective_ctx,
                kv_override,
                context_explicit,
            )?)),
            "qwen35" => Ok(Box::new(crate::engine::NativeBonsaiEngine::load_with_kv_opts(
                &path_owned,
                effective_ctx,
                kv_override,
                context_explicit,
            )?)),
            "inkling2_loop" | "inkling2" => Ok(Box::new(
                crate::engine::NativeInkling2Engine::load_with_kv_opts(
                    &path_owned,
                    effective_ctx,
                    kv_override,
                    context_explicit,
                )?,
            )),
            "llama" | "qwen2" | "qwen3" | "mistral" => Ok(Box::new(
                crate::engine::NativeLlamaEngine::load_with_kv_opts(
                    &path_owned,
                    effective_ctx,
                    kv_override,
                    context_explicit,
                )?,
            )),
            other => bail!(
                "GGUF architecture `{other}` is not yet supported by Selfware's pure-Rust in-process engine (supported: gemma3, lfm3, qwen35, inkling2_loop, llama, qwen2, qwen3, mistral)"
            ),
        }
    })
    .await
    .context("in-process pure-Rust engine loader task panicked")??;

    let actual_ctx = engine.max_context();
    if actual_ctx < effective_ctx {
        tracing::warn!(
            alias = %alias,
            requested_ctx = effective_ctx,
            actual_ctx,
            "In-process native boot server auto-capped context window to fit host RAM"
        );
    }
    let handle = crate::engine::spawn_native_openai_server_with_config(
        engine,
        "127.0.0.1",
        target_port,
        server_config,
    )
    .await?;
    handle.register_model_alias(alias);
    if let Some(stem) = model_path.file_stem().and_then(|s| s.to_str()) {
        handle.register_model_alias(stem);
    }
    if let Some(fname) = model_path.file_name().and_then(|s| s.to_str()) {
        handle.register_model_alias(fname);
    }
    let bound_port = handle.port();
    let base_url = handle.base_url();
    if let Ok(mut slot) = background_native_server_slot().lock() {
        *slot = Some(NativeBootServerGuard {
            handle,
            alias: alias.to_string(),
            ctx_size: actual_ctx,
            model_path: model_path.to_path_buf(),
        });
    }
    BACKGROUND_NATIVE_PORT.store(bound_port, std::sync::atomic::Ordering::SeqCst);
    set_active_boot_server_kind(Some(crate::engine::EngineKind::InProcessRust));
    Ok(base_url)
}

/// Start a managed background neural server for an explicit verified local `.gguf`
/// file path (for HF Hub / non-cohort GGUF upgrades), using the in-process pure-Rust
/// engine when supported or falling back to external `llama-server`.
pub async fn ensure_background_boot_server_for_local_gguf(
    model_path: &Path,
    alias: &str,
    ctx_size: Option<usize>,
    context_explicit: bool,
    kv_override: Option<crate::engine::KvPrecision>,
) -> Result<String> {
    if ctx_size == Some(0) {
        bail!("requested boot server context_length must be > 0 (got 0)");
    }
    if let Ok(meta) = std::fs::symlink_metadata(model_path) {
        if meta.file_type().is_symlink() {
            bail!(
                "refusing symlinked GGUF model path at {}",
                model_path.display()
            );
        }
    }
    shutdown_native_boot_server_async().await;
    shutdown_background_boot_server();
    if embedded_stub_port() != 0 {
        shutdown_embedded_functiongemma_server();
    }

    let pf_peek = crate::engine::inspect_gguf_file(model_path)
        .with_context(|| format!("inspecting GGUF {}", model_path.display()))?;
    let effective_ctx = ctx_size
        .filter(|&c| c > 0)
        .unwrap_or_else(|| (pf_peek.context_length as usize).clamp(2048, 65536));
    let target_port = find_available_boot_port().unwrap_or(SERVER_PORT);
    let arch_supported = is_natively_supported_architecture(&pf_peek.architecture);
    let force_native = env_flag_enabled("SELFWARE_NATIVE_ENGINE");

    if force_native && !arch_supported {
        bail!(
            "SELFWARE_NATIVE_ENGINE=1 requested, but `{alias}` (architecture `{}`) is not yet supported by Selfware's pure-Rust in-process engine (supported: gemma3, lfm3, qwen35, inkling2_loop, llama, qwen2, qwen3, mistral)",
            pf_peek.architecture
        );
    }

    let env_kv = std::env::var("SELFWARE_KV_PRECISION").ok();
    let effective_kv =
        resolve_boot_kv_override(alias, effective_ctx, kv_override, env_kv.as_deref());
    let _pf = verify_measured_gguf_budget_fits_live_hardware(
        model_path,
        alias,
        effective_ctx,
        effective_kv,
        arch_supported,
    )?;

    if arch_supported {
        let base_url = spawn_native_boot_server_with_options(
            model_path,
            alias,
            target_port,
            effective_ctx,
            context_explicit,
            kv_override,
            None,
        )
        .await?;
        return Ok(base_url);
    }

    let bin = ensure_llama_server(&boot_dir()).await?;
    let args = build_server_args_with_context(model_path, alias, target_port, effective_ctx);
    let guard = spawn_server_with_args_and_provenance(
        &bin,
        alias,
        target_port,
        effective_ctx,
        context_explicit,
        &args,
        &[],
    )
    .await?;
    let base_url = guard.base_url();
    if let Ok(mut slot) = background_server_slot().lock() {
        *slot = Some(guard);
    }
    set_active_boot_server_kind(Some(crate::engine::EngineKind::ManagedLlamaUpstream));
    Ok(base_url)
}

/// Ensure a real neural local server (Selfware's built-in pure-Rust in-process
/// engine [`EngineKind::InProcessRust`](crate::engine::EngineKind::InProcessRust)
/// by default, or optional external `llama-server`) is running for the requested
/// `model_id` and `ctx_size` (`65536` / 64k, `131072` / 128k, `262144` / 256k).
///
/// Self-contained pure-Rust default:
/// - For all natively supported cohort architectures (`gemma3`, `lfm3`,
///   `qwen35`, `inkling2_loop`, `llama`, `qwen2`, `qwen3`, `mistral`), boots
///   the pure-Rust in-process engine directly
///   via [`crate::engine::spawn_native_openai_server_with_config`] with
///   multi-turn prefix caching enabled (`SELFWARE_PREFIX_CACHE=0` to disable),
///   auto/override KV precision (`SELFWARE_KV_PRECISION`), and records
///   `EngineKind::InProcessRust` — requiring ZERO external `llama-server`
///   downloads or binaries.
/// - Set `SELFWARE_USE_LLAMA_SERVER=1` or `SELFWARE_FORCE_LLAMA_DOWNLOAD=1` to
///   opt into external `llama-server` execution instead.
///
/// Honest failure semantics (`AGENTS.md` Rule 3): if downloading/verifying the
/// model, fetching the runtime pack, or spawning the neural server fails, this
/// function returns `Err` instead of silently masking the failure behind the
/// non-neural `StubHarness` (unless `SELFWARE_EMBEDDED_FUNCTIONGEMMA=1` was
/// explicitly requested). Interactive cold-start callers that want an explicit
/// offline fallback must invoke [`ensure_embedded_functiongemma_server`] directly.
pub async fn ensure_background_boot_server_for_model_with_context(
    model_id: Option<&str>,
    ctx_size: Option<usize>,
) -> Result<String> {
    let env_explicit = std::env::var("SELFWARE_CONTEXT_LENGTH")
        .ok()
        .is_some_and(|v| !v.trim().is_empty());
    ensure_background_boot_server_for_model_with_context_provenance(
        model_id,
        ctx_size,
        env_explicit,
    )
    .await
}

pub async fn ensure_background_boot_server_for_model_with_context_provenance(
    model_id: Option<&str>,
    ctx_size: Option<usize>,
    context_explicit: bool,
) -> Result<String> {
    if ctx_size == Some(0) {
        bail!("requested boot server context_length must be > 0 (got 0)");
    }
    let target_ctx = resolve_boot_model_context(model_id, ctx_size);
    let requested_alias = model_id.map(str::trim).filter(|s| !s.is_empty());
    let force_native = env_flag_enabled("SELFWARE_NATIVE_ENGINE");
    let force_llama_download = env_flag_enabled("SELFWARE_FORCE_LLAMA_DOWNLOAD");
    let prefer_external_llama = force_llama_download || should_prefer_external_llama_server();

    let existing_native_info = background_native_server_slot()
        .lock()
        .ok()
        .and_then(|slot| {
            slot.as_ref()
                .map(|g| (g.handle.port(), g.alias.clone(), g.ctx_size))
        });
    if let Some((native_port, native_alias, native_ctx)) = existing_native_info {
        if (!prefer_external_llama || force_native)
            && is_boot_server_healthy_for_model(native_port, Some(&native_alias)).await
        {
            let alias_mismatch =
                requested_alias.is_some_and(|req| !native_alias.eq_ignore_ascii_case(req));
            let ctx_mismatch =
                (requested_alias.is_some() || ctx_size.is_some()) && native_ctx != target_ctx;
            if !alias_mismatch && !ctx_mismatch {
                set_active_boot_server_kind(Some(crate::engine::EngineKind::InProcessRust));
                return Ok(format!("http://127.0.0.1:{}/v1", native_port));
            }
        }
        shutdown_native_boot_server_async().await;
        set_active_boot_server_kind(None);
    }

    let existing_guard_info = background_server_slot()
        .lock()
        .ok()
        .and_then(|slot| slot.as_ref().map(|g| (g.port, g.alias.clone(), g.ctx_size)));

    if let Some((guard_port, guard_alias, guard_ctx)) = existing_guard_info {
        if !force_native && is_boot_server_healthy_for_model(guard_port, Some(&guard_alias)).await {
            let alias_mismatch =
                requested_alias.is_some_and(|req| !guard_alias.eq_ignore_ascii_case(req));
            let ctx_mismatch =
                (requested_alias.is_some() || ctx_size.is_some()) && guard_ctx != target_ctx;
            if !alias_mismatch && !ctx_mismatch {
                return Ok(format!("http://127.0.0.1:{}/v1", guard_port));
            }
        }
        shutdown_background_boot_server();
    } else if !force_native
        && requested_alias.is_none()
        && ctx_size.is_none()
        && is_boot_server_healthy(SERVER_PORT).await
    {
        return Ok(format!("http://127.0.0.1:{}/v1", SERVER_PORT));
    }

    let force_embedded = env_flag_enabled("SELFWARE_EMBEDDED_FUNCTIONGEMMA");
    if force_embedded {
        return ensure_embedded_functiongemma_server().await;
    }

    // Free any active in-process StubHarness listener before binding a real neural server.
    if embedded_stub_port() != 0 {
        shutdown_embedded_functiongemma_server();
    }

    let native_result: Result<(String, crate::engine::EngineKind)> = async {
        let env_boot_model = std::env::var("SELFWARE_BOOT_MODEL").ok();
        let env_is_explicit_gguf = env_boot_model
            .as_deref()
            .is_some_and(is_explicit_custom_boot_gguf_override);
        let effective_spec = model_id.and_then(find_boot_model_spec).or_else(|| {
            if env_is_explicit_gguf {
                None
            } else {
                env_boot_model.as_deref().and_then(find_boot_model_spec)
            }
        });
        let mut newly_staged_boot_weight: Option<PathBuf> = None;
        let (model_path, spec_id) = if let Some(spec) = effective_spec {
            let boot_cache_dir = boot_dir();
            let candidate_dest = boot_cache_dir.join(spec.file_name);
            let existed_before = verify_model_file_spec(&candidate_dest, spec).unwrap_or(false);
            let resolved = ensure_pinned_model_spec(&boot_cache_dir, spec).await?;
            if !existed_before && resolved == candidate_dest {
                newly_staged_boot_weight = Some(resolved.clone());
            }
            (resolved, spec.id)
        } else {
            let boot_cache_dir = boot_dir();
            let exe_dir = std::env::current_exe()
                .ok()
                .and_then(|p| p.parent().map(Path::to_path_buf));
            let cwd = std::env::current_dir().ok();
            let allow_repo_fallback = is_default_boot_dir_without_env_override(&boot_cache_dir);
            let staged_or_override = match resolve_boot_assistant_override_or_staged(
                &boot_cache_dir,
                env_boot_model.as_deref(),
                exe_dir.as_deref(),
                cwd.as_deref(),
                allow_repo_fallback,
            )? {
                Some(path) => Some(path),
                None if allow_repo_fallback && !env_is_explicit_gguf => {
                    resolve_manifest_staged_finetuned_boot_model()?
                }
                None => None,
            };
            if let Some(resolved) = staged_or_override {
                (resolved, SHIPPED_BOOT_MODEL_ID)
            } else if let Some(bundled) = find_bundled_model() {
                let id = verify_any_boot_model_file(&bundled)
                    .ok()
                    .flatten()
                    .map(|s| s.id)
                    .unwrap_or(SERVER_ALIAS);
                (bundled, id)
            } else {
                let spec = shipped_boot_model_spec();
                let candidate_dest = boot_cache_dir.join(spec.file_name);
                let existed_before = verify_model_file_spec(&candidate_dest, spec).unwrap_or(false);
                let resolved = ensure_pinned_model_spec(&boot_cache_dir, spec).await?;
                if !existed_before && resolved == candidate_dest {
                    newly_staged_boot_weight = Some(resolved.clone());
                }
                (resolved, spec.id)
            }
        };
        let alias = requested_alias.unwrap_or(spec_id);
        let effective_ctx = resolve_boot_model_context(Some(alias), ctx_size);
        let target_port = find_available_boot_port().unwrap_or(SERVER_PORT);

        let inspected_pf = match crate::engine::inspect_gguf_file(&model_path) {
            Ok(pf) => pf,
            Err(err) => {
                if let Some(ref staged) = newly_staged_boot_weight {
                    if let Ok(meta) = std::fs::symlink_metadata(staged) {
                        if !meta.file_type().is_symlink() && meta.file_type().is_file() {
                            let _ = std::fs::remove_file(staged);
                        }
                    }
                }
                return Err(err.context(format!(
                    "post-download GGUF header verification failed for `{alias}` ({})",
                    model_path.display()
                )));
            }
        };
        let gguf_arch = Some(inspected_pf.architecture.clone());
        let arch_supported = is_natively_supported_architecture(&inspected_pf.architecture);

        if force_native && !arch_supported {
            bail!(
                "SELFWARE_NATIVE_ENGINE=1 requested, but `{alias}` (architecture `{}`) is not yet supported by Selfware's pure-Rust in-process engine (supported: gemma3, lfm3, qwen35, inkling2_loop, llama, qwen2, qwen3, mistral)",
                gguf_arch.as_deref().unwrap_or("unknown")
            );
        }

        let has_external_llama = find_llama_server().is_some();
        let use_in_process_rust = should_use_in_process_rust_boot(
            force_native,
            prefer_external_llama,
            has_external_llama,
            arch_supported,
        );
        let live_hw = crate::engine::hardware_probe::try_probe_hardware()?;
        let env_kv = std::env::var("SELFWARE_KV_PRECISION").ok();
        let kv_override = resolve_boot_kv_override(alias, effective_ctx, None, env_kv.as_deref());
        verify_and_rollback_staged_boot_gguf_with_profile(
            &model_path,
            newly_staged_boot_weight.as_deref(),
            alias,
            effective_ctx,
            kv_override,
            use_in_process_rust,
            &live_hw,
        )?;

        if use_in_process_rust {
            let base_url = spawn_native_boot_server_with_provenance(
                &model_path,
                alias,
                target_port,
                effective_ctx,
                context_explicit,
            )
            .await?;
            return Ok((base_url, crate::engine::EngineKind::InProcessRust));
        }

        // Route Tier 3 (Bonsai PTQ1_0) and Tier 4 (Inkling-2-Mini) through the
        // hardware-aware cohort execution planner (selects PrismML fork for
        // PTQ1_0 ID 143, enforces -np 1 --min-p 0 or bounded SWA LLAMA_ARG_SWA_FULL=0,
        // and preserves GPU env vars safely).
        let is_tier3_or_tier4 =
            spec_id == BONSAI_27B_MODEL_ID || spec_id == INKLING_2_MINI_MODEL_ID;
        let hw = crate::engine::probe_hardware();
        let (server_bin, server_args, extra_env, engine_kind) = if is_tier3_or_tier4 {
            let preflight = Some(crate::engine::inspect_gguf_file(&model_path)?);
            let plan = crate::engine::plan_cohort_execution(
                alias,
                &model_path,
                target_port,
                effective_ctx,
                &hw,
                preflight.as_ref(),
                false,
            )?;
            let plan_arg_ctx =
                extract_launched_context_from_args(Path::new("llama-server"), &plan.server_args)?;
            let fit_ctx = plan_arg_ctx
                .unwrap_or(plan.context_length)
                .max(plan.context_length)
                .max(effective_ctx);
            validate_external_llama_server_ram_fit_for_hardware(
                &hw,
                alias,
                preflight.as_ref(),
                fit_ctx,
                plan.gpu_layers > 0,
            )?;
            if fit_ctx > effective_ctx {
                bail!(
                    "planned context window ({fit_ctx}) for `{alias}` exceeds requested context_length ({effective_ctx})"
                );
            }
            let bin_res = if let Some(pack) = plan.runtime_pack.as_ref() {
                crate::engine::ensure_runtime_pack(&boot_dir(), pack).await
            } else {
                ensure_llama_server(&boot_dir()).await
            };
            let bin = match bin_res {
                Ok(bin) => bin,
                Err(_) if arch_supported => {
                    let base_url = spawn_native_boot_server_with_provenance(
                        &model_path,
                        alias,
                        target_port,
                        effective_ctx,
                        context_explicit,
                    )
                    .await?;
                    return Ok((base_url, crate::engine::EngineKind::InProcessRust));
                }
                Err(err) => return Err(err),
            };
            let kind = match plan.family {
                crate::engine::RuntimeFamily::LlamaPrism => {
                    crate::engine::EngineKind::ManagedLlamaPrism
                }
                crate::engine::RuntimeFamily::StrataInkling => {
                    crate::engine::EngineKind::ManagedStrataInkling
                }
                crate::engine::RuntimeFamily::LlamaUpstream => {
                    crate::engine::EngineKind::ManagedLlamaUpstream
                }
            };
            (bin, plan.server_args, plan.extra_env, kind)
        } else {
            let preflight = Some(crate::engine::inspect_gguf_file(&model_path)?);
            let args =
                build_server_args_with_context(&model_path, alias, target_port, effective_ctx);
            let arg_ctx = extract_launched_context_from_args(Path::new("llama-server"), &args)?;
            let fit_ctx = arg_ctx.unwrap_or(effective_ctx).max(effective_ctx);
            validate_external_llama_server_ram_fit_for_hardware(
                &hw,
                alias,
                preflight.as_ref(),
                fit_ctx,
                false,
            )?;
            if fit_ctx > effective_ctx {
                bail!(
                    "server argv context window ({fit_ctx}) for `{alias}` exceeds requested context_length ({effective_ctx})"
                );
            }
            let bin = match ensure_llama_server(&boot_dir()).await {
                Ok(bin) => bin,
                Err(_) if arch_supported => {
                    let base_url = spawn_native_boot_server_with_provenance(
                        &model_path,
                        alias,
                        target_port,
                        effective_ctx,
                        context_explicit,
                    )
                    .await?;
                    return Ok((base_url, crate::engine::EngineKind::InProcessRust));
                }
                Err(err) => return Err(err),
            };
            (
                bin,
                args,
                Vec::new(),
                crate::engine::EngineKind::ManagedLlamaUpstream,
            )
        };

        let guard = match spawn_server_with_args_and_provenance(
            &server_bin,
            alias,
            target_port,
            effective_ctx,
            context_explicit,
            &server_args,
            &extra_env,
        )
        .await
        {
            Ok(guard) => guard,
            Err(_) if arch_supported => {
                let base_url = spawn_native_boot_server_with_provenance(
                    &model_path,
                    alias,
                    target_port,
                    effective_ctx,
                    context_explicit,
                )
                .await?;
                return Ok((base_url, crate::engine::EngineKind::InProcessRust));
            }
            Err(err) => return Err(err),
        };
        let base_url = guard.base_url();
        if let Ok(mut slot) = background_server_slot().lock() {
            *slot = Some(guard);
        }
        Ok((base_url, engine_kind))
    }
    .await;

    match native_result {
        Ok((url, kind)) => {
            set_active_boot_server_kind(Some(kind));
            Ok(url)
        }
        Err(err) => {
            set_active_boot_server_kind(None);
            Err(err)
        }
    }
}

/// Honest typed outcome of terminating managed boot inference servers
/// (`LlamaServerGuard` process group and/or in-process `NativeBootServerGuard`,
/// `AGENTS.md` Rule 3).
#[derive(Debug, Clone, PartialEq, Eq, serde::Serialize, serde::Deserialize)]
pub enum LlamaShutdownOutcome {
    /// No managed neural boot server (`LlamaServerGuard` or `NativeBootServerGuard`) was active.
    NoActiveServer,
    /// In-process pure-Rust `NativeServerHandle` drained and joined cleanly.
    NativeServerClean,
    /// Process-group leader was reaped AND bounded post-reap `killpg(pgid, None)` confirmed
    /// `ESRCH` (zero surviving processes remain in `pgid`).
    GroupVerifiedEmpty,
    /// Process-group leader was reaped, but OS-level empty-process-group verification is not
    /// available on this platform (e.g. non-Unix without POSIX `killpg(pgid, 0)`).
    LeaderReapedGroupUnverified,
    /// In-process native model worker thread panicked or exited abnormally.
    NativeWorkerFaulted { message: String },
    /// Process-group leader was reaped, but bounded post-reap `killpg(pgid, None)` detected one
    /// or more surviving members still holding `pgid` open.
    GroupSurvivorsRemain { pgid: u32 },
    /// In-process native server join timed out and detached its worker thread/listener.
    NativeTimedOutDetached { timeout_ms: u64 },
    /// Bounded wait expired before the `llama-server` process-group leader could be reaped.
    TimedOutDetached { pid: u32 },
}

impl LlamaShutdownOutcome {
    /// Returns `true` ONLY when shutdown completed without fault/timeout AND
    /// (for a Unix `llama-server` process group) post-reap `killpg(pgid, None)`
    /// actually confirmed `ESRCH`. Never claims clean for unverified process groups!
    pub const fn is_clean(&self) -> bool {
        matches!(
            self,
            Self::NoActiveServer | Self::NativeServerClean | Self::GroupVerifiedEmpty
        )
    }

    /// Returns `true` strictly when a Unix process group was actively checked
    /// post-reap via `killpg(pgid, None)` and confirmed `ESRCH` (zero survivors).
    pub const fn survivors_verified(&self) -> bool {
        matches!(self, Self::GroupVerifiedEmpty)
    }

    /// Returns `true` ONLY for genuine fault, survivor-leak, or detached-timeout
    /// shutdown outcomes (excluding `LeaderReapedGroupUnverified` on platforms
    /// without POSIX `killpg(pgid, 0)` so normal Windows teardowns do not poison
    /// process-global sticky shutdown state).
    pub const fn is_degraded_fault_or_leak(&self) -> bool {
        matches!(
            self,
            Self::NativeWorkerFaulted { .. }
                | Self::GroupSurvivorsRemain { .. }
                | Self::NativeTimedOutDetached { .. }
                | Self::TimedOutDetached { .. }
        )
    }

    /// Machine-readable snake_case status tag naming only what was verified (`AGENTS.md` Rule 3).
    pub const fn status_str(&self) -> &'static str {
        match self {
            Self::NoActiveServer => "no_active_server",
            Self::NativeServerClean => "native_server_clean",
            Self::GroupVerifiedEmpty => "group_verified_empty",
            Self::LeaderReapedGroupUnverified => "leader_reaped_group_unverified",
            Self::NativeWorkerFaulted { .. } => "native_worker_faulted",
            Self::GroupSurvivorsRemain { .. } => "group_survivors_remain",
            Self::NativeTimedOutDetached { .. } => "native_timed_out_detached",
            Self::TimedOutDetached { .. } => "timed_out_detached",
        }
    }

    /// Monotonic severity rank for worst-outcome aggregation across boot server shutdowns.
    pub const fn severity_rank(&self) -> u8 {
        match self {
            Self::NoActiveServer => 0,
            Self::NativeServerClean => 1,
            Self::GroupVerifiedEmpty => 2,
            Self::LeaderReapedGroupUnverified => 3,
            Self::NativeWorkerFaulted { .. } => 4,
            Self::GroupSurvivorsRemain { .. } => 5,
            Self::NativeTimedOutDetached { .. } => 6,
            Self::TimedOutDetached { .. } => 7,
        }
    }

    /// Return whichever shutdown outcome is more severe (`TimedOutDetached` >
    /// `NativeTimedOutDetached` > `GroupSurvivorsRemain` > `NativeWorkerFaulted` >
    /// `LeaderReapedGroupUnverified` > `GroupVerifiedEmpty` > `NativeServerClean` >
    /// `NoActiveServer`).
    pub fn aggregate_worst(self, other: Self) -> Self {
        if other.severity_rank() > self.severity_rank() {
            other
        } else {
            self
        }
    }

    /// Aggregate an iterator of [`LlamaShutdownOutcome`] values, preserving the
    /// worst degraded outcome (`None` if no outcomes were supplied).
    pub fn aggregate_outcomes<I: IntoIterator<Item = Self>>(outcomes: I) -> Option<Self> {
        let mut acc: Option<Self> = None;
        for item in outcomes {
            acc = Some(match acc {
                Some(prev) => prev.aggregate_worst(item),
                None => item,
            });
        }
        acc
    }

    /// Convert an in-process [`crate::engine::NativeServerShutdownOutcome`] into
    /// the unified [`LlamaShutdownOutcome`] lattice without dropping degraded states.
    pub fn from_native(outcome: crate::engine::NativeServerShutdownOutcome) -> Self {
        match outcome {
            crate::engine::NativeServerShutdownOutcome::Clean
            | crate::engine::NativeServerShutdownOutcome::AlreadyStopped => Self::NativeServerClean,
            crate::engine::NativeServerShutdownOutcome::WorkerFaulted { message } => {
                Self::NativeWorkerFaulted { message }
            }
            crate::engine::NativeServerShutdownOutcome::TimedOutDetached { timeout_ms } => {
                Self::NativeTimedOutDetached { timeout_ms }
            }
        }
    }
}

/// Descendant-safe `<bin> --version` probe running in `process_group(0)` with a
/// hard timeout, output cap, and unconditional `killpg(SIGKILL)` cleanup so
/// forked descendants can never outlive a `--version` check.
pub fn probe_llama_binary_version_bounded(bin: &Path, timeout: Duration) -> Option<String> {
    use crate::safety::process_env::SanitizedEnvExt;
    if validate_safe_host_target_path(bin).is_err() || !is_regular_non_symlink_file(bin) {
        return None;
    }
    let mut cmd = Command::new(bin);
    cmd.sanitized_gpu_env().arg("--version");
    let out = crate::tools::process_guard::std_output_bounded_in_process_group(
        &mut cmd,
        timeout,
        64 * 1024,
    )
    .ok()?;
    let combined = format!(
        "{}\n{}",
        String::from_utf8_lossy(&out.stdout),
        String::from_utf8_lossy(&out.stderr)
    );
    let trimmed = combined.trim();
    (!trimmed.is_empty()).then(|| trimmed.to_string())
}

fn shutdown_native_guard_blocking(guard: NativeBootServerGuard) -> LlamaShutdownOutcome {
    let alias = guard.alias;
    let handle = guard.handle;
    let join_res = std::thread::Builder::new()
        .name("selfware-boot-native-shutdown".to_string())
        .spawn(move || {
            match tokio::runtime::Builder::new_current_thread()
                .enable_all()
                .build()
            {
                Ok(rt) => {
                    rt.block_on(handle.shutdown_with_timeout(LLAMA_SERVER_SHUTDOWN_WAIT_TIMEOUT))
                }
                Err(err) => crate::engine::NativeServerShutdownOutcome::WorkerFaulted {
                    message: format!(
                        "failed to build tokio runtime for native boot server shutdown: {err}"
                    ),
                },
            }
        });
    let native_outcome = match join_res {
        Ok(th) => match th.join() {
            Ok(outcome) => outcome,
            Err(_) => crate::engine::NativeServerShutdownOutcome::WorkerFaulted {
                message: "native boot server shutdown helper thread panicked".to_string(),
            },
        },
        Err(err) => crate::engine::NativeServerShutdownOutcome::WorkerFaulted {
            message: format!("failed to spawn native boot server shutdown thread: {err}"),
        },
    };
    if !native_outcome.is_clean() {
        tracing::warn!(
            alias = %alias,
            ?native_outcome,
            "background native boot server shutdown did not complete cleanly"
        );
    }
    LlamaShutdownOutcome::from_native(native_outcome)
}

/// Shut down any active managed background boot servers (`LlamaServerGuard` and/or
/// in-process `NativeBootServerGuard`), aggregating the worst-severity outcome
/// across all active or pending degraded shutdowns (`P1 #6d`).
pub fn try_shutdown_background_boot_server() -> Option<LlamaShutdownOutcome> {
    let mut outcomes = Vec::new();
    if let Some(mutex) = BACKGROUND_BOOT_SERVER.get() {
        if let Ok(mut slot) = mutex.lock() {
            if let Some(guard) = slot.take() {
                let outcome = guard.shutdown();
                match &outcome {
                    LlamaShutdownOutcome::TimedOutDetached { pid } => {
                        tracing::warn!(
                            pid,
                            "background llama-server process group timed out during shutdown and remains detached"
                        );
                    }
                    LlamaShutdownOutcome::GroupSurvivorsRemain { pgid } => {
                        tracing::warn!(
                            pgid,
                            "background llama-server leader reaped, but surviving process-group members remain"
                        );
                    }
                    _ => {}
                }
                record_degraded_boot_shutdown_outcome(&outcome);
                outcomes.push(outcome);
            }
        }
    }
    if let Some(guard) = take_native_boot_server() {
        let native_outcome = shutdown_native_guard_blocking(guard);
        record_degraded_boot_shutdown_outcome(&native_outcome);
        outcomes.push(native_outcome);
    }
    if let Ok(mut pending) = pending_native_shutdown_slot().lock() {
        if let Some(prev_degraded) = pending.take() {
            outcomes.push(prev_degraded);
        }
    }
    if let Ok(latched) = latched_degraded_boot_shutdown_slot().lock() {
        if let Some(ref sticky_degraded) = *latched {
            outcomes.push(sticky_degraded.clone());
        }
    }
    shutdown_embedded_functiongemma_server();
    set_active_boot_server_kind(None);
    LlamaShutdownOutcome::aggregate_outcomes(outcomes)
}

/// Async counterpart to [`shutdown_background_boot_server`] that awaits native
/// server drainage directly and aggregates worst-severity outcome across all
/// managed boot servers (`P1 #6d`).
pub async fn shutdown_all_boot_servers_async() -> LlamaShutdownOutcome {
    let native_part = shutdown_native_boot_server_async().await;
    let sync_part = try_shutdown_background_boot_server();
    LlamaShutdownOutcome::aggregate_outcomes(native_part.into_iter().chain(sync_part))
        .unwrap_or(LlamaShutdownOutcome::NoActiveServer)
}

/// Cleanly terminate any background `llama-server` child started by
/// [`ensure_background_boot_server`], any in-process pure-Rust neural server
/// (`EngineKind::InProcessRust`), AND any in-process `StubHarness` TCP
/// listener started by [`ensure_embedded_functiongemma_server`], resetting
/// `EMBEDDED_FUNCTIONGEMMA_PORT` and `BACKGROUND_NATIVE_PORT` to `0`.
pub fn shutdown_background_boot_server() -> LlamaShutdownOutcome {
    try_shutdown_background_boot_server().unwrap_or(LlamaShutdownOutcome::NoActiveServer)
}

/// Running llama-server child. Killing on drop means a Ctrl-C or early return
/// never leaks a model server holding RAM.
///
/// Process-group safety invariant (`P1 #6.3`): `child` is spawned with
/// `process_group(0)` (`pgid == child.id()`). While `!leader_reaped`, the OS
/// kernel reserves `child.id()` in the process table (even if the leader
/// already exited into zombie state), guaranteeing `pgid` can NEVER be recycled
/// to an unrelated process. All `killpg` signals are sent strictly BEFORE
/// reaping `child`, and `leader_reaped` is latched immediately upon reaping so
/// no subsequent `shutdown` or `Drop` ever signals a potentially recycled PGID.
pub struct LlamaServerGuard {
    child: Child,
    terminated: bool,
    leader_reaped: bool,
    terminal_shutdown_outcome: Option<LlamaShutdownOutcome>,
    killpg_signals_sent: std::sync::atomic::AtomicUsize,
    pub port: u16,
    pub alias: String,
    pub ctx_size: usize,
    pub model_path: Option<PathBuf>,
}

#[cfg(unix)]
fn peek_child_exited_without_reap(pid: u32) -> bool {
    let raw_pid = pid as libc::id_t;
    if raw_pid == 0 {
        return false;
    }
    unsafe {
        let mut info: libc::siginfo_t = std::mem::zeroed();
        let rc = libc::waitid(
            libc::P_PID,
            raw_pid,
            &mut info,
            libc::WEXITED | libc::WNOWAIT | libc::WNOHANG,
        );
        rc == 0 && info.si_pid() != 0
    }
}

fn terminate_and_reap_llama_child_with_counter(
    child: &mut std::process::Child,
    timeout: Duration,
    killpg_counter: Option<&std::sync::atomic::AtomicUsize>,
) -> (LlamaShutdownOutcome, bool) {
    let deadline = std::time::Instant::now() + timeout;
    let pid = child.id();

    #[cfg(unix)]
    if let Some(pg) = crate::tools::process_guard::valid_child_pgid(pid) {
        use nix::sys::signal::{killpg, Signal};

        // 1. Deliver SIGTERM to `-pgid` while `child` is guaranteed unreaped
        //    (pinning `pgid` in the OS kernel against PID recycling).
        if let Some(counter) = killpg_counter {
            counter.fetch_add(1, std::sync::atomic::Ordering::SeqCst);
        }
        let _ = killpg(pg, Signal::SIGTERM);

        // 2. Poll leader exit via `waitid(WNOWAIT)` (never reaping yet!) during a
        //    brief grace window so `llama-server` can flush/exit cleanly.
        let grace = (timeout / 4).min(Duration::from_millis(150));
        let grace_deadline = (std::time::Instant::now() + grace).min(deadline);
        while std::time::Instant::now() < grace_deadline {
            if peek_child_exited_without_reap(pid) {
                break;
            }
            std::thread::sleep(Duration::from_millis(10));
        }

        // 3. Escalate SIGKILL to `-pgid` BEFORE reaping `child`, so even if
        //    the leader already exited early (zombie) while a forked background
        //    grandchild ignored SIGTERM, the kernel delivers uncatchable SIGKILL
        //    to every surviving member of `pgid` while `pgid` is still pinned!
        if let Some(counter) = killpg_counter {
            counter.fetch_add(1, std::sync::atomic::Ordering::SeqCst);
        }
        let _ = killpg(pg, Signal::SIGKILL);
    }

    #[cfg(not(unix))]
    {
        let _ = killpg_counter;
        let _ = child.kill();
    }

    // 4. Now — and ONLY now — reap the leader zombie.
    let remaining_for_leader = deadline.saturating_duration_since(std::time::Instant::now());
    let reaped = matches!(
        crate::tools::process_guard::wait_std_child_bounded(child, remaining_for_leader),
        Ok(Some(_))
    );
    if reaped {
        // 5. Bounded post-reap `killpg(pgid, None)` (`kill(-pgid, 0)`) check (`P1 #6e`):
        //    signal `0` sends zero OS signals while asking the kernel whether ANY process
        //    remains in `pgid`. We report `GroupVerifiedEmpty` ONLY when `ESRCH` is confirmed!
        let post_reap_window = deadline
            .saturating_duration_since(std::time::Instant::now())
            .clamp(Duration::from_millis(40), Duration::from_millis(250));
        let outcome = match crate::tools::process_guard::verify_process_group_empty_bounded(
            pid,
            post_reap_window,
        ) {
            crate::tools::process_guard::ProcessGroupEmptyProbe::VerifiedEmpty => {
                LlamaShutdownOutcome::GroupVerifiedEmpty
            }
            crate::tools::process_guard::ProcessGroupEmptyProbe::SurvivorsRemain { pgid } => {
                LlamaShutdownOutcome::GroupSurvivorsRemain { pgid }
            }
            crate::tools::process_guard::ProcessGroupEmptyProbe::Unverified => {
                LlamaShutdownOutcome::LeaderReapedGroupUnverified
            }
        };
        (outcome, true)
    } else {
        (LlamaShutdownOutcome::TimedOutDetached { pid }, false)
    }
}

#[cfg(all(test, unix))]
fn terminate_and_reap_llama_child(
    child: &mut std::process::Child,
    timeout: Duration,
) -> LlamaShutdownOutcome {
    terminate_and_reap_llama_child_with_counter(child, timeout, None).0
}

impl LlamaServerGuard {
    pub fn base_url(&self) -> String {
        format!("http://127.0.0.1:{}/v1", self.port)
    }

    /// Returns `true` once the process-group leader `Child` has been reaped and
    /// its PID/PGID released back to the OS kernel (`killpg` is permanently
    /// disabled once this returns `true`).
    pub const fn is_leader_reaped(&self) -> bool {
        self.leader_reaped
    }

    #[cfg(all(test, unix))]
    pub(crate) fn killpg_signal_count(&self) -> usize {
        self.killpg_signals_sent
            .load(std::sync::atomic::Ordering::SeqCst)
    }

    /// Explicitly terminate the `llama-server` process group and verify reaping
    /// within [`LLAMA_SERVER_SHUTDOWN_WAIT_TIMEOUT`].
    pub fn shutdown(self) -> LlamaShutdownOutcome {
        self.shutdown_with_timeout(LLAMA_SERVER_SHUTDOWN_WAIT_TIMEOUT)
    }

    /// Explicitly terminate the `llama-server` process group and verify reaping
    /// within `timeout`.
    pub fn shutdown_with_timeout(mut self, timeout: Duration) -> LlamaShutdownOutcome {
        self.shutdown_ref_with_timeout(timeout)
    }

    /// Return the latched terminal [`LlamaShutdownOutcome`] once `.shutdown*()`
    /// has executed at least once (`None` while still active).
    pub fn last_shutdown_outcome(&self) -> Option<&LlamaShutdownOutcome> {
        self.terminal_shutdown_outcome.as_ref()
    }

    /// Mutable-reference shutdown that kills the process group BEFORE reaping
    /// the leader zombie, verifies `killpg(pgid, None) == ESRCH` post-reap,
    /// and latches the terminal outcome so subsequent calls or `Drop` issue
    /// zero `killpg` signals and never lose degraded outcomes (`P1 #6d` / `#6e`).
    pub fn shutdown_ref_with_timeout(&mut self, timeout: Duration) -> LlamaShutdownOutcome {
        if let Some(ref outcome) = self.terminal_shutdown_outcome {
            self.terminated = true;
            return outcome.clone();
        }
        if self.leader_reaped {
            self.terminated = true;
            return LlamaShutdownOutcome::LeaderReapedGroupUnverified;
        }
        let (outcome, reaped) = terminate_and_reap_llama_child_with_counter(
            &mut self.child,
            timeout,
            Some(&self.killpg_signals_sent),
        );
        self.terminated = true;
        if reaped {
            self.leader_reaped = true;
        }
        self.terminal_shutdown_outcome = Some(outcome.clone());
        outcome
    }

    /// Check whether the leader process exited early during boot WITHOUT
    /// reaping it before killing any forked process-group descendants. If the
    /// leader has exited, kills `-pgid` while the zombie still pins `pgid`,
    /// then reaps `self.child` to return its `ExitStatus` and latches
    /// `leader_reaped = true`.
    fn take_early_exit_after_group_kill(
        &mut self,
    ) -> std::io::Result<Option<std::process::ExitStatus>> {
        if self.leader_reaped {
            return Ok(None);
        }
        #[cfg(unix)]
        {
            let pid = self.child.id();
            if !peek_child_exited_without_reap(pid) {
                return Ok(None);
            }
            if let Some(pg) = crate::tools::process_guard::valid_child_pgid(pid) {
                use nix::sys::signal::{killpg, Signal};
                self.killpg_signals_sent
                    .fetch_add(1, std::sync::atomic::Ordering::SeqCst);
                let _ = killpg(pg, Signal::SIGTERM);
                self.killpg_signals_sent
                    .fetch_add(1, std::sync::atomic::Ordering::SeqCst);
                let _ = killpg(pg, Signal::SIGKILL);
            }
            let status = self.child.try_wait()?;
            if status.is_some() {
                self.leader_reaped = true;
                self.terminated = true;
                let probe = crate::tools::process_guard::verify_process_group_empty_bounded(
                    pid,
                    Duration::from_millis(50),
                );
                self.terminal_shutdown_outcome = Some(match probe {
                    crate::tools::process_guard::ProcessGroupEmptyProbe::VerifiedEmpty => {
                        LlamaShutdownOutcome::GroupVerifiedEmpty
                    }
                    crate::tools::process_guard::ProcessGroupEmptyProbe::SurvivorsRemain {
                        pgid,
                    } => LlamaShutdownOutcome::GroupSurvivorsRemain { pgid },
                    crate::tools::process_guard::ProcessGroupEmptyProbe::Unverified => {
                        LlamaShutdownOutcome::LeaderReapedGroupUnverified
                    }
                });
            }
            Ok(status)
        }
        #[cfg(not(unix))]
        {
            let status = self.child.try_wait()?;
            if status.is_some() {
                self.leader_reaped = true;
                self.terminated = true;
                self.terminal_shutdown_outcome =
                    Some(LlamaShutdownOutcome::LeaderReapedGroupUnverified);
            }
            Ok(status)
        }
    }
}

impl Drop for LlamaServerGuard {
    fn drop(&mut self) {
        if !self.leader_reaped && !self.terminated {
            let outcome = self.shutdown_ref_with_timeout(LLAMA_SERVER_SHUTDOWN_WAIT_TIMEOUT);
            if let LlamaShutdownOutcome::TimedOutDetached { pid } = outcome {
                tracing::warn!(
                    pid,
                    alias = %self.alias,
                    port = self.port,
                    "llama-server process group timed out during drop shutdown and remains detached"
                );
            }
        }
    }
}

/// Spawn llama-server and wait until its `/health` answers (or the boot
/// timeout elapses). Stderr is captured to `boot_dir()/llama-server.stderr.log`
/// and surfaced on startup failure (`AGENTS.md` Rule 3).
pub async fn spawn_server(binary: &Path, model: &Path, port: u16) -> Result<LlamaServerGuard> {
    spawn_server_with_alias(binary, model, SERVER_ALIAS, port).await
}

/// Spawn llama-server with an explicit model alias and wait until `/health` answers.
pub async fn spawn_server_with_alias(
    binary: &Path,
    model: &Path,
    alias: &str,
    port: u16,
) -> Result<LlamaServerGuard> {
    let ctx_size = resolve_boot_model_context(Some(alias), None);
    spawn_server_with_context(binary, model, alias, port, ctx_size).await
}

/// Spawn llama-server with an explicit model alias and context window (`64k`, `128k`, `256k`)
/// and wait until `/health` answers.
pub async fn spawn_server_with_context(
    binary: &Path,
    model: &Path,
    alias: &str,
    port: u16,
    ctx_size: usize,
) -> Result<LlamaServerGuard> {
    if ctx_size == 0 {
        bail!(
            "cannot launch llama-server for `{alias}` with zero context window (`ctx_size == 0`)"
        );
    }
    let actual_port = if std::net::TcpListener::bind(("127.0.0.1", port)).is_ok() {
        port
    } else {
        find_available_boot_port().unwrap_or(port)
    };
    let args = build_server_args_with_context(model, alias, actual_port, ctx_size);
    spawn_server_with_args_and_provenance(binary, alias, actual_port, ctx_size, false, &args, &[])
        .await
}

/// Read the last `max_lines` non-empty lines from `log_path` (bounded to the
/// trailing 64 KiB) with secrets redacted for startup error diagnostics.
pub(crate) fn read_stderr_log_tail(log_path: &Path, max_lines: usize) -> Option<String> {
    use std::io::{Read, Seek, SeekFrom};

    if validate_safe_host_target_path(log_path).is_err() {
        return None;
    }
    let mut file = open_regular_read_nofollow(log_path).ok()?;
    let len = file.metadata().ok()?.len();
    let max_bytes: u64 = 64 * 1024;
    if len > max_bytes {
        let _ = file.seek(SeekFrom::End(-(max_bytes as i64)));
    }
    let mut raw = Vec::new();
    file.take(max_bytes).read_to_end(&mut raw).ok()?;
    let text = String::from_utf8_lossy(&raw);
    let tail: Vec<&str> = text
        .lines()
        .map(str::trim_end)
        .filter(|l| !l.trim().is_empty())
        .rev()
        .take(max_lines)
        .collect::<Vec<_>>()
        .into_iter()
        .rev()
        .collect();
    if tail.is_empty() {
        None
    } else {
        Some(crate::safety::redact::redact_secrets(&tail.join("\n")).into_owned())
    }
}

pub use super::check::windows_missing_dll_hint;

/// Format the error message when `llama-server` exits before becoming healthy,
/// appending the captured stderr tail and (when exit code matches Windows
/// `STATUS_DLL_NOT_FOUND` / `0xC0000135`) an actionable VC++ Redistributable hint.
pub(crate) fn format_llama_server_early_exit_error(
    status_display: &str,
    exit_code: Option<i32>,
    stderr_log_path: &Path,
    stderr_tail: Option<&str>,
) -> String {
    let stderr_note = match stderr_tail {
        Some(tail) => format!(
            "\nLast llama-server stderr ({}):\n{}",
            stderr_log_path.display(),
            tail
        ),
        None => format!(" (stderr log: {})", stderr_log_path.display()),
    };
    let dll_hint = windows_missing_dll_hint(exit_code)
        .map(|hint| format!("\nHint: {}", hint))
        .unwrap_or_default();
    format!(
        "llama-server exited during boot ({}) — run `selfware boot --check` for diagnostics{}{}",
        status_display, stderr_note, dll_hint
    )
}

pub(crate) fn required_external_llama_ram_mb(
    alias: &str,
    ctx_size: usize,
    preflight: Option<&crate::engine::GgufPreflight>,
) -> u64 {
    let lower = alias.trim().to_ascii_lowercase();
    let is_bonsai = lower.contains("bonsai")
        || lower.contains("ptq1")
        || preflight.is_some_and(crate::engine::GgufPreflight::requires_prism_runtime);
    let is_inkling = lower.contains("inkling")
        || preflight.is_some_and(crate::engine::GgufPreflight::is_inkling2_loop);

    let spec = find_boot_model_spec(alias);
    let base_req_mb = spec
        .map(|s| required_ram_mb_for_spec(s, ctx_size))
        .unwrap_or_else(|| {
            if is_inkling {
                10_900
            } else if is_bonsai {
                7_600
            } else {
                520
            }
        });

    let (calibrated_ctx_cap, extra_bytes_per_tok): (usize, u64) = match spec.map(|s| s.id) {
        Some("boot-assistant") => (FUNCTIONGEMMA_CTX_32K, 9 * 1024),
        Some("lfm3-1.7b-gsq-1gb" | "lfm3-1.7b-gsq-slq") => (LFM3_CTX_256K, 8 * 1024),
        Some(id) if id == LFM3_LOOPED_MODEL_ID => (LFM3_LOOPED_CTX_128K, 8 * 1024),
        Some(id) if id == BONSAI_27B_MODEL_ID => (LFM3_CTX_64K, 32 * 1024),
        Some(id) if id == INKLING_2_MINI_MODEL_ID => (INKLING_CTX_64K, 32 * 1024),
        _ => (FUNCTIONGEMMA_CTX_32K, 16 * 1024),
    };
    let extra_ctx = ctx_size.saturating_sub(calibrated_ctx_cap) as u64;
    let scaled_spec_mb = base_req_mb.saturating_add(
        extra_ctx
            .saturating_mul(extra_bytes_per_tok)
            .div_ceil(1024 * 1024),
    );

    let kv_dtype = if is_bonsai {
        if ctx_size > BONSAI_CTX_32K {
            crate::engine::KvCacheDtype::Q4_0
        } else if ctx_size > BONSAI_CTX_16K {
            crate::engine::KvCacheDtype::Q8_0
        } else {
            crate::engine::KvCacheDtype::F16
        }
    } else if is_inkling {
        if ctx_size > INKLING_CTX_64K {
            crate::engine::KvCacheDtype::Q4_0
        } else {
            crate::engine::KvCacheDtype::Q8_0
        }
    } else if ctx_size > LFM3_CTX_128K {
        crate::engine::KvCacheDtype::Q4_0
    } else {
        crate::engine::KvCacheDtype::Q8_0
    };
    let ubatch = if is_bonsai || is_inkling { 512 } else { 128 };
    let swa_full = !is_inkling;
    let pf_mb = preflight
        .map(|pf| {
            pf.estimate_memory_budget(ctx_size, kv_dtype, 1, swa_full, ubatch)
                .total_mib()
        })
        .unwrap_or(0);
    let tensor_weight_mb = preflight
        .map(|pf| pf.total_tensor_bytes.div_ceil(1024 * 1024))
        .unwrap_or(0);
    let min_weight_reserve_mb = if tensor_weight_mb >= 128 {
        tensor_weight_mb.saturating_add(128)
    } else {
        tensor_weight_mb
    };

    scaled_spec_mb.max(pf_mb).max(min_weight_reserve_mb)
}

pub(crate) fn validate_external_llama_server_ram_fit_for_hardware(
    hw: &crate::engine::HardwareProfile,
    alias: &str,
    preflight: Option<&crate::engine::GgufPreflight>,
    ctx_size: usize,
    gpu_offload_planned: bool,
) -> Result<()> {
    if ctx_size == 0 {
        bail!(
            "cannot launch llama-server for `{alias}` with zero context window (`ctx_size == 0`)"
        );
    }
    if !hw.ram_available_measured {
        bail!(
            "cannot launch llama-server for `{alias}` (ctx={ctx_size}): host available RAM could not be measured"
        );
    }
    if hw.ram_available_mb == 0 {
        bail!(
            "insufficient RAM to launch llama-server for `{alias}` (ctx={ctx_size}): measured available host RAM is 0 MiB"
        );
    }
    if let Some(pf) = preflight {
        if pf.tensor_count == 0 || pf.total_tensor_bytes == 0 {
            bail!(
                "incomplete_gguf_kv_metadata: cannot launch llama-server for `{alias}`: GGUF header declares zero tensors (`tensor_count={}`, `total_tensor_bytes={}`)",
                pf.tensor_count,
                pf.total_tensor_bytes
            );
        }
        let lower = alias.trim().to_ascii_lowercase();
        let is_bonsai =
            lower.contains("bonsai") || lower.contains("ptq1") || pf.requires_prism_runtime();
        let is_inkling = lower.contains("inkling") || pf.is_inkling2_loop();
        let kv_dtype = if is_bonsai {
            if ctx_size > BONSAI_CTX_32K {
                crate::engine::KvCacheDtype::Q4_0
            } else if ctx_size > BONSAI_CTX_16K {
                crate::engine::KvCacheDtype::Q8_0
            } else {
                crate::engine::KvCacheDtype::F16
            }
        } else if is_inkling {
            if ctx_size > INKLING_CTX_64K {
                crate::engine::KvCacheDtype::Q4_0
            } else {
                crate::engine::KvCacheDtype::Q8_0
            }
        } else if ctx_size > LFM3_CTX_128K {
            crate::engine::KvCacheDtype::Q4_0
        } else {
            crate::engine::KvCacheDtype::Q8_0
        };
        let ubatch = if is_bonsai || is_inkling { 512 } else { 128 };
        let budget =
            pf.estimate_memory_budget(ctx_size, kv_dtype, 1, !pf.is_inkling2_loop(), ubatch);
        if budget.defaults_used {
            bail!(
                "incomplete_gguf_kv_metadata: cannot launch llama-server for `{alias}`: GGUF header omits mandatory KV/scratch geometry (`defaults_used=true`)"
            );
        }
    }

    let required_mb = required_external_llama_ram_mb(alias, ctx_size, preflight);
    let has_unified_gpu = hw.primary_gpu().is_some_and(|g| g.unified_memory);
    if gpu_offload_planned && !has_unified_gpu && hw.can_offload_gpu_memory(required_mb) {
        let lower = alias.trim().to_ascii_lowercase();
        let host_ram_floor_mb = if lower.contains("inkling") {
            2_048
        } else if lower.contains("bonsai") || lower.contains("ptq1") {
            1_536
        } else {
            520
        };
        if hw.ram_available_mb < host_ram_floor_mb {
            bail!(
                "insufficient host RAM headroom to launch GPU-offloaded llama-server for `{alias}` (ctx={ctx_size}): need at least {host_ram_floor_mb} MiB available host RAM, measured {} MiB",
                hw.ram_available_mb
            );
        }
        if hw.simulated {
            bail!(
                "simulated_inputs_require_dry_run: cannot launch live llama-server for `{alias}` under simulated hardware profile"
            );
        }
        return Ok(());
    }

    if hw.ram_available_mb < required_mb {
        bail!(
            "insufficient measured available RAM to launch llama-server for `{alias}` at ctx={ctx_size}: requires {required_mb} MiB, measured {} MiB available",
            hw.ram_available_mb
        );
    }
    if hw.simulated {
        bail!(
            "simulated_inputs_require_dry_run: cannot launch live llama-server for `{alias}` under simulated hardware profile"
        );
    }
    Ok(())
}

fn extract_llama_args_model_and_gpu_offload(args: &[String]) -> (Option<PathBuf>, bool) {
    let mut model_path = None;
    let mut gpu_offload = false;
    let mut i = 0usize;
    while i < args.len() {
        let tok = args[i].as_str();
        if let Some(val) = tok
            .strip_prefix("-m=")
            .or_else(|| tok.strip_prefix("--model="))
        {
            model_path = Some(PathBuf::from(val));
            i += 1;
            continue;
        }
        if let Some(val) = tok
            .strip_prefix("-ngl=")
            .or_else(|| tok.strip_prefix("--n-gpu-layers="))
        {
            gpu_offload = val.trim().parse::<u32>().is_ok_and(|n| n > 0);
            i += 1;
            continue;
        }
        match tok {
            "-m" | "--model" | "--native" => {
                if let Some(val) = args.get(i + 1) {
                    model_path = Some(PathBuf::from(val));
                    i += 2;
                    continue;
                }
            }
            "-ngl" | "--n-gpu-layers" => {
                if let Some(val) = args.get(i + 1) {
                    gpu_offload = val.trim().parse::<u32>().is_ok_and(|n| n > 0);
                    i += 2;
                    continue;
                }
            }
            _ => {}
        }
        i += 1;
    }
    (model_path, gpu_offload)
}

fn is_posix_shell_binary(binary: &Path) -> bool {
    binary
        .file_stem()
        .and_then(|s| s.to_str())
        .is_some_and(|stem| {
            matches!(
                stem.to_ascii_lowercase().as_str(),
                "sh" | "bash" | "zsh" | "dash" | "ksh"
            )
        })
}

pub(crate) fn extract_launched_context_from_args(
    binary: &Path,
    args: &[String],
) -> Result<Option<usize>> {
    let mut max_arg_ctx: Option<usize> = None;
    let mut i = 0usize;
    while i < args.len() {
        let token = args[i].as_str();
        let (flag, inline_val) = if let Some(val) = token.strip_prefix("-c=") {
            ("-c", Some(val))
        } else if let Some(val) = token.strip_prefix("--ctx-size=") {
            ("--ctx-size", Some(val))
        } else if let Some(val) = token.strip_prefix("--max-context=") {
            ("--max-context", Some(val))
        } else if matches!(token, "-c" | "--ctx-size" | "--max-context") {
            (token, None)
        } else {
            i += 1;
            continue;
        };

        let val = if let Some(v) = inline_val {
            i += 1;
            v
        } else {
            let Some(next_val) = args.get(i + 1).map(String::as_str) else {
                bail!("server launch argument `{flag}` is missing a context window value");
            };
            if i == 0
                && flag == "-c"
                && is_posix_shell_binary(binary)
                && next_val.contains(char::is_whitespace)
            {
                i += 2;
                continue;
            }
            i += 2;
            next_val
        };

        let parsed = val.trim().parse::<usize>().map_err(|_| {
            anyhow::anyhow!(
                "invalid context window `{val}` for `{flag}` in server launch arguments"
            )
        })?;
        if parsed == 0 {
            bail!(
                "cannot launch llama-server with zero context window (`{flag} 0`, `ctx_size == 0`)"
            );
        }
        max_arg_ctx = Some(max_arg_ctx.map_or(parsed, |prev| prev.max(parsed)));
    }
    Ok(max_arg_ctx)
}

pub(crate) async fn spawn_server_with_args_and_provenance(
    binary: &Path,
    alias: &str,
    actual_port: u16,
    ctx_size: usize,
    context_explicit: bool,
    args: &[String],
    extra_env: &[(String, String)],
) -> Result<LlamaServerGuard> {
    let hw = crate::engine::probe_hardware();
    spawn_server_with_args_and_provenance_with_hardware(
        binary,
        alias,
        actual_port,
        ctx_size,
        context_explicit,
        args,
        extra_env,
        &hw,
    )
    .await
}

#[allow(clippy::too_many_arguments)]
pub(crate) async fn spawn_server_with_args_and_provenance_with_hardware(
    binary: &Path,
    alias: &str,
    actual_port: u16,
    ctx_size: usize,
    context_explicit: bool,
    args: &[String],
    extra_env: &[(String, String)],
    hw: &crate::engine::HardwareProfile,
) -> Result<LlamaServerGuard> {
    use crate::safety::process_env::SanitizedEnvExt;

    let (arg_model_path, gpu_offload_planned) = extract_llama_args_model_and_gpu_offload(args);
    let arg_ctx = extract_launched_context_from_args(binary, args)?;
    if ctx_size == 0 {
        bail!(
            "cannot launch llama-server for `{alias}` with zero context window (`ctx_size == 0`)"
        );
    }
    let launched_ctx = arg_ctx.unwrap_or(ctx_size).max(ctx_size);
    let preflight = match arg_model_path.as_deref() {
        Some(mp) => Some(crate::engine::inspect_gguf_file(mp).with_context(|| {
            format!(
                "inspecting on-disk GGUF header {} before launching llama-server for `{alias}`",
                mp.display()
            )
        })?),
        None => None,
    };
    if let (Some(ref mp), Some(ref pf)) = (&arg_model_path, &preflight) {
        if pf.tensor_count == 0 || pf.total_tensor_bytes == 0 {
            bail!(
                "incomplete_gguf_kv_metadata: cannot launch llama-server for `{alias}` ({}): GGUF header declares zero tensors (`tensor_count={}`, `total_tensor_bytes={}`)",
                mp.display(),
                pf.tensor_count,
                pf.total_tensor_bytes
            );
        }
        let kv_dtype = if pf.requires_prism_runtime() {
            if launched_ctx > BONSAI_CTX_32K {
                crate::engine::KvCacheDtype::Q4_0
            } else if launched_ctx > BONSAI_CTX_16K {
                crate::engine::KvCacheDtype::Q8_0
            } else {
                crate::engine::KvCacheDtype::F16
            }
        } else if pf.is_inkling2_loop() {
            if launched_ctx > INKLING_CTX_64K {
                crate::engine::KvCacheDtype::Q4_0
            } else {
                crate::engine::KvCacheDtype::Q8_0
            }
        } else if launched_ctx > LFM3_CTX_128K {
            crate::engine::KvCacheDtype::Q4_0
        } else {
            crate::engine::KvCacheDtype::Q8_0
        };
        let ubatch = if pf.requires_prism_runtime() || pf.is_inkling2_loop() {
            512
        } else {
            128
        };
        let budget =
            pf.estimate_memory_budget(launched_ctx, kv_dtype, 1, !pf.is_inkling2_loop(), ubatch);
        if budget.defaults_used {
            bail!(
                "incomplete_gguf_kv_metadata: cannot launch llama-server for `{alias}` ({}): GGUF header omits mandatory KV/scratch geometry (`defaults_used=true`)",
                mp.display()
            );
        }
        if hw.ram_available_measured
            && !crate::cli::engine_cmd::preflight_budget_fits_hardware(hw, &budget)
        {
            bail!(
                "insufficient measured available RAM/VRAM to launch llama-server for `{alias}` ({}) at ctx={launched_ctx}: measured GGUF budget ({} MiB) exceeds safe hardware capacity (RAM {} MiB, discrete VRAM {} MiB)",
                mp.display(),
                budget.total_mib(),
                hw.ram_available_mb,
                hw.usable_discrete_vram_mb()
            );
        }
        if let Ok(meta) = std::fs::symlink_metadata(mp) {
            let file_mb = meta.len().div_ceil(1024 * 1024);
            if file_mb >= 128 && hw.ram_available_measured {
                let discrete_vram_mb = if hw.preferred_backend().is_gpu() {
                    hw.usable_discrete_vram_mb()
                } else {
                    0
                };
                let usable_mem_mb = hw.ram_available_mb.max(discrete_vram_mb);
                let min_weight_budget_mb = file_mb.saturating_add(128);
                if usable_mem_mb < min_weight_budget_mb {
                    bail!(
                        "insufficient measured available RAM/VRAM to launch llama-server for `{alias}` ({}): measured weight bytes + runtime safety reserve ({min_weight_budget_mb} MiB) exceed available memory ({usable_mem_mb} MiB)",
                        mp.display()
                    );
                }
            }
        }
    }
    if let Some(ac) = arg_ctx {
        if ac > ctx_size {
            bail!(
                "cannot launch llama-server for `{alias}`: argv context window ({ac}) exceeds fit-checked `ctx_size` ({ctx_size})"
            );
        }
    }
    validate_external_llama_server_ram_fit_for_hardware(
        hw,
        alias,
        preflight.as_ref(),
        launched_ctx,
        gpu_offload_planned,
    )?;

    let log_dir = boot_dir();
    let stderr_log_path = log_dir.join("llama-server.stderr.log");
    let stderr_stdio = open_nofollow_stderr_log(&log_dir, &stderr_log_path)
        .map(Stdio::from)
        .unwrap_or_else(Stdio::null);

    let mut cmd = Command::new(binary);
    cmd.sanitized_gpu_env()
        .args(args)
        .stdin(Stdio::null())
        .stdout(Stdio::null())
        .stderr(stderr_stdio);
    #[cfg(unix)]
    {
        use std::os::unix::process::CommandExt;
        cmd.process_group(0);
    }
    for (k, v) in extra_env {
        cmd.env(k, v);
    }
    let child = cmd
        .spawn()
        .with_context(|| format!("spawning {}", binary.display()))?;
    // Wrap immediately in RAII `LlamaServerGuard` before any `.await` or fallible
    // step so health-probe timeouts, `/props` failures, or future cancellation
    // immediately kill the entire process group and reap `child`.
    let mut guard = LlamaServerGuard {
        child,
        terminated: false,
        leader_reaped: false,
        terminal_shutdown_outcome: None,
        killpg_signals_sent: std::sync::atomic::AtomicUsize::new(0),
        port: actual_port,
        alias: alias.to_string(),
        ctx_size: launched_ctx,
        model_path: arg_model_path,
    };

    let client = reqwest::Client::builder()
        .no_proxy()
        .redirect(reqwest::redirect::Policy::none())
        .timeout(Duration::from_secs(2))
        .build()?;
    let deadline = std::time::Instant::now() + Duration::from_secs(120);
    loop {
        if let Some(status) = guard.take_early_exit_after_group_kill()? {
            let stderr_tail = read_stderr_log_tail(&stderr_log_path, 15);
            bail!(
                "{}",
                format_llama_server_early_exit_error(
                    &status.to_string(),
                    status.code(),
                    &stderr_log_path,
                    stderr_tail.as_deref(),
                )
            );
        }
        if verify_boot_server_ready(&client, actual_port, Some(alias)).await {
            let Some(live_ctx) = query_llama_server_props_n_ctx(&client, actual_port).await else {
                bail!(
                    "llama-server for `{}` on port {} did not report a positive active `n_ctx` on `/props`",
                    alias,
                    actual_port
                );
            };
            if live_ctx > launched_ctx {
                validate_external_llama_server_ram_fit_for_hardware(
                    hw,
                    alias,
                    preflight.as_ref(),
                    live_ctx,
                    gpu_offload_planned,
                )?;
            }
            if live_ctx < ctx_size {
                if context_explicit {
                    bail!(
                        "llama-server for `{}` initialized with n_ctx={} (< explicitly requested context_length={}); increase VRAM/RAM or lower --ctx-size / context_length",
                        alias,
                        live_ctx,
                        ctx_size
                    );
                }
                tracing::warn!(
                    alias = %alias,
                    requested_ctx = ctx_size,
                    live_ctx,
                    "llama-server reported smaller active n_ctx on /props than requested -c; storing live n_ctx"
                );
            }
            guard.ctx_size = live_ctx;
            return Ok(guard);
        }
        if std::time::Instant::now() > deadline {
            let stderr_note = match read_stderr_log_tail(&stderr_log_path, 15) {
                Some(tail) => format!(
                    "\nLast llama-server stderr ({}):\n{}",
                    stderr_log_path.display(),
                    tail
                ),
                None => format!(" (stderr log: {})", stderr_log_path.display()),
            };
            bail!(
                "llama-server did not become healthy within 120s{}",
                stderr_note
            );
        }
        tokio::time::sleep(Duration::from_millis(500)).await;
    }
}

#[cfg(test)]
#[path = "../../tests/unit/boot/model_test.rs"]
mod tests;

#[cfg(test)]
mod finetuned_boot_model_tests {
    use super::*;

    fn write_test_gguf(path: &Path, arch: &str, tensor_count: u64) {
        if let Some(parent) = path.parent() {
            std::fs::create_dir_all(parent).unwrap();
        }
        let mut buf = Vec::new();
        buf.extend_from_slice(b"GGUF");
        buf.extend_from_slice(&3u32.to_le_bytes()); // version 3
        buf.extend_from_slice(&tensor_count.to_le_bytes());
        buf.extend_from_slice(&1u64.to_le_bytes()); // kv_count = 1
        let key = b"general.architecture";
        buf.extend_from_slice(&(key.len() as u64).to_le_bytes());
        buf.extend_from_slice(key);
        buf.extend_from_slice(&8u32.to_le_bytes()); // GGUF_TYPE_STRING = 8
        buf.extend_from_slice(&(arch.len() as u64).to_le_bytes());
        buf.extend_from_slice(arch.as_bytes());
        for i in 0..tensor_count {
            let tname = format!("t.{i}");
            buf.extend_from_slice(&(tname.len() as u64).to_le_bytes());
            buf.extend_from_slice(tname.as_bytes());
            buf.extend_from_slice(&1u32.to_le_bytes()); // n_dims = 1
            buf.extend_from_slice(&1u64.to_le_bytes()); // dim[0] = 1
            buf.extend_from_slice(&0u32.to_le_bytes()); // GGML_TYPE_F32 = 0
            buf.extend_from_slice(&(i * 4).to_le_bytes()); // offset
        }
        if tensor_count > 0 {
            let rem = buf.len() % 32;
            if rem != 0 {
                buf.resize(buf.len() + (32 - rem), 0);
            }
            buf.resize(buf.len() + (tensor_count as usize) * 4, 0);
        }
        std::fs::write(path, buf).unwrap();
    }

    #[test]
    fn custom_boot_gemma3_gguf_validation_accepts_valid_and_rejects_bad_inputs() {
        let tmp = tempfile::tempdir().unwrap();
        let valid_fg = tmp.path().join("custom-rlvr-q8_0.gguf");
        write_test_gguf(&valid_fg, "gemma3", 1);
        assert_eq!(
            validate_custom_boot_gemma3_gguf(&valid_fg).unwrap(),
            valid_fg
        );

        let zero_tensors = tmp.path().join("zero-tensors.gguf");
        write_test_gguf(&zero_tensors, "gemma3", 0);
        assert!(validate_custom_boot_gemma3_gguf(&zero_tensors).is_err());

        let wrong_arch = tmp.path().join("wrong-llama.gguf");
        write_test_gguf(&wrong_arch, "llama", 1);
        assert!(validate_custom_boot_gemma3_gguf(&wrong_arch).is_err());

        let missing = tmp.path().join("does-not-exist.gguf");
        assert!(validate_custom_boot_gemma3_gguf(&missing).is_err());

        #[cfg(unix)]
        {
            let link_path = tmp.path().join("symlinked-fg.gguf");
            std::os::unix::fs::symlink(&valid_fg, &link_path).unwrap();
            assert!(
                validate_custom_boot_gemma3_gguf(&link_path).is_err(),
                "symlinks must be rejected fail-closed"
            );
        }
    }

    #[test]
    fn resolve_override_and_staged_finetuned_discovery_vs_baseline_fallback() {
        let tmp = tempfile::tempdir().unwrap();
        let boot_dir = tmp.path().join("boot");
        let exe_dir = tmp.path().join("bin");
        let cwd_dir = tmp.path().join("repo");
        std::fs::create_dir_all(&boot_dir).unwrap();
        std::fs::create_dir_all(&exe_dir).unwrap();
        std::fs::create_dir_all(&cwd_dir).unwrap();

        // Empty boot_dir without repo fallback returns Ok(None) -> baseline fallback
        assert_eq!(
            resolve_boot_assistant_override_or_staged(
                &boot_dir,
                None,
                Some(&exe_dir),
                Some(&cwd_dir),
                false,
            )
            .unwrap(),
            None
        );

        // Cohort model ID in env override does not trigger path error or override
        assert_eq!(
            resolve_boot_assistant_override_or_staged(
                &boot_dir,
                Some("lfm3-1.7b-gsq-1gb"),
                Some(&exe_dir),
                Some(&cwd_dir),
                false,
            )
            .unwrap(),
            None
        );

        // Invalid custom GGUF path in env override fails closed (Err)
        let missing_override = tmp.path().join("missing-override.gguf");
        assert!(resolve_boot_assistant_override_or_staged(
            &boot_dir,
            Some(&missing_override.to_string_lossy()),
            Some(&exe_dir),
            Some(&cwd_dir),
            false,
        )
        .is_err());

        // Valid custom GGUF path in env override resolves directly
        let custom_gguf = tmp.path().join("explicit-custom.gguf");
        write_test_gguf(&custom_gguf, "functiongemma", 1);
        assert_eq!(
            resolve_boot_assistant_override_or_staged(
                &boot_dir,
                Some(&custom_gguf.to_string_lossy()),
                Some(&exe_dir),
                Some(&cwd_dir),
                false,
            )
            .unwrap(),
            Some(custom_gguf)
        );

        // Repo staged fallback discovers models/boot-assistant-ft/ only when allowed
        let repo_ft = cwd_dir
            .join(FINETUNED_BOOT_MODEL_SUBDIR)
            .join(FINETUNED_BOOT_MODEL_FILENAMES[0]);
        write_test_gguf(&repo_ft, "gemma3", 1);
        assert_eq!(
            resolve_staged_finetuned_boot_model(&boot_dir, Some(&exe_dir), Some(&cwd_dir), false)
                .unwrap(),
            None
        );
        assert_eq!(
            resolve_staged_finetuned_boot_model(&boot_dir, Some(&exe_dir), Some(&cwd_dir), true)
                .unwrap(),
            Some(repo_ft)
        );

        // Boot dir staged FT takes precedence over repo staged, and rlvr-q8_0 beats sft-q8_0
        let boot_sft = boot_dir.join(FINETUNED_BOOT_MODEL_FILENAMES[2]);
        write_test_gguf(&boot_sft, "gemma3", 1);
        assert_eq!(
            resolve_staged_finetuned_boot_model(&boot_dir, Some(&exe_dir), Some(&cwd_dir), true)
                .unwrap(),
            Some(boot_sft)
        );

        let boot_rlvr = boot_dir.join(FINETUNED_BOOT_MODEL_FILENAMES[0]);
        write_test_gguf(&boot_rlvr, "gemma3", 1);
        assert_eq!(
            resolve_staged_finetuned_boot_model(&boot_dir, Some(&exe_dir), Some(&cwd_dir), true)
                .unwrap(),
            Some(boot_rlvr)
        );
    }

    #[test]
    fn exe_dir_ancestor_discovery_respects_allow_flag_and_gguf_filename_override() {
        let tmp = tempfile::tempdir().unwrap();
        let boot_dir = tmp.path().join("empty_boot");
        let repo_root = tmp.path().join("repo");
        let nested_exe_dir = repo_root.join("target").join("debug");
        let outside_cwd = tmp.path().join("outside_tmp");
        std::fs::create_dir_all(&boot_dir).unwrap();
        std::fs::create_dir_all(&nested_exe_dir).unwrap();
        std::fs::create_dir_all(&outside_cwd).unwrap();

        let staged_rlvr = repo_root
            .join(FINETUNED_BOOT_MODEL_SUBDIR)
            .join(FINETUNED_BOOT_MODEL_FILENAMES[0]);
        write_test_gguf(&staged_rlvr, "gemma3", 1);

        // 1. When allow_repo_staged_fallback == true, target/debug -> repo_root discovers staged GGUF
        //    even when cwd is completely outside the repository.
        assert_eq!(
            resolve_staged_finetuned_boot_model(
                &boot_dir,
                Some(&nested_exe_dir),
                Some(&outside_cwd),
                true,
            )
            .unwrap(),
            Some(staged_rlvr)
        );

        // 2. When allow_repo_staged_fallback == false (SELFWARE_BOOT_DIR overridden), ancestor
        //    discovery MUST NOT leak repo-staged models.
        assert_eq!(
            resolve_staged_finetuned_boot_model(
                &boot_dir,
                Some(&nested_exe_dir),
                Some(&outside_cwd),
                false,
            )
            .unwrap(),
            None
        );

        // 3. Explicit .gguf filename starting with `functiongemma` (not an exact BOOT_MODELS file_name)
        //    must NOT be swallowed by find_boot_model_spec's `starts_with("functiongemma")` rule.
        let sft_filename = "functiongemma-270m-boot-sft-q8_0.gguf";
        assert!(is_explicit_custom_boot_gguf_override(sft_filename));
        assert!(!is_explicit_custom_boot_gguf_override("boot-assistant"));
        assert!(!is_explicit_custom_boot_gguf_override("lfm3-1.7b-gsq-1gb"));
        assert!(!is_explicit_custom_boot_gguf_override(
            shipped_boot_model_spec().file_name
        ));

        let missing_rel = resolve_boot_assistant_override_or_staged(
            &boot_dir,
            Some(sft_filename),
            Some(&nested_exe_dir),
            Some(&outside_cwd),
            true,
        );
        assert!(
            missing_rel.is_err(),
            "missing relative custom .gguf override must fail closed instead of falling back"
        );
    }

    #[tokio::test]
    async fn props_url_preserves_probed_host_scheme_port_including_ipv6() {
        assert_eq!(
            derive_llama_server_props_url("http://[::1]:8787/v1"),
            Some("http://[::1]:8787/props".to_string())
        );
        assert_eq!(
            derive_llama_server_props_url("https://localhost:9443/v1/models?x=1#frag"),
            Some("https://localhost:9443/props".to_string())
        );
        assert_eq!(
            derive_llama_server_props_url("http://user:pass@127.0.0.1:8787/v1"),
            None
        );

        if let Ok(listener) = tokio::net::TcpListener::bind("[::1]:0").await {
            use tokio::io::{AsyncReadExt, AsyncWriteExt};
            let port = listener.local_addr().unwrap().port();
            let srv = tokio::spawn(async move {
                if let Ok((mut stream, _)) = listener.accept().await {
                    let mut buf = [0u8; 512];
                    let _ = stream.read(&mut buf).await;
                    let body = r#"{"default_generation_settings":{"n_ctx":65536}}"#;
                    let resp = format!(
                        "HTTP/1.1 200 OK\r\nContent-Type: application/json\r\nContent-Length: {}\r\nConnection: close\r\n\r\n{body}",
                        body.len()
                    );
                    let _ = stream.write_all(resp.as_bytes()).await;
                }
            });
            let client = reqwest::Client::builder()
                .no_proxy()
                .timeout(Duration::from_secs(2))
                .build()
                .unwrap();
            let n_ctx = query_llama_server_props_n_ctx_for_endpoint(
                &client,
                &format!("http://[::1]:{port}/v1"),
            )
            .await;
            assert_eq!(n_ctx, Some(65_536));
            let _ = srv.await;
        }
    }

    #[tokio::test]
    async fn ensure_llama_server_failed_refresh_refuses_unverified_path_and_cached_fallback() {
        let _env = crate::test_support::EnvGuard::capture(&[
            "SELFWARE_OFFLINE",
            "HF_HUB_OFFLINE",
            "TRANSFORMERS_OFFLINE",
        ]);
        std::env::remove_var("SELFWARE_OFFLINE");
        std::env::remove_var("HF_HUB_OFFLINE");
        std::env::remove_var("TRANSFORMERS_OFFLINE");
        let _offline = crate::boot::offline_fallback::ScopedProcessOfflineMode::enter(false);

        let boot_tmp = tempfile::tempdir().unwrap();
        let bin_dir = boot_tmp.path().join("bin");
        std::fs::create_dir_all(&bin_dir).unwrap();
        let cached_bin = bin_dir.join(LLAMA_SERVER_BIN_NAME);
        let original_bytes = b"#!/bin/sh\necho stale-unverified\n";
        std::fs::write(&cached_bin, original_bytes).unwrap();
        #[cfg(unix)]
        {
            use std::os::unix::fs::PermissionsExt;
            let mut perms = std::fs::metadata(&cached_bin).unwrap().permissions();
            perms.set_mode(0o755);
            std::fs::set_permissions(&cached_bin, perms).unwrap();
        }
        std::fs::write(
            bin_dir.join(LLAMA_RUNTIME_MARKER_FILE),
            "000000000000000000000000000000000000000000000000000000000000b121\n",
        )
        .unwrap();

        let path_tmp = tempfile::tempdir().unwrap();
        let path_bin = path_tmp.path().join(LLAMA_SERVER_BIN_NAME);
        std::fs::write(&path_bin, b"#!/bin/sh\necho unverified-path\n").unwrap();
        #[cfg(unix)]
        {
            use std::os::unix::fs::PermissionsExt;
            let mut perms = std::fs::metadata(&path_bin).unwrap().permissions();
            perms.set_mode(0o755);
            std::fs::set_permissions(&path_bin, perms).unwrap();
        }

        let spec = LlamaServerRuntimeSpec {
            os: std::env::consts::OS,
            arch: std::env::consts::ARCH,
            archive_name: "llama-b12859-closed.tar.gz",
            url: "http://127.0.0.1:9/llama-b12859-closed.tar.gz",
            sha256: "9b707737264d11dc6dac579734dc69549a893783a478f0e18f799dc79a4be6c4",
            size_bytes: 128,
        };

        assert!(
            ensure_llama_server_with_spec(
                boot_tmp.path(),
                Some(&spec),
                Some(path_tmp.path().as_os_str()),
            )
            .await
            .is_err(),
            "failed pinned install must not fall back to unverified PATH binary"
        );
        assert!(
            ensure_llama_server_with_spec(boot_tmp.path(), Some(&spec), None)
                .await
                .is_err(),
            "failed pinned install must not fall back to unverified cached binary"
        );
        assert_eq!(std::fs::read(&cached_bin).unwrap(), original_bytes);
    }

    #[tokio::test]
    #[cfg(unix)]
    async fn cancelling_llama_server_startup_kills_child_and_descendant_process_group() {
        use std::os::unix::fs::PermissionsExt;

        let dir = tempfile::tempdir().unwrap();
        let pid_file = dir.path().join("server.pid");
        let child_pid_file = dir.path().join("descendant.pid");
        let script = dir.path().join("fake-llama-server.sh");
        std::fs::write(
            &script,
            format!(
                "#!/bin/sh\necho $$ > '{}'\nsleep 60 &\necho $! > '{}'\nwait\n",
                pid_file.display(),
                child_pid_file.display()
            ),
        )
        .unwrap();
        let mut perms = std::fs::metadata(&script).unwrap().permissions();
        perms.set_mode(0o755);
        std::fs::set_permissions(&script, perms).unwrap();

        let mut hw = crate::engine::probe_hardware();
        hw.ram_total_mb = 32_768;
        hw.ram_available_mb = 16_384;
        hw.ram_available_measured = true;
        hw.disk_available_mb = Some(65_536);
        let port = find_available_boot_port().unwrap_or(18999);
        // Poll the health-probe startup future until both leader and descendant PIDs are
        // written on disk, then drop/cancel the future mid-flight and verify process-group kill.
        let (leader_pid, desc_pid) = {
            let spawn_fut = spawn_server_with_args_and_provenance_with_hardware(
                &script,
                SHIPPED_BOOT_MODEL_ID,
                port,
                4096,
                false,
                &[],
                &[],
                &hw,
            );
            tokio::pin!(spawn_fut);
            let wait_pids = async {
                let ready_deadline = std::time::Instant::now() + Duration::from_secs(10);
                loop {
                    let p1 = std::fs::read_to_string(&pid_file)
                        .ok()
                        .and_then(|s| s.trim().parse::<i32>().ok());
                    let p2 = std::fs::read_to_string(&child_pid_file)
                        .ok()
                        .and_then(|s| s.trim().parse::<i32>().ok());
                    if let (Some(l), Some(d)) = (p1, p2) {
                        return (l, d);
                    }
                    assert!(
                        std::time::Instant::now() < ready_deadline,
                        "timed out waiting for fake llama-server to write leader and descendant pids"
                    );
                    tokio::time::sleep(Duration::from_millis(15)).await;
                }
            };
            tokio::select! {
                res = &mut spawn_fut => {
                    panic!(
                        "fake llama-server never serves /health, unexpected completion (err={:?})",
                        res.err()
                    );
                }
                pids = wait_pids => pids,
            }
        };

        let deadline = std::time::Instant::now() + Duration::from_secs(2);
        let both_dead = loop {
            let leader_alive = unsafe { libc::kill(leader_pid, 0) == 0 };
            let desc_alive = unsafe { libc::kill(desc_pid, 0) == 0 };
            if !leader_alive && !desc_alive {
                break true;
            }
            if std::time::Instant::now() >= deadline {
                break false;
            }
            tokio::time::sleep(Duration::from_millis(25)).await;
        };
        assert!(
            both_dead,
            "cancelled startup must kill and reap both leader ({leader_pid}) and descendant ({desc_pid})"
        );
    }

    #[tokio::test]
    async fn unknown_size_and_zero_content_length_downloads_abort_and_unlink_part_when_crossing_disk_reserve(
    ) {
        use tokio::io::{AsyncReadExt, AsyncWriteExt};
        use tokio::net::TcpListener;

        let _env = crate::test_support::EnvGuard::capture(&[
            "SELFWARE_OFFLINE",
            "HF_HUB_OFFLINE",
            "TRANSFORMERS_OFFLINE",
        ]);
        std::env::remove_var("SELFWARE_OFFLINE");
        std::env::remove_var("HF_HUB_OFFLINE");
        std::env::remove_var("TRANSFORMERS_OFFLINE");
        let _offline = crate::boot::offline_fallback::ScopedProcessOfflineMode::enter(false);

        let listener = TcpListener::bind("127.0.0.1:0").await.unwrap();
        let addr = listener.local_addr().unwrap();
        let srv = tokio::spawn(async move {
            for mode in 0..2 {
                let Ok((mut sock, _)) = listener.accept().await else {
                    break;
                };
                let mut req = [0u8; 1024];
                let _ = sock.read(&mut req).await;
                if mode == 0 {
                    // Chunked transfer with NO Content-Length header
                    let _ = sock
                        .write_all(
                            b"HTTP/1.1 200 OK\r\nContent-Type: application/octet-stream\r\nTransfer-Encoding: chunked\r\nConnection: close\r\n\r\n",
                        )
                        .await;
                    let chunk = vec![b'G'; 32 * 1024];
                    for _ in 0..8 {
                        let hdr = format!("{:X}\r\n", chunk.len());
                        let _ = sock.write_all(hdr.as_bytes()).await;
                        let _ = sock.write_all(&chunk).await;
                        let _ = sock.write_all(b"\r\n").await;
                    }
                    let _ = sock.write_all(b"0\r\n\r\n").await;
                } else {
                    // Lied-about Content-Length: 16384 header followed by 65536 body bytes
                    let _ = sock
                        .write_all(
                            b"HTTP/1.1 200 OK\r\nContent-Type: application/octet-stream\r\nContent-Length: 16384\r\nConnection: close\r\n\r\n",
                        )
                        .await;
                    let _ = sock.write_all(&vec![b'G'; 65_536]).await;
                }
            }
        });

        let dir = tempfile::tempdir().unwrap();
        let dest = dir.path().join("streamed.gguf");
        let spec = VerifiedDownloadSpec {
            id: "mock/unknown-size".to_string(),
            file_name: "streamed.gguf".to_string(),
            url: format!("http://{addr}/streamed.gguf"),
            expected_sha256: "a".repeat(64),
            expected_size_bytes: None,
            enforce_disk_reserve: true,
            simulated_free_disk_mb: None,
        };

        // Case 1: Unknown-size stream starts with 4096 MiB + 96 KiB free; streaming 256 KiB
        // crosses the 4,096 MiB reserve mid-stream AND triggers live OS re-probe every 32 KiB.
        let reserve_bytes = GUIDE_MIN_FREE_DISK_RESERVE_MB * 1024 * 1024;
        let mut probe_calls = 0usize;
        let err = download_verified_model_file_with_disk_probe(
            dir.path(),
            &dest,
            &spec,
            None,
            32 * 1024,
            |_p| {
                probe_calls += 1;
                (reserve_bytes + 96 * 1024, true)
            },
        )
        .await
        .expect_err("unknown-size stream crossing 4096 MiB reserve must abort fail-closed");
        assert!(
            err.to_string().contains("Disk space guard: streaming"),
            "unexpected error: {err:#}"
        );
        assert!(
            probe_calls >= 2,
            "expected initial + mid-stream disk probes"
        );
        assert!(!dest.exists(), "destination must not be created on abort");
        let leftover: Vec<_> = std::fs::read_dir(dir.path()).unwrap().flatten().collect();
        assert!(
            leftover.is_empty(),
            "temporary .part file must be unlinked on disk-reserve abort, found: {leftover:?}"
        );

        // Case 2: Live OS re-probe drops below 4,096 MiB reserve mid-stream.
        let mut call_idx = 0usize;
        let err2 = download_verified_model_file_with_disk_probe(
            dir.path(),
            &dest,
            &spec,
            None,
            4096,
            |_p| {
                call_idx += 1;
                if call_idx <= 2 {
                    (reserve_bytes + 512 * 1024 * 1024, true)
                } else {
                    // Simulate concurrent process filling host disk below 4,096 MiB reserve
                    (reserve_bytes - 1024, true)
                }
            },
        )
        .await
        .expect_err("mid-stream OS free-disk drop below reserve must abort fail-closed");
        assert!(
            err2.to_string().contains("live OS free space"),
            "unexpected error: {err2:#}"
        );
        let leftover2: Vec<_> = std::fs::read_dir(dir.path()).unwrap().flatten().collect();
        assert!(
            leftover2.is_empty(),
            "temporary .part file must be unlinked on live OS re-probe abort, found: {leftover2:?}"
        );

        // Case 3: Unmeasured initial free disk fails closed immediately without touching network.
        let unmeasured_err = download_verified_model_file_with_disk_probe(
            dir.path(),
            &dest,
            &spec,
            None,
            16 * 1024 * 1024,
            |_p| (0, false),
        )
        .await
        .expect_err("unmeasured free disk must fail closed before download");
        assert!(
            unmeasured_err.to_string().contains("unmeasured"),
            "unexpected error: {unmeasured_err:#}"
        );

        srv.abort();
    }

    #[test]
    #[cfg(unix)]
    fn terminate_and_reap_llama_child_kills_surviving_descendant_after_leader_exited_and_reports_outcome(
    ) {
        use std::os::unix::fs::PermissionsExt;
        use std::os::unix::process::CommandExt;

        let dir = tempfile::tempdir().unwrap();
        let desc_pid_file = dir.path().join("orphan_descendant.pid");
        let script = dir.path().join("leader_exits_early.sh");
        std::fs::write(
            &script,
            format!(
                "#!/bin/sh\nsleep 60 </dev/null >/dev/null 2>&1 &\necho $! > '{}'\nexit 0\n",
                desc_pid_file.display()
            ),
        )
        .unwrap();
        std::fs::set_permissions(&script, std::fs::Permissions::from_mode(0o755)).unwrap();

        let mut cmd = Command::new(&script);
        cmd.stdin(Stdio::null())
            .stdout(Stdio::null())
            .stderr(Stdio::null())
            .process_group(0);
        let mut child = cmd.spawn().expect("spawn leader in process_group(0)");

        // Wait until the leader has written `desc_pid` AND exited (so `child.try_wait()`
        // is ALREADY `Ok(Some(_))` while the forked `sleep 60` descendant is still alive!).
        let wait_deadline = std::time::Instant::now() + Duration::from_secs(5);
        let desc_pid: i32 = loop {
            if let Some(pid) = std::fs::read_to_string(&desc_pid_file)
                .ok()
                .and_then(|s| s.trim().parse::<i32>().ok())
            {
                if matches!(child.try_wait(), Ok(Some(_))) {
                    break pid;
                }
            }
            assert!(
                std::time::Instant::now() < wait_deadline,
                "timed out waiting for leader to exit after spawning descendant"
            );
            std::thread::sleep(Duration::from_millis(10));
        };
        assert!(
            crate::tools::process_guard::tests::pid_is_running(desc_pid),
            "descendant {desc_pid} must still be alive right after leader exited"
        );

        let outcome = terminate_and_reap_llama_child(&mut child, Duration::from_secs(3));
        // Mechanical honesty rename (`P1 #6e`, `AGENTS.md` Rule 2): `TerminatedCleanly`
        // renamed to `GroupVerifiedEmpty` now that post-reap `killpg(pgid, None) == ESRCH`
        // is genuinely executed and verified via `survivors_verified()`.
        assert_eq!(outcome, LlamaShutdownOutcome::GroupVerifiedEmpty);
        assert!(outcome.is_clean());
        assert!(outcome.survivors_verified());

        let gone_deadline = std::time::Instant::now() + Duration::from_secs(2);
        let desc_gone = loop {
            if !crate::tools::process_guard::tests::pid_is_running(desc_pid) {
                break true;
            }
            if std::time::Instant::now() >= gone_deadline {
                break false;
            }
            std::thread::sleep(Duration::from_millis(20));
        };
        assert!(
            desc_gone,
            "terminate_and_reap_llama_child must kill surviving process-group descendant {desc_pid} even after leader exited"
        );

        // Also verify symlinked runtime marker, stderr log, and backup destination are refused without modifying targets.
        let victim = dir.path().join("victim.txt");
        std::fs::write(&victim, "DO_NOT_TOUCH").unwrap();
        let bin_dir = dir.path().join("bin");
        std::fs::create_dir_all(&bin_dir).unwrap();
        let sym_marker = bin_dir.join(LLAMA_RUNTIME_MARKER_FILE);
        std::os::unix::fs::symlink(&victim, &sym_marker).unwrap();
        assert!(write_runtime_marker(&bin_dir, "deadbeef").is_err());

        let sym_log = dir.path().join("llama-server.stderr.log");
        std::os::unix::fs::symlink(&victim, &sym_log).unwrap();
        assert!(open_nofollow_stderr_log(dir.path(), &sym_log).is_none());

        let real_src = dir.path().join("model.gguf");
        std::fs::write(&real_src, "weights").unwrap();
        let sym_backup = dir.path().join("model.gguf.bak");
        std::os::unix::fs::symlink(&victim, &sym_backup).unwrap();
        assert!(backup_existing_regular_file(&real_src, &sym_backup).is_err());
        assert_eq!(std::fs::read_to_string(&victim).unwrap(), "DO_NOT_TOUCH");

        // And verify `probe_llama_binary_version_bounded` kills forked descendants on timeout.
        let (hung_bin, leader_pf, sleep_pf) =
            crate::tools::process_guard::tests::forking_stub(dir.path(), "hung_llama_ver");
        assert_eq!(
            probe_llama_binary_version_bounded(&hung_bin, Duration::from_millis(1500)),
            None
        );
        let l_pid: i32 = std::fs::read_to_string(&leader_pf)
            .unwrap()
            .trim()
            .parse()
            .unwrap();
        let s_pid: i32 = std::fs::read_to_string(&sleep_pf)
            .unwrap()
            .trim()
            .parse()
            .unwrap();
        let probe_dead = {
            let dl = std::time::Instant::now() + Duration::from_secs(2);
            loop {
                if !crate::tools::process_guard::tests::pid_is_running(l_pid)
                    && !crate::tools::process_guard::tests::pid_is_running(s_pid)
                {
                    break true;
                }
                if std::time::Instant::now() >= dl {
                    break false;
                }
                std::thread::sleep(Duration::from_millis(20));
            }
        };
        assert!(
            probe_dead,
            "hung --version probe descendants must be reaped"
        );
    }

    #[cfg(unix)]
    #[test]
    fn llama_server_guard_kills_forked_grandchild_before_reaping_leader_and_never_signals_after_reap(
    ) {
        use std::os::unix::fs::PermissionsExt;
        use std::os::unix::process::CommandExt;

        let dir = tempfile::tempdir().unwrap();
        let grandchild_pf = dir.path().join("grandchild.pid");
        let script = dir.path().join("early_exit_leader.sh");
        // Leader forks a SIGTERM-ignoring background sleeper in the same process group,
        // records its PID, and immediately exits 0 (becoming an unreaped zombie).
        let script_body = format!(
            "#!/bin/sh\n(trap '' TERM; sleep 30) </dev/null >/dev/null 2>&1 &\necho $! > \"{}\"\nexit 0\n",
            grandchild_pf.display()
        );
        std::fs::write(&script, script_body).unwrap();
        std::fs::set_permissions(&script, std::fs::Permissions::from_mode(0o755)).unwrap();

        let mut cmd = Command::new(&script);
        cmd.stdin(Stdio::null())
            .stdout(Stdio::null())
            .stderr(Stdio::null())
            .process_group(0);
        let child = cmd.spawn().expect("spawn early-exit leader");
        let leader_pid = child.id();

        let mut guard = LlamaServerGuard {
            child,
            terminated: false,
            leader_reaped: false,
            terminal_shutdown_outcome: None,
            killpg_signals_sent: std::sync::atomic::AtomicUsize::new(0),
            port: 18787,
            alias: "pgid-safety-test".to_string(),
            ctx_size: 4096,
            model_path: None,
        };

        // Wait until the leader has exited into zombie state AND grandchild PID file is written,
        // WITHOUT calling wait()/try_wait() on `guard.child`!
        let wait_dl = std::time::Instant::now() + Duration::from_secs(3);
        let grandchild_pid: i32 = loop {
            if peek_child_exited_without_reap(leader_pid) {
                if let Ok(raw) = std::fs::read_to_string(&grandchild_pf) {
                    if let Ok(gp) = raw.trim().parse::<i32>() {
                        if gp > 0 {
                            break gp;
                        }
                    }
                }
            }
            assert!(
                std::time::Instant::now() < wait_dl,
                "timed out waiting for early-exit leader zombie and grandchild pid"
            );
            std::thread::sleep(Duration::from_millis(15));
        };

        assert!(
            !guard.is_leader_reaped(),
            "leader zombie must remain unreaped (pinning pgid) prior to shutdown"
        );
        assert!(
            crate::tools::process_guard::tests::pid_is_running(grandchild_pid),
            "background grandchild should still be alive before LlamaServerGuard shutdown"
        );

        // (a) Shutdown kills the forked background grandchild BEFORE reaping the leader zombie.
        let outcome = guard.shutdown_ref_with_timeout(Duration::from_secs(2));
        assert!(
            outcome.is_clean(),
            "expected clean shutdown, got {outcome:?}"
        );
        assert!(
            guard.is_leader_reaped(),
            "leader_reaped must be latched after shutdown reaps the leader"
        );
        let signals_after_first_shutdown = guard.killpg_signal_count();
        assert!(
            signals_after_first_shutdown >= 1,
            "first shutdown must signal process group while leader pins pgid"
        );

        let gc_dead = {
            let dl = std::time::Instant::now() + Duration::from_secs(2);
            loop {
                if !crate::tools::process_guard::tests::pid_is_running(grandchild_pid) {
                    break true;
                }
                if std::time::Instant::now() >= dl {
                    break false;
                }
                std::thread::sleep(Duration::from_millis(15));
            }
        };
        assert!(
            gc_dead,
            "forked background grandchild must be killed before leader zombie is reaped"
        );

        // (b) Once `leader_reaped` is latched, subsequent `shutdown` and `Drop` calls
        //     issue ZERO `killpg` signals (never risking signaling a recycled PGID).
        let second_outcome = guard.shutdown_ref_with_timeout(Duration::from_secs(1));
        assert!(second_outcome.is_clean());
        assert_eq!(
            guard.killpg_signal_count(),
            signals_after_first_shutdown,
            "subsequent shutdown after leader_reaped must issue zero killpg signals"
        );
        drop(guard);
    }

    #[cfg(unix)]
    #[test]
    fn llama_server_guard_detects_lingering_pgid_grandchild_as_group_survivors_remain_and_latches_sticky_outcome(
    ) {
        use std::os::unix::process::CommandExt;

        let dir = tempfile::tempdir().unwrap();
        let ready_file = dir.path().join("ready.flag");
        let watcher_pf = dir.path().join("watcher.pid");
        let survivor_pf = dir.path().join("survivor.pid");
        let py_script = dir.path().join("pgid_survivor_harness.py");

        let script_body = r#"import os, signal, sys, time

ready_path, watcher_path, survivor_path = sys.argv[1], sys.argv[2], sys.argv[3]
signal.signal(signal.SIGTERM, signal.SIG_IGN)
leader_pgid = os.getpgrp()

r_fd, w_fd = os.pipe()
b_pid = os.fork()
if b_pid == 0:
    # Intermediate watcher B moves out of leader_pgid into its own pgid.
    os.setpgid(0, 0)
    with open(watcher_path, "w") as f:
        f.write(str(os.getpid()))
    pin_pid = os.fork()
    if pin_pid == 0:
        # C_pin stays in leader_pgid, ignores SIGTERM, and holds w_fd until SIGKILL.
        os.close(r_fd)
        os.setpgid(0, leader_pgid)
        with open(ready_path, "w") as f:
            f.write("1")
        while True:
            time.sleep(30)
    os.close(w_fd)
    # Wait for C_pin to die from Step 3 SIGKILL (while unreaped C_pin still pins leader_pgid).
    os.read(r_fd, 1)
    os.close(r_fd)
    surv_pid = os.fork()
    if surv_pid == 0:
        os.setpgid(0, leader_pgid)
        while True:
            time.sleep(30)
    try:
        os.setpgid(surv_pid, leader_pgid)
    except OSError:
        pass
    with open(survivor_path, "w") as f:
        f.write(str(surv_pid))
    while True:
        time.sleep(30)

os.close(r_fd)
os.close(w_fd)
while True:
    time.sleep(30)
"#;
        std::fs::write(&py_script, script_body).unwrap();

        let mut cmd = Command::new("python3");
        cmd.arg(&py_script)
            .arg(&ready_file)
            .arg(&watcher_pf)
            .arg(&survivor_pf)
            .stdin(Stdio::null())
            .stdout(Stdio::null())
            .stderr(Stdio::null())
            .process_group(0);
        let child = cmd.spawn().expect("spawn python3 pgid survivor harness");
        let leader_pgid = child.id();

        let mut guard = LlamaServerGuard {
            child,
            terminated: false,
            leader_reaped: false,
            terminal_shutdown_outcome: None,
            killpg_signals_sent: std::sync::atomic::AtomicUsize::new(0),
            port: 18788,
            alias: "pgid-survivor-honesty-test".to_string(),
            ctx_size: 4096,
            model_path: None,
        };

        let ready_dl = std::time::Instant::now() + Duration::from_secs(5);
        while !ready_file.exists() || !watcher_pf.exists() {
            assert!(
                std::time::Instant::now() < ready_dl,
                "timed out waiting for pgid survivor harness readiness"
            );
            std::thread::sleep(Duration::from_millis(15));
        }

        let outcome = guard.shutdown_ref_with_timeout(Duration::from_millis(600));
        let watcher_pid: i32 = std::fs::read_to_string(&watcher_pf)
            .unwrap()
            .trim()
            .parse()
            .unwrap();
        let survivor_pid: Option<i32> = std::fs::read_to_string(&survivor_pf)
            .ok()
            .and_then(|s| s.trim().parse().ok());

        // Verify honest survivor detection (`P1 #6e`) and sticky repeat shutdown (`P1 #6d`).
        assert_eq!(
            outcome,
            LlamaShutdownOutcome::GroupSurvivorsRemain { pgid: leader_pgid },
            "must report GroupSurvivorsRemain when a grandchild keeps pgid open after leader reap"
        );
        assert!(!outcome.is_clean());
        assert!(!outcome.survivors_verified());
        assert_eq!(outcome.status_str(), "group_survivors_remain");

        let signals_first = guard.killpg_signal_count();
        let second = guard.shutdown_ref_with_timeout(Duration::from_millis(200));
        assert_eq!(
            second,
            LlamaShutdownOutcome::GroupSurvivorsRemain { pgid: leader_pgid },
            "repeated shutdown_ref_with_timeout must preserve sticky GroupSurvivorsRemain"
        );
        assert_eq!(guard.killpg_signal_count(), signals_first);

        // Clean up watcher B and survivor grandchild so zero processes leak.
        unsafe {
            if let Some(sp) = survivor_pid {
                let _ = libc::kill(sp, libc::SIGKILL);
            }
            let _ = libc::kill(watcher_pid, libc::SIGKILL);
        }
        assert_eq!(
            crate::tools::process_guard::verify_process_group_empty_bounded(
                leader_pgid,
                Duration::from_secs(2),
            ),
            crate::tools::process_guard::ProcessGroupEmptyProbe::VerifiedEmpty
        );
    }

    #[test]
    fn boot_shutdown_aggregation_retains_worst_severity_degraded_outcomes() {
        clear_latched_boot_shutdown_outcomes_for_tests();

        // 1. Pure lattice ordering: worst severity always wins regardless of input order.
        let clean = LlamaShutdownOutcome::GroupVerifiedEmpty;
        let native_clean = LlamaShutdownOutcome::NativeServerClean;
        let fault = LlamaShutdownOutcome::NativeWorkerFaulted {
            message: "worker panic".to_string(),
        };
        let survivors = LlamaShutdownOutcome::GroupSurvivorsRemain { pgid: 4242 };
        let native_detached = LlamaShutdownOutcome::NativeTimedOutDetached { timeout_ms: 150 };
        let llama_detached = LlamaShutdownOutcome::TimedOutDetached { pid: 9999 };

        assert_eq!(
            LlamaShutdownOutcome::aggregate_outcomes(vec![
                clean.clone(),
                fault.clone(),
                native_clean.clone(),
            ]),
            Some(fault.clone())
        );
        assert_eq!(
            LlamaShutdownOutcome::aggregate_outcomes(vec![
                native_clean.clone(),
                survivors.clone(),
                fault.clone(),
            ]),
            Some(survivors.clone())
        );
        assert_eq!(
            LlamaShutdownOutcome::aggregate_outcomes(vec![
                survivors.clone(),
                native_detached.clone(),
                clean.clone(),
            ]),
            Some(native_detached.clone())
        );
        assert_eq!(
            LlamaShutdownOutcome::aggregate_outcomes(vec![
                native_detached.clone(),
                llama_detached.clone(),
                clean,
            ]),
            Some(llama_detached)
        );

        // 2. Sticky degraded boot shutdown across repeated `shutdown_background_boot_server()` calls.
        record_degraded_boot_shutdown_outcome(&native_detached);
        assert_eq!(shutdown_background_boot_server(), native_detached);
        assert_eq!(
            shutdown_background_boot_server(),
            native_detached,
            "second shutdown_background_boot_server() call must retain sticky degraded outcome"
        );

        clear_latched_boot_shutdown_outcomes_for_tests();
    }

    #[test]
    fn post_download_measured_gguf_budget_gate_refuses_oversize_kv_and_rolls_back_staged_weights() {
        let dir = tempfile::tempdir().unwrap();
        // Tiny on-disk weight file (< 4 KiB) whose real GGUF v3 header declares 64 layers,
        // 32 KV heads, head_dim=128 (~2 GiB Q8_0 KV at 65,536 ctx), exceeding 1,024 MiB RAM!
        let oversize_kv_bytes =
            crate::engine::encode_synthetic_gguf_v3(&crate::engine::SyntheticGgufSpec {
                architecture: "llama".into(),
                name: "tiny-weights-huge-kv".into(),
                u32_kvs: vec![
                    ("llama.context_length".into(), 65_536),
                    ("llama.block_count".into(), 64),
                    ("llama.embedding_length".into(), 4096),
                    ("llama.feed_forward_length".into(), 11008),
                    ("llama.attention.head_count".into(), 32),
                    ("llama.attention.head_count_kv".into(), 32),
                    ("llama.attention.key_length".into(), 128),
                    ("llama.attention.value_length".into(), 128),
                ],
                bool_kvs: vec![],
                u32_array_kvs: vec![],
                string_array_kvs: vec![],
                tensors: vec![(
                    "output_norm.weight".into(),
                    vec![64],
                    crate::engine::GgmlType::F32,
                )],
            });

        let staged_path = dir.path().join("newly_downloaded_oversize.gguf");
        std::fs::write(&staged_path, &oversize_kv_bytes).unwrap();
        assert!(staged_path.is_file());

        let mut small_ram_hw = crate::engine::HardwareProfile::from_json_str(
            r#"{"os":"linux","arch":"x86_64","cpu_brand":"Test","cpu_cores":8,"cpu_isa":"X86Avx2Fma","ram_total_mb":2048,"ram_available_mb":1024,"ram_available_measured":true,"gpus":[]}"#,
        )
        .unwrap();
        small_ram_hw.simulated = false;

        let err = verify_and_rollback_staged_boot_gguf_with_profile(
            &staged_path,
            Some(&staged_path),
            "oversize-kv-test",
            65_536,
            Some(crate::engine::KvPrecision::Q8_0),
            true,
            &small_ram_hw,
        )
        .expect_err("oversize measured GGUF KV geometry must be refused before startup");
        assert!(
            err.to_string().contains("measured GGUF memory budget")
                && err
                    .to_string()
                    .contains("does not fit measured host hardware"),
            "unexpected error: {err:#}"
        );
        assert!(
            !staged_path.exists(),
            "newly staged .gguf must be unlinked/rolled back when post-download GGUF fit verification fails"
        );

        // Pre-existing user file (`newly_staged_weight == None`) is also refused, without deleting user's file.
        let user_path = dir.path().join("user_supplied_oversize.gguf");
        std::fs::write(&user_path, &oversize_kv_bytes).unwrap();
        assert!(verify_and_rollback_staged_boot_gguf_with_profile(
            &user_path,
            None,
            "user-oversize-kv",
            65_536,
            Some(crate::engine::KvPrecision::Q8_0),
            true,
            &small_ram_hw,
        )
        .is_err());
        assert!(
            user_path.is_file(),
            "pre-existing user-supplied GGUF file must not be deleted on startup refusal"
        );

        // Simulated hardware profile is refused fail-closed for live startup.
        let sim_hw = crate::engine::HardwareProfile::from_json_str(
            r#"{"os":"linux","arch":"x86_64","cpu_brand":"Test","cpu_cores":8,"cpu_isa":"X86Avx2Fma","ram_total_mb":131072,"ram_available_mb":98304,"ram_available_measured":true,"gpus":[]}"#,
        )
        .unwrap();
        assert!(sim_hw.simulated);
        let sim_err = verify_measured_gguf_budget_fits_hardware_profile(
            &user_path,
            "sim-refusal",
            4096,
            Some(crate::engine::KvPrecision::Q8_0),
            true,
            &sim_hw,
        )
        .expect_err("simulated hardware must never authorize live model startup");
        assert!(sim_err.to_string().contains("simulated hardware profile"));

        // 4. `validate_external_llama_server_ram_fit_for_hardware` rejects simulated hardware
        //    even when RAM is ample, and rejects partial-metadata GGUFs (`defaults_used == true`)
        //    across both live startup and external launch!
        let pf_complete = crate::engine::inspect_gguf_file(&user_path).unwrap();
        let ext_sim_err = validate_external_llama_server_ram_fit_for_hardware(
            &sim_hw,
            "sim-ext-refusal",
            Some(&pf_complete),
            4096,
            false,
        )
        .expect_err("external llama-server validation must reject simulated hardware");
        assert!(ext_sim_err
            .to_string()
            .contains("simulated_inputs_require_dry_run"));

        let partial_bytes =
            crate::engine::encode_synthetic_gguf_v3(&crate::engine::SyntheticGgufSpec {
                architecture: "llama".into(),
                name: "partial-no-kv-headers".into(),
                u32_kvs: vec![
                    ("llama.context_length".into(), 4096),
                    ("llama.block_count".into(), 4),
                ],
                bool_kvs: vec![],
                u32_array_kvs: vec![],
                string_array_kvs: vec![],
                tensors: vec![(
                    "output_norm.weight".into(),
                    vec![64],
                    crate::engine::GgmlType::F32,
                )],
            });
        let partial_path = dir.path().join("partial_metadata.gguf");
        std::fs::write(&partial_path, &partial_bytes).unwrap();
        let pf_partial = crate::engine::inspect_gguf_file(&partial_path).unwrap();
        let mut ample_live_hw = sim_hw.clone();
        ample_live_hw.simulated = false;

        let startup_partial_err = verify_measured_gguf_budget_fits_hardware_profile(
            &partial_path,
            "partial-startup",
            4096,
            Some(crate::engine::KvPrecision::Q8_0),
            true,
            &ample_live_hw,
        )
        .expect_err("partial GGUF metadata (defaults_used=true) must fail live startup");
        assert!(startup_partial_err
            .to_string()
            .contains("incomplete_gguf_kv_metadata"));

        let ext_partial_err = validate_external_llama_server_ram_fit_for_hardware(
            &ample_live_hw,
            "partial-external",
            Some(&pf_partial),
            4096,
            false,
        )
        .expect_err("partial GGUF metadata (defaults_used=true) must fail external launch");
        assert!(ext_partial_err
            .to_string()
            .contains("incomplete_gguf_kv_metadata"));

        // 5. `record_degraded_boot_shutdown_outcome` does NOT latch normal Windows
        //    `LeaderReapedGroupUnverified` into `LATCHED_DEGRADED_BOOT_SHUTDOWN`!
        clear_latched_boot_shutdown_outcomes_for_tests();
        record_degraded_boot_shutdown_outcome(&LlamaShutdownOutcome::LeaderReapedGroupUnverified);
        assert_eq!(
            shutdown_background_boot_server(),
            LlamaShutdownOutcome::NoActiveServer,
            "LeaderReapedGroupUnverified must not poison process-global LATCHED_DEGRADED_BOOT_SHUTDOWN"
        );
        clear_latched_boot_shutdown_outcomes_for_tests();
    }

    #[tokio::test]
    async fn a_p2_21_process_offline_mode_refuses_llama_server_and_model_downloads() {
        let _env = crate::test_support::EnvGuard::capture(&[
            "SELFWARE_OFFLINE",
            "HF_HUB_OFFLINE",
            "TRANSFORMERS_OFFLINE",
        ]);
        std::env::remove_var("SELFWARE_OFFLINE");
        std::env::remove_var("HF_HUB_OFFLINE");
        std::env::remove_var("TRANSFORMERS_OFFLINE");
        let _offline = crate::boot::offline_fallback::ScopedProcessOfflineMode::enter(true);

        let tmp = tempfile::tempdir().unwrap();
        let rt_spec = &LLAMA_SERVER_RUNTIMES[0];
        let rt_dest = tmp.path().join(rt_spec.archive_name);
        let rt_err = download_verified_archive(tmp.path(), &rt_dest, rt_spec)
            .await
            .expect_err("process offline latch must refuse llama-server runtime download");
        assert!(
            rt_err.to_string().contains("offline_egress_blocked"),
            "unexpected rt_err: {rt_err}"
        );
        assert!(!rt_dest.exists());

        let bm = &BOOT_MODELS[0];
        let dl_spec = VerifiedDownloadSpec {
            id: bm.id.to_string(),
            url: bm.url.to_string(),
            file_name: bm.file_name.to_string(),
            expected_sha256: bm.sha256.to_string(),
            expected_size_bytes: Some(bm.size_bytes),
            enforce_disk_reserve: false,
            simulated_free_disk_mb: None,
        };
        let model_dest = tmp.path().join(bm.file_name);
        let model_err = download_verified_model_file_core_with_disk_probe(
            tmp.path(),
            &model_dest,
            &dl_spec,
            None,
            None,
            None,
            1024 * 1024,
            |_| (100 * 1024, true),
        )
        .await
        .expect_err("process offline latch must refuse boot model download");
        assert!(
            model_err.to_string().contains("offline_egress_blocked"),
            "unexpected model_err: {model_err}"
        );
        assert!(!model_dest.exists());
    }

    #[test]
    fn verify_model_file_spec_requires_64_hex_sha256_and_all_boot_models_are_pinned() {
        for spec in BOOT_MODELS {
            assert!(
                spec.size_bytes > 0,
                "BOOT_MODELS `{}` must have non-zero size_bytes",
                spec.id
            );
            assert!(
                is_valid_sha256_hex(spec.sha256),
                "BOOT_MODELS `{}` must carry a 64-hex SHA-256 pin, got `{}`",
                spec.id,
                spec.sha256
            );
        }

        let tmp = tempfile::tempdir().unwrap();
        let gguf_path = tmp.path().join("synthetic.gguf");
        write_test_gguf(&gguf_path, "gemma3", 1);
        let len = std::fs::metadata(&gguf_path).unwrap().len();
        let real_sha: &'static str = Box::leak(sha256_file(&gguf_path).unwrap().into_boxed_str());

        for bad_sha in [
            "",
            "   ",
            "906f29fc5343b33a",
            "zzzzzzzzzzzzzzzzzzzzzzzzzzzzzzzzzzzzzzzzzzzzzzzzzzzzzzzzzzzzzzzz",
        ] {
            let unpinned = BootModelSpec {
                id: "test-unpinned",
                file_name: "synthetic.gguf",
                url: "https://127.0.0.1/synthetic.gguf",
                sha256: bad_sha,
                size_bytes: len,
                description: "Unpinned test spec",
            };
            assert!(
                !verify_model_file_spec(&gguf_path, &unpinned).unwrap(),
                "verify_model_file_spec must reject non-64-hex sha256 `{bad_sha}`"
            );
            assert!(
                !verify_catalog_model_file_cached(&gguf_path, &unpinned),
                "verify_catalog_model_file_cached must reject non-64-hex sha256 `{bad_sha}`"
            );
        }

        let pinned = BootModelSpec {
            id: "test-pinned",
            file_name: "synthetic.gguf",
            url: "https://127.0.0.1/synthetic.gguf",
            sha256: real_sha,
            size_bytes: len,
            description: "Pinned test spec",
        };
        assert!(verify_model_file_spec(&gguf_path, &pinned).unwrap());
        assert!(verify_catalog_model_file_cached(&gguf_path, &pinned));
    }

    #[tokio::test]
    async fn ensure_pinned_boot_assistant_model_rejects_unpinned_valid_header_gguf() {
        let _guard = crate::test_support::EnvGuard::capture(&[
            "SELFWARE_BOOT_DIR",
            "SELFWARE_BOOT_MODEL",
            "SELFWARE_OFFLINE",
        ]);
        let _offline = crate::boot::offline_fallback::ScopedProcessOfflineMode::enter(true);

        let tmp = tempfile::tempdir().unwrap();
        let boot_dir = tmp.path().join("boot");
        std::fs::create_dir_all(&boot_dir).unwrap();
        std::env::remove_var("SELFWARE_BOOT_DIR");

        // 1. Valid-header GGUF (`tensor_count == 1 > 0`) via `SELFWARE_BOOT_MODEL` override:
        //    passes `validate_custom_boot_gemma3_gguf`, yet MUST be rejected by `ensure_pinned_boot_assistant_model`!
        let custom_gguf = tmp.path().join("valid-header-unpinned.gguf");
        write_test_gguf(&custom_gguf, "gemma3", 1);
        assert!(
            validate_custom_boot_gemma3_gguf(&custom_gguf).is_ok(),
            "fixture must be a valid gemma3 GGUF with tensor_count > 0"
        );
        std::env::set_var("SELFWARE_BOOT_MODEL", &custom_gguf);
        let override_err = ensure_pinned_boot_assistant_model(&boot_dir)
            .await
            .expect_err("unpinned valid-header SELFWARE_BOOT_MODEL must fail closed");
        let override_msg = format!("{override_err:#}");
        assert!(
            override_msg.contains("refusing unverified boot-assistant model override"),
            "expected explicit unverified override rejection, got: {override_msg}"
        );
        let classified = crate::cli::classify_boot_assistant_provision_error(override_err);
        assert_eq!(
            crate::errors::get_exit_code(&classified),
            crate::errors::EXIT_SAFETY_ERROR,
            "unverified SELFWARE_BOOT_MODEL override must classify as EXIT_SAFETY_ERROR (5)"
        );

        // 2. Staged fine-tuned GGUF (`functiongemma-270m-boot-rlvr-q8_0.gguf`, `tensor_count > 0`)
        //    inside `boot_dir` (plus same-size unpinned `functiongemma-270m-it-UD-Q6_K_XL.gguf`)
        //    MUST NOT be accepted as ready by `ensure_pinned_boot_assistant_model` or `ensure_model`!
        std::env::remove_var("SELFWARE_BOOT_MODEL");
        let staged_ft = boot_dir.join(FINETUNED_BOOT_MODEL_FILENAMES[0]);
        write_test_gguf(&staged_ft, "gemma3", 1);
        let same_size_shipped = model_path_in(&boot_dir);
        write_test_gguf(&same_size_shipped, "gemma3", 1);
        std::fs::OpenOptions::new()
            .write(true)
            .open(&same_size_shipped)
            .unwrap()
            .set_len(MODEL_SIZE_BYTES)
            .unwrap();
        assert_eq!(
            std::fs::metadata(&same_size_shipped).unwrap().len(),
            MODEL_SIZE_BYTES
        );
        assert!(validate_custom_boot_gemma3_gguf(&same_size_shipped).is_ok());

        let staged_err = ensure_model(&boot_dir).await.expect_err(
            "staged/same-size valid-header GGUF without pinned SHA-256 must fail closed",
        );
        let staged_msg = format!("{staged_err:#}");
        assert!(
            staged_msg.contains("failed sha256 verification")
                || staged_msg.contains("offline_egress_blocked"),
            "unexpected error for unpinned staged/same-size GGUF: {staged_msg}"
        );
    }

    #[tokio::test]
    async fn ensure_model_spec_rejects_unpinned_valid_header_gguf_override_and_staged_files() {
        let _guard = crate::test_support::EnvGuard::capture(&[
            "SELFWARE_BOOT_DIR",
            "SELFWARE_BOOT_MODEL",
            "SELFWARE_OFFLINE",
        ]);
        let _offline = crate::boot::offline_fallback::ScopedProcessOfflineMode::enter(true);

        let tmp = tempfile::tempdir().unwrap();
        let boot_dir = tmp.path().join("boot");
        std::fs::create_dir_all(&boot_dir).unwrap();
        std::env::remove_var("SELFWARE_BOOT_DIR");

        let spec = shipped_boot_model_spec();

        // 1. Valid-header GGUF (`tensor_count == 1 > 0`) via `SELFWARE_BOOT_MODEL`:
        let custom_gguf = tmp.path().join("Selfware-FunctionGemma-270M-custom.gguf");
        write_test_gguf(&custom_gguf, "gemma3", 1);
        assert!(
            validate_custom_boot_gemma3_gguf(&custom_gguf).is_ok(),
            "fixture must pass header-only gemma3 inspection"
        );
        std::env::set_var("SELFWARE_BOOT_MODEL", &custom_gguf);
        let override_err = ensure_model_spec(&boot_dir, spec)
            .await
            .expect_err("ensure_model_spec must reject unpinned SELFWARE_BOOT_MODEL GGUF");
        let override_msg = format!("{override_err:#}");
        assert!(
            override_msg.contains("refusing unverified boot-assistant model override"),
            "expected explicit unverified override rejection, got: {override_msg}"
        );

        // 2. Staged `Selfware-FunctionGemma-270M-*.gguf`, `FINETUNED_BOOT_MODEL_FILENAMES`,
        //    and header-only `functiongemma-270m-it-UD-Q6_K_XL.gguf` in `boot_dir`:
        std::env::remove_var("SELFWARE_BOOT_MODEL");
        let staged_v7 = boot_dir.join("Selfware-FunctionGemma-270M-Unified-v7.gguf");
        write_test_gguf(&staged_v7, "gemma3", 1);
        assert!(validate_custom_boot_gemma3_gguf(&staged_v7).is_ok());

        let staged_rlvr = boot_dir.join(FINETUNED_BOOT_MODEL_FILENAMES[0]);
        write_test_gguf(&staged_rlvr, "gemma3", 1);
        assert!(validate_custom_boot_gemma3_gguf(&staged_rlvr).is_ok());

        let header_only_shipped = model_path_in(&boot_dir);
        write_test_gguf(&header_only_shipped, "gemma3", 1);
        assert!(validate_custom_boot_gemma3_gguf(&header_only_shipped).is_ok());

        let staged_err = ensure_model_spec(&boot_dir, spec)
            .await
            .expect_err("ensure_model_spec must reject staged/header-only GGUFs in boot_dir");
        let staged_msg = format!("{staged_err:#}");
        assert!(
            staged_msg.contains("failed sha256 verification"),
            "expected sha256 verification failure on header-only GGUF, got: {staged_msg}"
        );
    }

    #[test]
    fn windows_default_selfware_local_model_cache_allowed_without_weakening_allowlist_guard() {
        // FG-WIN-008: Selfware's own `%LOCALAPPDATA%\selfware\boot` and `...\models`
        // (including Windows `\\?\` canonicalized paths) are accepted as host model
        // caches while remaining strictly blocked for agent `[safety] allowed_paths`.
        for allowed in [
            r"C:\Users\alice\AppData\Local\selfware\boot",
            r"C:\Users\alice\AppData\Local\selfware\boot\functiongemma-270m-it-UD-Q6_K_XL.gguf",
            r"\\?\C:\Users\alice\AppData\Local\selfware\boot",
            r"C:\Users\alice\AppData\Local\selfware\models\lfm3.gguf",
            "/Users/alice/AppData/Local/selfware/boot",
        ] {
            assert!(
                crate::safety::functiongemma_guardrail::is_disallowed_host_model_cache_target(
                    allowed
                )
                .is_none(),
                "host model cache validator should permit Selfware cache path `{allowed}`"
            );
            assert!(
                crate::safety::functiongemma_guardrail::is_disallowed_allowlist_target(allowed)
                    .is_some(),
                "workspace allowlist guardrail must still block AppData path `{allowed}`"
            );
        }

        // Non-cache AppData paths, parent root, wildcards, traversal, and nested sensitive dirs stay blocked.
        for blocked in [
            r"C:\Users\alice\AppData",
            r"C:\Users\alice\AppData\Local\selfware",
            r"C:\Users\alice\AppData\Roaming\selfware\boot",
            r"C:\Users\alice\AppData\Local\Google\Chrome",
            r"C:\Users\alice\AppData\Local\selfware\boot\**",
            r"C:\Users\*\AppData\Local\selfware\boot",
            r"C:\Users\alice\AppData\Local\selfware\boot\..\secrets",
            r"C:\Users\alice\AppData\Local\selfware\boot\.ssh",
            r"C:\Users\alice\AppData\Local\selfware\boot\appdata",
        ] {
            assert!(
                crate::safety::functiongemma_guardrail::is_disallowed_host_model_cache_target(
                    blocked
                )
                .is_some(),
                "host model cache validator must still block `{blocked}`"
            );
        }
    }

    #[test]
    fn find_boot_model_spec_matches_spaced_gguf_names_and_cached_sha256_invalidates_on_tamper() {
        for (spaced, expected_id) in [
            ("LFM3 Omni 2B Looped Latent v2.1", LFM3_LOOPED_MODEL_ID),
            ("Inkling 2 Mini GSQ-RCO", INKLING_2_MINI_MODEL_ID),
            ("Ternary Bonsai 2.5 27B", BONSAI_27B_MODEL_ID),
            ("LFM3 1.7B", "lfm3-1.7b-gsq-1gb"),
            ("Functiongemma 270M It", SHIPPED_BOOT_MODEL_ID),
        ] {
            let found = find_boot_model_spec(spaced)
                .unwrap_or_else(|| panic!("expected find_boot_model_spec to resolve `{spaced}`"));
            assert_eq!(found.id, expected_id);
            assert!(
                crate::boot::endpoint_scout::boot_model_ids_agree(spaced, expected_id),
                "boot_model_ids_agree must agree on `{spaced}` <-> `{expected_id}`"
            );
        }

        let tmp = tempfile::tempdir().unwrap();
        let gguf_path = tmp.path().join("fast_boot_cache.gguf");
        write_test_gguf(&gguf_path, "gemma3", 1);
        let len = std::fs::metadata(&gguf_path).unwrap().len();
        let real_sha: &'static str = Box::leak(sha256_file(&gguf_path).unwrap().into_boxed_str());
        let spec = BootModelSpec {
            id: "test-fast-cache",
            file_name: "fast_boot_cache.gguf",
            url: "https://127.0.0.1/fast_boot_cache.gguf",
            sha256: real_sha,
            size_bytes: len,
            description: "Fast stat-cached GGUF test",
        };

        assert!(verify_model_file_spec(&gguf_path, &spec).unwrap());
        let loaded = crate::engine::gguf_loader::GgufModelFile::open(&gguf_path).unwrap();
        assert_eq!(loaded.sha256_hex(), real_sha);
        drop(loaded);

        // Mutating file bytes (updating mtime/inode) must invalidate cached digest and reject!
        std::thread::sleep(std::time::Duration::from_millis(15));
        let mut tampered = std::fs::read(&gguf_path).unwrap();
        let last = tampered.len() - 1;
        tampered[last] ^= 0xFF;
        std::fs::write(&gguf_path, &tampered).unwrap();
        assert!(
            !verify_model_file_spec(&gguf_path, &spec).unwrap(),
            "tampered GGUF bytes must invalidate stat-fingerprint digest cache and fail closed"
        );
    }
}
