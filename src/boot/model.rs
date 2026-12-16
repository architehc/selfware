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

/// Look up a pinned local CPU helper model by id, context-tagged alias, or filename.
/// Context-tagged LFM3 aliases (`lfm3-1.7b-gsq`, `lfm3-1.7b-gsq-64k`,
/// `lfm3-1.7b-gsq-128k`, `lfm3-1.7b-gsq-256k`) resolve to the 1GB `IQ4_XS_RCO`
/// GGUF spec unless `slq` is in the alias. FunctionGemma aliases
/// (`functiongemma-270m-it`, `functiongemma-270m`, `functiongemma`) resolve to
/// the `boot-assistant` spec (`functiongemma-270m-it-UD-Q6_K_XL.gguf`).
pub fn find_boot_model_spec(id_or_file: &str) -> Option<&'static BootModelSpec> {
    let needle = id_or_file.trim();
    if let Some(exact) = BOOT_MODELS
        .iter()
        .find(|m| m.id.eq_ignore_ascii_case(needle) || m.file_name.eq_ignore_ascii_case(needle))
    {
        return Some(exact);
    }
    let lower = needle.to_ascii_lowercase();
    if lower.starts_with("lfm3-1.7b") || lower.starts_with("lfm3 1.7b") {
        if lower.contains("slq") {
            return BOOT_MODELS.iter().find(|m| m.id == "lfm3-1.7b-gsq-slq");
        }
        return BOOT_MODELS.iter().find(|m| m.id == "lfm3-1.7b-gsq-1gb");
    }
    if lower.starts_with("functiongemma") || lower.ends_with("/functiongemma-270m-it") {
        return BOOT_MODELS.iter().find(|m| m.id == "boot-assistant");
    }
    if lower.contains("bonsai") || lower.contains("ptq1_0") || lower.contains("ptq1") {
        return BOOT_MODELS.iter().find(|m| m.id == BONSAI_27B_MODEL_ID);
    }
    if lower.contains("inkling-2")
        || lower.contains("inkling 2")
        || lower.contains("inkling2")
        || lower == "inkling"
    {
        return BOOT_MODELS.iter().find(|m| m.id == INKLING_2_MINI_MODEL_ID);
    }
    None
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
    if lower.ends_with("-256k") {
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

/// sha256 hex digest of a file, streamed (the model is 639MB — never read it
/// into memory).
pub fn sha256_file(path: &Path) -> Result<String> {
    let mut file =
        std::fs::File::open(path).with_context(|| format!("opening {}", path.display()))?;
    let mut hasher = Sha256::new();
    std::io::copy(&mut file, &mut hasher)?;
    Ok(format!("{:x}", hasher.finalize()))
}

/// Verify `path` against a specific [`BootModelSpec`]: regular-file and size
/// gates first (cheap), then the full streamed sha256 digest.
pub fn verify_model_file_spec(path: &Path, spec: &BootModelSpec) -> Result<bool> {
    let meta =
        std::fs::symlink_metadata(path).with_context(|| format!("stat {}", path.display()))?;
    if meta.file_type().is_symlink() || !meta.file_type().is_file() {
        return Ok(false);
    }
    if meta.len() != spec.size_bytes {
        return Ok(false);
    }
    Ok(sha256_file(path)? == spec.sha256)
}

/// Whether the file at `path` matches any pinned model in [`BOOT_MODELS`].
pub fn verify_any_boot_model_file(path: &Path) -> Result<Option<&'static BootModelSpec>> {
    let meta =
        std::fs::symlink_metadata(path).with_context(|| format!("stat {}", path.display()))?;
    if meta.file_type().is_symlink() || !meta.file_type().is_file() {
        return Ok(None);
    }
    let len = meta.len();
    let Some(spec) = BOOT_MODELS.iter().find(|s| s.size_bytes == len) else {
        return Ok(None);
    };
    if sha256_file(path)? == spec.sha256 {
        Ok(Some(spec))
    } else {
        Ok(None)
    }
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
    if meta.file_type().is_symlink() || !meta.file_type().is_file() {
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
            if candidate.is_file() {
                return Some(candidate);
            }
        }
    }
    None
}

/// Pure resolution rule for the `llama-server` binary: the `LLAMA_SERVER`
/// env var wins, then whatever a bundled/PATH lookup found. Extracted from
/// [`find_llama_server`] so tests don't depend on the host machine.
pub fn resolve_llama_server(env_val: Option<String>, path_hit: Option<PathBuf>) -> Option<PathBuf> {
    if let Some(p) = env_val {
        if !p.trim().is_empty() {
            return Some(PathBuf::from(p));
        }
    }
    path_hit
}

/// Find `llama-server`:
/// 1. `LLAMA_SERVER` env var
/// 2. Bundled beside the `selfware` executable (`<exe_dir>/bin/llama-server[.exe]` or `<exe_dir>/llama-server[.exe]`)
/// 3. Installed under `boot_dir()` (`~/.local/share/selfware/boot/bin/llama-server[.exe]`)
/// 4. `PATH` lookup (`llama-server.exe` on Windows, `llama-server` on Unix)
pub fn find_llama_server() -> Option<PathBuf> {
    let env_val = std::env::var("LLAMA_SERVER").ok();
    let exe_dir = std::env::current_exe()
        .ok()
        .and_then(|p| p.parent().map(Path::to_path_buf));
    let bundled_hit = bundled_llama_server_candidates(exe_dir.as_deref(), &boot_dir())
        .into_iter()
        .find(|p| p.is_file());
    let path_hit =
        bundled_hit.or_else(|| find_llama_server_in_path(std::env::var_os("PATH").as_deref()));
    resolve_llama_server(env_val, path_hit)
}

/// Marker file recording the SHA-256 archive digest of the extracted `llama-server`
/// runtime under `boot_dir()/bin/`, so upgrades (e.g. `b12110` -> `b12859`) refresh
/// stale cached binaries automatically.
pub const LLAMA_RUNTIME_MARKER_FILE: &str = ".runtime-sha256";

/// Check whether `bin_dir/.runtime-sha256` matches `expected_sha256`.
pub fn runtime_marker_matches(bin_dir: &Path, expected_sha256: &str) -> bool {
    let marker = bin_dir.join(LLAMA_RUNTIME_MARKER_FILE);
    std::fs::read_to_string(marker)
        .ok()
        .is_some_and(|s| s.trim().eq_ignore_ascii_case(expected_sha256.trim()))
}

fn write_runtime_marker(bin_dir: &Path, sha256: &str) -> Result<()> {
    let marker = bin_dir.join(LLAMA_RUNTIME_MARKER_FILE);
    std::fs::write(&marker, format!("{}\n", sha256.trim()))
        .with_context(|| format!("writing runtime marker {}", marker.display()))
}

fn is_usable_executable_file(path: &Path) -> bool {
    let Ok(meta) = std::fs::metadata(path) else {
        return false;
    };
    if !meta.is_file() || meta.len() == 0 {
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
        let _ = std::fs::remove_file(&archive_path);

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
                "extracted {} at {} is empty or not executable",
                LLAMA_SERVER_BIN_NAME,
                found_staged_bin.display()
            );
        }

        let source_dir = found_staged_bin.parent().unwrap_or(&staged_extract_dir);
        if bin_dir.exists() {
            let backup_dir = dir.join(format!(".llama-backup-{}", uuid::Uuid::new_v4()));
            std::fs::rename(bin_dir, &backup_dir)
                .with_context(|| format!("backing up {} before runtime swap", bin_dir.display()))?;
            if let Err(err) = std::fs::rename(source_dir, bin_dir) {
                let _ = std::fs::rename(&backup_dir, bin_dir);
                return Err(err).with_context(|| {
                    format!("swapping staged runtime into {}", bin_dir.display())
                });
            }
            let _ = std::fs::remove_dir_all(&backup_dir);
        } else {
            std::fs::rename(source_dir, bin_dir)
                .with_context(|| format!("moving staged runtime into {}", bin_dir.display()))?;
        }

        let _ = std::fs::remove_file(legacy_root_bin);
        if !is_usable_executable_file(expected_bin) {
            bail!(
                "swapped {} into {} but {} was not found",
                spec.archive_name,
                bin_dir.display(),
                expected_bin.display()
            );
        }
        write_runtime_marker(bin_dir, spec.sha256)?;
        Ok(expected_bin.to_path_buf())
    }
    .await;

    let _ = std::fs::remove_dir_all(&stage_dir);
    stage_result
}

/// Inner implementation of [`ensure_llama_server`] parameterized over the
/// platform [`LlamaServerRuntimeSpec`] and `PATH` environment for hermetic testing.
pub(crate) async fn ensure_llama_server_with_spec(
    dir: &Path,
    spec_opt: Option<&LlamaServerRuntimeSpec>,
    path_env: Option<&std::ffi::OsStr>,
) -> Result<PathBuf> {
    let bin_dir = dir.join("bin");
    let expected_bin = bin_dir.join(LLAMA_SERVER_BIN_NAME);
    let legacy_root_bin = dir.join(LLAMA_SERVER_BIN_NAME);

    if expected_bin.is_file() {
        match spec_opt {
            Some(spec) if runtime_marker_matches(&bin_dir, spec.sha256) => {
                return Ok(expected_bin);
            }
            None => {
                return Ok(expected_bin);
            }
            Some(spec) => {
                if !crate::output::is_tui_active() {
                    eprintln!(
                        "  Cached llama-server in {} predates pinned runtime {} — refreshing...",
                        bin_dir.display(),
                        spec.archive_name
                    );
                }
            }
        }
    } else if legacy_root_bin.is_file() {
        if spec_opt.is_none() {
            return Ok(legacy_root_bin);
        }
    } else if let Some(path_hit) = find_llama_server_in_path(path_env) {
        return Ok(path_hit);
    }

    let Some(spec) = spec_opt else {
        bail!("{}", LLAMA_INSTALL_HINT);
    };

    match stage_and_install_llama_runtime(dir, &bin_dir, &expected_bin, &legacy_root_bin, spec)
        .await
    {
        Ok(installed) => Ok(installed),
        Err(err) => {
            if let Some(path_hit) = find_llama_server_in_path(path_env) {
                if !crate::output::is_tui_active() {
                    eprintln!(
                        "  Warning: could not refresh pinned llama-server runtime ({err:#}); falling back to PATH binary {}.",
                        path_hit.display()
                    );
                }
                return Ok(path_hit);
            }
            if is_usable_executable_file(&expected_bin) {
                if !crate::output::is_tui_active() {
                    eprintln!(
                        "  Warning: could not refresh pinned llama-server runtime ({err:#}); retaining cached binary {}.",
                        expected_bin.display()
                    );
                }
                return Ok(expected_bin);
            }
            if is_usable_executable_file(&legacy_root_bin) {
                if !crate::output::is_tui_active() {
                    eprintln!(
                        "  Warning: could not refresh pinned llama-server runtime ({err:#}); retaining cached binary {}.",
                        legacy_root_bin.display()
                    );
                }
                return Ok(legacy_root_bin);
            }
            Err(err)
        }
    }
}

/// Ensure `llama-server` is available for the current platform:
/// 1. Honors an explicit `LLAMA_SERVER` environment override immediately.
/// 2. Uses a release-bundled `<exe_dir>/bin/llama-server` when present.
/// 3. Reuses `dir/bin/llama-server` ONLY when its `.runtime-sha256` marker
///    matches the pinned `ggml-org/llama.cpp` `b12859` digest (refreshing stale
///    cached binaries such as `b12110` automatically via an atomic staging dir
///    so an existing binary is never deleted before replacement succeeds).
/// 4. Falls back to `PATH` lookup if no cached binary is installed yet (or if a
///    refresh fails offline), or downloads, SHA-256-verifies, and extracts the
///    pinned `b12859` archive for the host OS/arch into `dir/bin/`.
pub async fn ensure_llama_server(dir: &Path) -> Result<PathBuf> {
    if let Ok(env_val) = std::env::var("LLAMA_SERVER") {
        let trimmed = env_val.trim();
        if !trimmed.is_empty() {
            return Ok(PathBuf::from(trimmed));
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
                if candidate.is_file() {
                    return Ok(candidate);
                }
            }
        }
    }

    ensure_llama_server_with_spec(
        dir,
        current_platform_llama_runtime_spec(),
        std::env::var_os("PATH").as_deref(),
    )
    .await
}

async fn download_verified_archive(
    dir: &Path,
    dest: &Path,
    spec: &LlamaServerRuntimeSpec,
) -> Result<()> {
    use futures::StreamExt;

    std::fs::create_dir_all(dir).with_context(|| format!("creating {}", dir.display()))?;
    if !crate::output::is_tui_active() {
        println!(
            "  Downloading llama-server runtime {} ({} MB)...",
            spec.archive_name,
            spec.size_bytes / 1_000_000
        );
    }
    let mut builder = reqwest::Client::builder().timeout(Duration::from_secs(600));
    if spec
        .url
        .trim_start()
        .to_ascii_lowercase()
        .starts_with("https://")
    {
        builder = builder.https_only(true);
    } else if crate::config::is_local_endpoint(spec.url) {
        builder = builder.no_proxy();
    }
    let client = builder.build()?;
    let resp = client
        .get(spec.url)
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
    if sha256_file(&partial)? != spec.sha256 {
        bail!(
            "downloaded llama-server archive {} failed sha256 verification (expected {})",
            spec.archive_name,
            spec.sha256
        );
    }
    crate::session::checkpoint::replace_atomically(&partial, dest)
        .with_context(|| format!("moving {} into place", dest.display()))?;
    temp_guard.disarm();
    Ok(())
}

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
/// executable or under `dir`) and passes integrity verification.
pub async fn ensure_model_spec(dir: &Path, spec: &BootModelSpec) -> Result<PathBuf> {
    let exe_dir = std::env::current_exe()
        .ok()
        .and_then(|p| p.parent().map(Path::to_path_buf));
    let env_override = std::env::var("SELFWARE_BOOT_MODEL").ok();
    if spec.id == SHIPPED_BOOT_MODEL_ID {
        let cwd = std::env::current_dir().ok();
        let allow_repo_fallback = is_default_boot_dir_without_env_override(dir);
        if let Some(resolved) = resolve_boot_assistant_override_or_staged(
            dir,
            env_override.as_deref(),
            exe_dir.as_deref(),
            cwd.as_deref(),
            allow_repo_fallback,
        )? {
            return Ok(resolved);
        }
        if allow_repo_fallback {
            if let Some(manifest_staged) = resolve_manifest_staged_finetuned_boot_model()? {
                return Ok(manifest_staged);
            }
        }
    }

    let path = dir.join(spec.file_name);
    if let Ok(meta) = std::fs::symlink_metadata(&path) {
        if meta.file_type().is_file() && verify_model_file_spec(&path, spec)? {
            return Ok(path);
        }
        if !crate::output::is_tui_active() {
            eprintln!(
                "  boot model at {} failed sha256 verification — deleting and re-downloading.",
                path.display()
            );
        }
        std::fs::remove_file(&path)?;
    }
    if let Some(bundled) = bundled_model_candidates(exe_dir.as_deref(), env_override.as_deref())
        .into_iter()
        .find(|candidate| verify_model_file_spec(candidate, spec).unwrap_or(false))
    {
        return Ok(bundled);
    }
    download_model_spec(dir, &path, spec).await?;
    if !verify_model_file_spec(&path, spec)? {
        std::fs::remove_file(&path).ok();
        bail!(
            "downloaded boot model {} failed sha256 verification (expected {}, size {} bytes) — refusing to use it. File deleted; check your network/mirror and retry.",
            spec.file_name,
            spec.sha256,
            spec.size_bytes
        );
    }
    Ok(path)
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

/// Ensure the support-system model exists (either pre-bundled next to the
/// executable or under `dir`) and passes integrity verification.
/// Downloads `functiongemma-270m-it-UD-Q6_K_XL.gguf` (273 MiB) first so the user
/// has an instant `< 500 MiB` RAM support assistant to inspect hardware readiness
/// and choose their next model (`LFM3-1.7B-GSQ` 64k/128k/256k or remote endpoints).
pub async fn ensure_model(dir: &Path) -> Result<PathBuf> {
    let exe_dir = std::env::current_exe()
        .ok()
        .and_then(|p| p.parent().map(Path::to_path_buf));
    let cwd = std::env::current_dir().ok();
    let env_override = std::env::var("SELFWARE_BOOT_MODEL").ok();
    let allow_repo_fallback = is_default_boot_dir_without_env_override(dir);
    if let Some(resolved) = resolve_boot_assistant_override_or_staged(
        dir,
        env_override.as_deref(),
        exe_dir.as_deref(),
        cwd.as_deref(),
        allow_repo_fallback,
    )? {
        return Ok(resolved);
    }
    if allow_repo_fallback {
        if let Some(manifest_staged) = resolve_manifest_staged_finetuned_boot_model()? {
            return Ok(manifest_staged);
        }
    }

    let path = model_path_in(dir);
    if let Ok(meta) = std::fs::symlink_metadata(&path) {
        if meta.file_type().is_file() && verify_model_file(&path)? {
            return Ok(path);
        }
        if !crate::output::is_tui_active() {
            eprintln!(
                "  boot model at {} failed sha256 verification — deleting and re-downloading.",
                path.display()
            );
        }
        std::fs::remove_file(&path)?;
    }
    let lfm3_path = dir.join(LFM3_1GB_MODEL_FILE_NAME);
    if let Ok(meta) = std::fs::symlink_metadata(&lfm3_path) {
        if meta.file_type().is_file() && verify_model_file(&lfm3_path)? {
            return Ok(lfm3_path);
        }
        if !crate::output::is_tui_active() {
            eprintln!(
                "  boot model at {} failed sha256 verification — deleting and re-downloading.",
                lfm3_path.display()
            );
        }
        std::fs::remove_file(&lfm3_path)?;
    }
    if let Some(bundled) = find_bundled_model() {
        return Ok(bundled);
    }
    ensure_model_spec(dir, shipped_boot_model_spec()).await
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
    let speed_mibs = if elapsed_secs > 0.05 {
        dl_mib / elapsed_secs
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
    format!(
        "  [{bar}] {pct:>5.1}%  {dl_mib:>6.1} / {total_mib:.1} MiB  ({speed_mibs:>5.1} MiB/s, {eta_str})"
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
    let disk_badge = if !readiness.disk_measured {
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
    let disk_line = if readiness.disk_measured {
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
            let _ = std::fs::remove_file(path);
        }
    }
}

async fn download_model_spec(dir: &Path, dest: &Path, spec: &BootModelSpec) -> Result<()> {
    use futures::StreamExt;
    use std::io::IsTerminal;

    std::fs::create_dir_all(dir).with_context(|| format!("creating {}", dir.display()))?;
    let default_ctx = resolve_boot_model_context(Some(spec.id), None);
    let mem = measure_memory_snapshot();
    let (avail_disk_mb, disk_measured) = detect_available_disk_measured(dir);
    let readiness = evaluate_model_resource_readiness_with_measurement(
        spec,
        default_ctx,
        false,
        mem.system_available_mb,
        mem.measured,
        avail_disk_mb,
        disk_measured,
    );
    if !crate::output::is_tui_active() {
        println!(
            "{}",
            format_download_preflight_banner(spec, dest, &readiness)
        );
    }
    validate_download_disk_preflight(spec, dir, &readiness)?;
    let mut builder = reqwest::Client::builder()
        .connect_timeout(Duration::from_secs(10))
        .read_timeout(Duration::from_secs(60))
        .timeout(Duration::from_secs(3600));
    if spec
        .url
        .trim_start()
        .to_ascii_lowercase()
        .starts_with("https://")
    {
        builder = builder.https_only(true);
    } else if crate::config::is_local_endpoint(spec.url) {
        builder = builder.no_proxy();
    }
    let client = builder.build()?;
    let resp = client
        .get(spec.url)
        .send()
        .await
        .context("starting model download")?;
    if !resp.status().is_success() {
        bail!("model download returned HTTP {}", resp.status());
    }
    if let Some(content_len) = resp.content_length() {
        if content_len != spec.size_bytes {
            bail!(
                "model download reported unexpected Content-Length {} (expected {} bytes)",
                content_len,
                spec.size_bytes
            );
        }
    }
    let (partial, mut file) = crate::session::checkpoint::create_atomic_temp_file(dest, 0o600)
        .with_context(|| format!("creating a temporary model beside {}", dest.display()))?;
    let mut temp_guard = TempFileGuard::new(partial.clone());
    let tui_active = crate::output::is_tui_active();
    let is_tty = !tui_active && std::io::stdout().is_terminal();
    let start_instant = std::time::Instant::now();
    let step_bytes = (spec.size_bytes / 10).max(16 * 1024 * 1024);
    let download_result = async {
        let mut stream = resp.bytes_stream();
        let mut downloaded: u64 = 0;
        let mut next_report: u64 = step_bytes;
        let mut last_tty_update = std::time::Instant::now();
        while let Some(chunk) = stream.next().await {
            let chunk = chunk.context("model download stream")?;
            downloaded = check_download_progress(downloaded, chunk.len(), spec.size_bytes)?;
            file.write_all(&chunk)?;
            let elapsed = start_instant.elapsed().as_secs_f64();
            if is_tty {
                if last_tty_update.elapsed() >= Duration::from_millis(120)
                    || downloaded == spec.size_bytes
                {
                    print!(
                        "\r{}",
                        format_download_progress_bar(downloaded, spec.size_bytes, elapsed)
                    );
                    let _ = std::io::stdout().flush();
                    last_tty_update = std::time::Instant::now();
                }
            } else if !tui_active && (downloaded >= next_report || downloaded == spec.size_bytes) {
                println!(
                    "{}",
                    format_download_progress_bar(downloaded, spec.size_bytes, elapsed)
                );
                next_report = downloaded.saturating_add(step_bytes);
            }
        }
        if is_tty {
            println!();
        }
        check_download_complete(downloaded, spec.size_bytes)?;
        file.sync_all()?;
        Ok::<(), anyhow::Error>(())
    }
    .await;
    drop(file);
    download_result?;
    crate::session::checkpoint::replace_atomically(&partial, dest)
        .with_context(|| format!("moving {} into place", dest.display()))?;
    temp_guard.disarm();
    if !tui_active {
        println!(
            "  [PASS] Downloaded {} ({:.1} MiB) — verifying SHA256 integrity...",
            spec.file_name,
            spec.size_bytes as f64 / (1024.0 * 1024.0)
        );
    }
    Ok(())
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

/// Detect `(available_disk_mb, measured)` on the mount point containing
/// `target_dir` via `sysinfo::Disks` (picks the longest matching mount prefix).
/// Returns `(0, false)` when no mount matches `target_dir` or the mount reports
/// zero total capacity, so callers never mistake an unknown/unmounted path for `FITS`.
pub fn detect_available_disk_measured(target_dir: &Path) -> (u64, bool) {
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
        Some(disk) if disk.total_space() > 0 => (disk.available_space() / (1024 * 1024), true),
        _ => (0, false),
    }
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
    if !readiness.disk_measured {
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
        check_download_disk_reserve_with_measurement(
            spec,
            false,
            readiness.available_disk_mb,
            readiness.disk_measured,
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
    let has_sized_file = |p: &Path| {
        std::fs::symlink_metadata(p)
            .map(|m| {
                !m.file_type().is_symlink() && m.file_type().is_file() && m.len() == spec.size_bytes
            })
            .unwrap_or(false)
    };
    let model_path = dir.join(spec.file_name);
    let model_already_downloaded = has_sized_file(&model_path)
        || bundled_model_candidates(
            std::env::current_exe()
                .ok()
                .and_then(|p| p.parent().map(Path::to_path_buf))
                .as_deref(),
            std::env::var("SELFWARE_BOOT_MODEL").ok().as_deref(),
        )
        .into_iter()
        .any(|p| has_sized_file(&p));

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

    if health_model.is_none()
        && !health_engine_proof
        && !is_native_engine
        && entries.iter().any(|&(_, entry_proof)| entry_proof)
    {
        let props_url = format!("http://127.0.0.1:{}/props", port);
        if let Some(props_id) = query_llama_server_props_identity(client, &props_url, None).await {
            health_model = Some(props_id.model);
            health_engine_proof = true;
        }
    }

    // Both `/health` and `/v1/models` must succeed: `/health` (or verified
    // upstream `llama-server` `/props` telemetry when `/health` is bare
    // `{"status":"ok"}`) must supply a non-empty model identity that agrees
    // with the accepted `/v1/models` row, and either `/health`/`/props` or
    // the row must carry llama/native engine proof.
    let Some(ref hm) = health_model else {
        return false;
    };
    entries.iter().any(|&(id, entry_proof)| {
        model_id_matches_boot_expectation(id, expected_model, is_native_engine)
            && (health_engine_proof || entry_proof)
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
/// from a `/props` JSON payload (`default_generation_settings.n_ctx > 0`,
/// `total_slots` or `build_info` proof, and `model_alias` or `model_path`).
pub(crate) fn extract_llama_props_identity(json: &serde_json::Value) -> Option<LlamaPropsIdentity> {
    let n_ctx = extract_llama_props_n_ctx(json)?;
    let has_llama_props_proof = json.get("total_slots").and_then(|v| v.as_u64()).is_some()
        || json
            .get("build_info")
            .and_then(|v| v.as_str())
            .is_some_and(|s| !s.trim().is_empty());
    if !has_llama_props_proof {
        return None;
    }
    let alias = json
        .get("model_alias")
        .and_then(|v| v.as_str())
        .map(str::trim)
        .filter(|s| !s.is_empty())
        .map(String::from);
    let from_path = json
        .get("model_path")
        .and_then(|v| v.as_str())
        .map(str::trim)
        .filter(|s| !s.is_empty())
        .and_then(|p| std::path::Path::new(p).file_name().and_then(|f| f.to_str()))
        .map(str::trim)
        .filter(|s| !s.is_empty())
        .map(String::from);
    let model = alias.or(from_path)?;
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

/// Query `http://127.0.0.1:<port>/props` for the live `n_ctx` window allocated
/// by `llama-server` (`AGENTS.md` Rule 4: record measured active `-c` window
/// rather than assuming the requested argument).
pub(crate) async fn query_llama_server_props_n_ctx(
    client: &reqwest::Client,
    port: u16,
) -> Option<usize> {
    let url = format!("http://127.0.0.1:{}/props", port);
    let resp = client.get(&url).send().await.ok()?;
    if !resp.status().is_success() {
        return None;
    }
    let json = resp.json::<serde_json::Value>().await.ok()?;
    extract_llama_props_n_ctx(&json)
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
    for port in BOOT_PORT_RANGE {
        if is_boot_server_healthy_for_model(port, expected_model).await {
            return Some(port);
        }
    }
    None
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
}

static BACKGROUND_BOOT_SERVER: std::sync::OnceLock<std::sync::Mutex<Option<LlamaServerGuard>>> =
    std::sync::OnceLock::new();

static BACKGROUND_NATIVE_SERVER: std::sync::OnceLock<
    std::sync::Mutex<Option<NativeBootServerGuard>>,
> = std::sync::OnceLock::new();

static BACKGROUND_NATIVE_PORT: std::sync::atomic::AtomicU16 = std::sync::atomic::AtomicU16::new(0);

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

pub(crate) async fn shutdown_native_boot_server_async() {
    if let Some(guard) = take_native_boot_server() {
        guard.handle.shutdown().await;
    }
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
    let fully_measured = mem.measured && disk_measured;
    let trust_badge = if fully_measured {
        "`[TRUST: MEASURED_HARDWARE]`"
    } else {
        "`[TRUST: PARTIAL_UNMEASURED_HARDWARE]`"
    };

    let fit_verdict = if !fully_measured {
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
    // 1. Endpoint Scout selection prompt (`Verified live candidates:` or `Probed healthy endpoints:`)
    if user_prompt.contains("Verified live candidates:")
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
/// `resolve_auto_kv_plan_with_provenance` choose `Q8_0` when RAM fits (avoiding
/// 2-bit V logit drift) and `RotatedQ4_0` on tight RAM.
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
    let path_owned = model_path.to_path_buf();
    let env_kv = std::env::var("SELFWARE_KV_PRECISION").ok();
    let kv_override =
        resolve_boot_kv_override(alias, effective_ctx, explicit_kv, env_kv.as_deref());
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
    let bound_port = handle.port();
    let base_url = handle.base_url();
    if let Ok(mut slot) = background_native_server_slot().lock() {
        *slot = Some(NativeBootServerGuard {
            handle,
            alias: alias.to_string(),
            ctx_size: actual_ctx,
        });
    }
    BACKGROUND_NATIVE_PORT.store(bound_port, std::sync::atomic::Ordering::SeqCst);
    set_active_boot_server_kind(Some(crate::engine::EngineKind::InProcessRust));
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
        let (model_path, spec_id) = if let Some(spec) = effective_spec {
            (ensure_model_spec(&boot_dir(), spec).await?, spec.id)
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
                (ensure_model_spec(&boot_cache_dir, spec).await?, spec.id)
            }
        };
        let alias = requested_alias.unwrap_or(spec_id);
        let effective_ctx = resolve_boot_model_context(Some(alias), ctx_size);
        let target_port = find_available_boot_port().unwrap_or(SERVER_PORT);

        let gguf_arch = crate::engine::inspect_gguf_file(&model_path)
            .ok()
            .map(|pf| pf.architecture);
        let arch_supported = gguf_arch
            .as_deref()
            .is_some_and(is_natively_supported_architecture);

        if force_native && !arch_supported {
            bail!(
                "SELFWARE_NATIVE_ENGINE=1 requested, but `{alias}` (architecture `{}`) is not yet supported by Selfware's pure-Rust in-process engine (supported: gemma3, lfm3, qwen35, inkling2_loop, llama, qwen2, qwen3, mistral)",
                gguf_arch.as_deref().unwrap_or("unknown")
            );
        }

        let has_external_llama = find_llama_server().is_some();
        if should_use_in_process_rust_boot(
            force_native,
            prefer_external_llama,
            has_external_llama,
            arch_supported,
        ) {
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
            let preflight = crate::engine::inspect_gguf_file(&model_path).ok();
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

/// Cleanly terminate any background `llama-server` child started by
/// [`ensure_background_boot_server`], any in-process pure-Rust neural server
/// (`EngineKind::InProcessRust`), AND any in-process `StubHarness` TCP
/// listener started by [`ensure_embedded_functiongemma_server`], resetting
/// `EMBEDDED_FUNCTIONGEMMA_PORT` and `BACKGROUND_NATIVE_PORT` to `0`.
pub fn shutdown_background_boot_server() {
    if let Some(mutex) = BACKGROUND_BOOT_SERVER.get() {
        if let Ok(mut slot) = mutex.lock() {
            let _ = slot.take();
        }
    }
    if let Some(guard) = take_native_boot_server() {
        drop(guard);
    }
    shutdown_embedded_functiongemma_server();
    set_active_boot_server_kind(None);
}

/// Running llama-server child. Killing on drop means a Ctrl-C or early return
/// never leaks a model server holding RAM.
pub struct LlamaServerGuard {
    child: Child,
    pub port: u16,
    pub alias: String,
    pub ctx_size: usize,
}

impl LlamaServerGuard {
    pub fn base_url(&self) -> String {
        format!("http://127.0.0.1:{}/v1", self.port)
    }
}

impl Drop for LlamaServerGuard {
    fn drop(&mut self) {
        let _ = self.child.kill();
        let _ = self.child.wait();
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

    let mut file = std::fs::File::open(log_path).ok()?;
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

    scaled_spec_mb.max(pf_mb)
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
        return Ok(());
    }

    if hw.ram_available_mb < required_mb {
        bail!(
            "insufficient measured available RAM to launch llama-server for `{alias}` at ctx={ctx_size}: requires {required_mb} MiB, measured {} MiB available",
            hw.ram_available_mb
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
    let preflight = arg_model_path
        .as_deref()
        .and_then(|p| crate::engine::inspect_gguf_file(p).ok());
    validate_external_llama_server_ram_fit_for_hardware(
        hw,
        alias,
        preflight.as_ref(),
        launched_ctx,
        gpu_offload_planned,
    )?;
    if let Some(ac) = arg_ctx {
        if ac > ctx_size {
            bail!(
                "cannot launch llama-server for `{alias}`: argv context window ({ac}) exceeds fit-checked `ctx_size` ({ctx_size})"
            );
        }
    }

    let log_dir = boot_dir();
    let _ = std::fs::create_dir_all(&log_dir);
    let stderr_log_path = log_dir.join("llama-server.stderr.log");
    let stderr_stdio = std::fs::OpenOptions::new()
        .create(true)
        .write(true)
        .truncate(true)
        .open(&stderr_log_path)
        .map(Stdio::from)
        .unwrap_or_else(|_| Stdio::null());

    let mut cmd = Command::new(binary);
    cmd.sanitized_gpu_env()
        .args(args)
        .stdout(Stdio::null())
        .stderr(stderr_stdio);
    for (k, v) in extra_env {
        cmd.env(k, v);
    }
    let mut child = cmd
        .spawn()
        .with_context(|| format!("spawning {}", binary.display()))?;

    let client = reqwest::Client::builder()
        .no_proxy()
        .redirect(reqwest::redirect::Policy::none())
        .timeout(Duration::from_secs(2))
        .build()?;
    let deadline = std::time::Instant::now() + Duration::from_secs(120);
    loop {
        if let Some(status) = child.try_wait()? {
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
                let _ = child.kill();
                let _ = child.wait();
                bail!(
                    "llama-server for `{}` on port {} did not report a positive active `n_ctx` on `/props`",
                    alias,
                    actual_port
                );
            };
            if live_ctx > launched_ctx {
                if let Err(err) = validate_external_llama_server_ram_fit_for_hardware(
                    hw,
                    alias,
                    preflight.as_ref(),
                    live_ctx,
                    gpu_offload_planned,
                ) {
                    let _ = child.kill();
                    let _ = child.wait();
                    return Err(err);
                }
            }
            if live_ctx < ctx_size {
                if context_explicit {
                    let _ = child.kill();
                    let _ = child.wait();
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
            return Ok(LlamaServerGuard {
                child,
                port: actual_port,
                alias: alias.to_string(),
                ctx_size: live_ctx,
            });
        }
        if std::time::Instant::now() > deadline {
            let _ = child.kill();
            let _ = child.wait();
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
}
