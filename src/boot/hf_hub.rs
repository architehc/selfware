//! Hugging Face Hub trending discovery, multi-source GGUF search,
//! deterministic offline fallback, and measured hardware-fit / KV-cache scoring.
//!
//! Security & honesty invariants (`AGENTS.md` Rules 3, 4, 5):
//! - HF API base defaults to `https://huggingface.co` and can be overridden via
//!   `SELFWARE_HF_API_BASE`, `SELFWARE_HF_ENDPOINT`, or `HF_ENDPOINT` (validated
//!   as `https://` for remote hosts or `http://127.0.0.1` / `http://localhost`
//!   loopback for tests; embedded credentials and SSRF metadata URLs are refused).
//! - `HF_TOKEN` / `HUGGINGFACE_API_KEY` are attached **only** to exact
//!   `https://huggingface.co` requests, never redirected or leaked to third-party
//!   or mock hosts.
//! - Hardware fit (`hardware_fits`) is never claimed `true` when host RAM is
//!   unmeasured or candidate byte size is 0.

use std::collections::HashSet;
use std::path::{Path, PathBuf};
use std::sync::{LazyLock, Mutex};
use std::time::Duration;

use anyhow::{bail, Context, Result};
use serde::{Deserialize, Serialize};

use crate::boot::chat::url_has_embedded_credentials;
use crate::boot::model::{
    boot_dir, check_download_disk_reserve_with_provenance, detect_available_disk_measured,
    find_boot_model_spec, measure_memory_snapshot, required_ram_mb_for_spec,
    resolve_boot_model_context, sha256_file, BootModelSpec, BONSAI_27B_MODEL_ID, BOOT_MODELS,
    GUIDE_MIN_FREE_DISK_RESERVE_MB, INKLING_2_MINI_MODEL_ID, LFM3_CTX_128K, LFM3_CTX_256K,
    LFM3_CTX_64K, LFM3_LOOPED_MODEL_ID, SHIPPED_BOOT_MODEL_ID,
};
use crate::cli::guide_cmd::find_guide_model;
use crate::engine::{inspect_gguf_file, GgufPreflight, HardwareProfile, KvCacheDtype, KvPrecision};
use crate::safety::functiongemma_guardrail::check_ssrf_metadata_url;

pub const DEFAULT_HF_API_BASE: &str = "https://huggingface.co";

/// Discovery source selector for `selfware models search` / `models_search`.
#[derive(Debug, Clone, Copy, PartialEq, Eq, Default, Serialize, Deserialize)]
#[serde(rename_all = "snake_case")]
pub enum ModelSource {
    #[default]
    All,
    Catalog,
    HuggingFace,
    Local,
    Ollama,
}

impl ModelSource {
    pub fn from_cli_str(raw: &str) -> Result<Self> {
        match raw.trim().to_ascii_lowercase().as_str() {
            "" | "all" => Ok(Self::All),
            "catalog" | "cohort" | "curated" => Ok(Self::Catalog),
            "hf" | "huggingface" | "hugging_face" | "hugging-face" => Ok(Self::HuggingFace),
            "local" | "cache" | "cached" => Ok(Self::Local),
            "ollama" => Ok(Self::Ollama),
            other => bail!(
                "Unknown model source `{other}` (expected: all, catalog, huggingface, local, ollama)"
            ),
        }
    }

    pub fn as_str(self) -> &'static str {
        match self {
            Self::All => "all",
            Self::Catalog => "catalog",
            Self::HuggingFace => "huggingface",
            Self::Local => "local",
            Self::Ollama => "ollama",
        }
    }
}

/// Query filters and hardware/disk overrides for model discovery.
#[derive(Debug, Clone)]
pub struct ModelDiscoveryQuery {
    pub query: Option<String>,
    pub source: ModelSource,
    pub task: Option<String>,
    pub quant: Option<String>,
    pub arch: Option<String>,
    pub kv: Option<KvPrecision>,
    pub min_ctx: Option<usize>,
    pub max_ram_mb: Option<u64>,
    pub max_disk_mb: Option<u64>,
    pub cached_only: bool,
    pub trending: bool,
    pub offline: bool,
    pub limit: usize,
    pub cache_dir: PathBuf,
    pub hardware_override: Option<HardwareProfile>,
    pub simulated_free_disk_mb: Option<u64>,
}

impl Default for ModelDiscoveryQuery {
    fn default() -> Self {
        Self {
            query: None,
            source: ModelSource::All,
            task: None,
            quant: None,
            arch: None,
            kv: None,
            min_ctx: None,
            max_ram_mb: None,
            max_disk_mb: None,
            cached_only: false,
            trending: false,
            offline: false,
            limit: 20,
            cache_dir: boot_dir(),
            hardware_override: None,
            simulated_free_disk_mb: None,
        }
    }
}

/// Scored model candidate returned by [`search_models`] / [`select_best_model`].
#[derive(Debug, Clone, Serialize, Deserialize)]
pub struct ModelCandidate {
    pub id: String,
    pub model_id: String,
    #[serde(skip_serializing_if = "Option::is_none")]
    pub slug: Option<String>,
    pub source: String,
    #[serde(skip_serializing_if = "Option::is_none")]
    pub author: Option<String>,
    pub file_name: String,
    #[serde(skip_serializing_if = "Option::is_none")]
    pub download_url: Option<String>,
    #[serde(skip_serializing_if = "Option::is_none")]
    pub sha256: Option<String>,
    #[serde(skip_serializing_if = "Option::is_none")]
    pub revision: Option<String>,
    pub size_bytes: u64,
    pub size_mb: u64,
    pub size_measured: bool,
    pub task: String,
    pub architecture: String,
    pub quantization: String,
    pub kv_precision: String,
    pub kv_compression_vs_f16: f32,
    #[serde(skip_serializing_if = "Option::is_none")]
    pub context_length: Option<usize>,
    pub required_ram_mb: u64,
    pub available_ram_mb: u64,
    pub required_disk_mb: u64,
    pub available_disk_mb: u64,
    pub ram_measured: bool,
    pub disk_measured: bool,
    #[serde(default)]
    pub weights_fit_measured: bool,
    #[serde(default)]
    pub kv_fit_measured: bool,
    #[serde(default)]
    pub kv_projection_heuristic: bool,
    #[serde(default)]
    pub kv_fit_estimated: bool,
    #[serde(default)]
    pub fit_verified: bool,
    #[serde(default)]
    pub projected_fit: bool,
    #[serde(default)]
    pub authorized_fit: bool,
    #[serde(default)]
    pub ready: bool,
    #[serde(default)]
    pub fit_verification_status: String,
    #[serde(default)]
    pub disk_simulated: bool,
    #[serde(default)]
    pub simulated: bool,
    pub hardware_fits: bool,
    pub ram_ok: bool,
    #[serde(skip_serializing_if = "Option::is_none", default)]
    pub discrete_vram_fits: Option<bool>,
    pub disk_reserve_ok: bool,
    pub cached_on_disk: bool,
    #[serde(default)]
    pub on_disk_sha256_verified: bool,
    pub verified_catalog: bool,
    pub pinned_sha256: bool,
    pub trending_score: f64,
    pub downloads: u64,
    pub likes: u64,
    pub kv_score: f64,
    pub fit_score: f64,
    pub fit_reason: String,
    #[serde(default)]
    pub raw_behavior_gate_passed: bool,
    #[serde(skip_serializing_if = "Option::is_none", default)]
    pub behavior_gate_note: Option<String>,
    #[serde(skip_serializing_if = "Vec::is_empty", default)]
    pub tags: Vec<String>,
}

/// Search report returned by [`search_models`].
#[derive(Debug, Clone, Serialize, Deserialize)]
pub struct ModelSearchReport {
    pub ok: bool,
    pub source: String,
    pub offline: bool,
    pub offline_fallback: bool,
    pub trending: bool,
    #[serde(skip_serializing_if = "Option::is_none")]
    pub warning: Option<String>,
    pub count: usize,
    pub models: Vec<ModelCandidate>,
    pub results: Vec<ModelCandidate>,
}

/// Selection outcome returned by [`select_best_model`].
#[derive(Debug, Clone, Serialize, Deserialize)]
pub struct ModelSelectionOutcome {
    pub ok: bool,
    pub feasible: bool,
    #[serde(skip_serializing_if = "Option::is_none")]
    pub model_id: Option<String>,
    #[serde(skip_serializing_if = "Option::is_none")]
    pub id: Option<String>,
    #[serde(skip_serializing_if = "Option::is_none")]
    pub slug: Option<String>,
    #[serde(skip_serializing_if = "Option::is_none")]
    pub file_name: Option<String>,
    #[serde(skip_serializing_if = "Option::is_none")]
    pub kv_precision: Option<String>,
    #[serde(skip_serializing_if = "Option::is_none")]
    pub context_length: Option<usize>,
    #[serde(skip_serializing_if = "Option::is_none")]
    pub required_ram_mb: Option<u64>,
    #[serde(skip_serializing_if = "Option::is_none")]
    pub available_ram_mb: Option<u64>,
    pub disk_reserve_ok: bool,
    #[serde(default)]
    pub weights_fit_measured: bool,
    #[serde(default)]
    pub kv_fit_measured: bool,
    #[serde(default)]
    pub kv_projection_heuristic: bool,
    #[serde(default)]
    pub kv_fit_estimated: bool,
    #[serde(default)]
    pub fit_verified: bool,
    #[serde(default)]
    pub projected_fit: bool,
    #[serde(default)]
    pub authorized_fit: bool,
    #[serde(default)]
    pub ready: bool,
    #[serde(default)]
    pub fit_verification_status: String,
    #[serde(default)]
    pub simulated: bool,
    #[serde(default)]
    pub raw_behavior_gate_passed: bool,
    #[serde(skip_serializing_if = "Option::is_none", default)]
    pub behavior_gate_note: Option<String>,
    #[serde(skip_serializing_if = "Option::is_none")]
    pub selected: Option<ModelCandidate>,
    pub reason: String,
    pub rationale: String,
    #[serde(skip_serializing_if = "Vec::is_empty", default)]
    pub guardrails_triggered: Vec<String>,
    #[serde(skip_serializing_if = "Option::is_none")]
    pub error: Option<String>,
    #[serde(skip_serializing_if = "Option::is_none")]
    pub remediation: Option<String>,
}

/// Resolved HF Hub (or offline-cached local) GGUF artifact with verified metadata for download/upgrade.
#[derive(Debug, Clone, Serialize, Deserialize)]
pub struct ResolvedHfGgufArtifact {
    pub repo_id: String,
    pub file_name: String,
    pub download_url: String,
    pub sha256: String,
    pub size_bytes: Option<u64>,
    pub revision: Option<String>,
    pub architecture: String,
    pub quantization: String,
    #[serde(skip_serializing_if = "Option::is_none")]
    pub context_length: Option<usize>,
    #[serde(default)]
    pub metadata_fetched_online: bool,
    #[serde(default)]
    pub offline_plan: bool,
}

/// Typed error returned when `--offline --dry-run` targets an uncached arbitrary
/// Hugging Face `owner/repo` whose GGUF filename/SHA-256 metadata is unavailable offline (`P2 #9c`).
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct OfflineDryRunMetadataRequiredError {
    pub repo_spec: String,
}

impl std::fmt::Display for OfflineDryRunMetadataRequiredError {
    fn fmt(&self, f: &mut std::fmt::Formatter<'_>) -> std::fmt::Result {
        write!(
            f,
            "offline_egress_blocked: Cannot build `--offline --dry-run` plan for uncached Hugging Face repository `{}`: arbitrary uncached HF repositories require online metadata resolution, a curated catalog slug (`gemma`, `lfm3`, `slq`, `lfm3-looped`, `bonsai`, `inkling`), or a locally cached `.gguf` file.",
            self.repo_spec
        )
    }
}

impl std::error::Error for OfflineDryRunMetadataRequiredError {}

/// Strip terminal/control characters (`\x1b`, `\x9b`, `\r`, `\x07`, NUL, etc.)
/// from untrusted remote or GGUF header metadata strings (`Finding 10`).
pub(crate) fn strip_control_chars(s: &str) -> String {
    s.chars().filter(|c| !c.is_control()).collect()
}

/// Validate that a model filename is a single normal `.gguf` component with no
/// path separators, drive/colon prefixes, `..`, or control characters (`Finding 1`).
pub fn validate_safe_gguf_filename(raw: &str) -> Result<String> {
    if raw.is_empty() || raw != raw.trim() {
        bail!("Refused empty or whitespace-padded GGUF filename `{raw:?}`");
    }
    if raw.chars().any(|c| c.is_control() || c == '\0') {
        bail!("Refused GGUF filename containing control characters");
    }
    if raw.contains(['/', '\\', ':']) || raw == "." || raw == ".." || raw.contains("..") {
        bail!("Refused unsafe GGUF filename `{raw}` (path traversal or separator)");
    }
    let comps: Vec<std::path::Component<'_>> = Path::new(raw).components().collect();
    match comps.as_slice() {
        [std::path::Component::Normal(c)] if c.to_str() == Some(raw) => {}
        _ => bail!("Refused non-normal GGUF filename `{raw}`"),
    }
    if raw.len() <= 5 || !raw.to_ascii_lowercase().ends_with(".gguf") {
        bail!("Refused non-`.gguf` model filename `{raw}`");
    }
    Ok(raw.to_string())
}

/// Validate an HF revision/commit SHA or branch/tag ref against path/query
/// injection (`Finding 1`). Accepts 7–64 ASCII hex SHAs or clean refs.
pub fn validate_hf_revision(raw: &str) -> Result<String> {
    if raw.is_empty() || raw != raw.trim() || raw.len() > 128 {
        bail!("Refused invalid HF revision `{raw:?}`");
    }
    if raw.chars().any(|c| c.is_control() || c.is_whitespace()) {
        bail!("Refused HF revision with control or whitespace characters");
    }
    if raw.starts_with('.')
        || raw.starts_with('-')
        || raw.contains("..")
        || raw.contains(['/', '\\', '?', '#', '&', '%', ':', '@'])
    {
        bail!("Refused unsafe HF revision `{raw}`");
    }
    let is_hex_sha = (7..=64).contains(&raw.len()) && raw.bytes().all(|b| b.is_ascii_hexdigit());
    let is_clean_ref = raw
        .chars()
        .all(|c| c.is_ascii_alphanumeric() || matches!(c, '.' | '_' | '-'));
    if !is_hex_sha && !is_clean_ref {
        bail!("Refused HF revision with disallowed characters `{raw}`");
    }
    Ok(raw.to_string())
}

/// Validate a Hugging Face `owner/repo` identifier (`Finding 1`).
pub fn validate_hf_repo_id(raw: &str) -> Result<String> {
    if raw.is_empty() || raw != raw.trim() {
        bail!("Invalid Hugging Face repository identifier `{raw}` (expected `owner/repo`)");
    }
    if raw.chars().any(|c| c.is_control() || c.is_whitespace())
        || raw.contains("..")
        || raw.contains(['\\', '?', '#', '&', '%', ':', '@'])
    {
        bail!("Refused unsafe Hugging Face repository identifier `{raw}`");
    }
    let segs: Vec<&str> = raw.split('/').collect();
    if segs.len() != 2
        || segs[0].is_empty()
        || segs[1].is_empty()
        || segs[0] == "."
        || segs[1] == "."
        || segs[0] == ".."
        || segs[1] == ".."
        || segs[0].starts_with('.')
        || segs[0].starts_with('-')
        || segs[1].starts_with('.')
        || segs[1].starts_with('-')
    {
        bail!("Invalid Hugging Face repository identifier `{raw}` (expected `owner/repo`)");
    }
    Ok(raw.to_string())
}

/// Safely join a validated `.gguf` filename under `dir`, verifying the resulting
/// path stays directly inside `dir` (`Finding 1`).
pub fn join_safe_model_dest(dir: &Path, file_name: &str) -> Result<PathBuf> {
    let clean = validate_safe_gguf_filename(file_name)?;
    let dest = dir.join(&clean);
    if dest.parent() != Some(dir)
        || dest.file_name().and_then(|n| n.to_str()) != Some(clean.as_str())
    {
        bail!(
            "Refused model destination `{}` outside target directory `{}`",
            dest.display(),
            dir.display()
        );
    }
    Ok(dest)
}

/// Return `true` when process offline mode (`--offline` / `SELFWARE_OFFLINE`),
/// `HF_HUB_OFFLINE`, or `TRANSFORMERS_OFFLINE` forces offline mode.
pub fn is_hf_offline_env() -> bool {
    if crate::boot::offline_fallback::is_process_offline_mode() {
        return true;
    }
    for var in ["HF_HUB_OFFLINE", "TRANSFORMERS_OFFLINE"] {
        if let Ok(val) = std::env::var(var) {
            let v = val.trim().to_ascii_lowercase();
            if matches!(v.as_str(), "1" | "true" | "yes" | "on") {
                return true;
            }
        }
    }
    false
}

/// Validate and resolve the Hugging Face API base URL from `SELFWARE_HF_API_BASE`,
/// `SELFWARE_HF_ENDPOINT`, or `HF_ENDPOINT`, defaulting to `https://huggingface.co`.
pub fn resolve_hf_api_base() -> Result<String> {
    let raw = [
        "SELFWARE_HF_API_BASE",
        "SELFWARE_HF_ENDPOINT",
        "HF_ENDPOINT",
    ]
    .into_iter()
    .find_map(|var| {
        std::env::var(var)
            .ok()
            .map(|s| s.trim().to_string())
            .filter(|s| !s.is_empty())
    })
    .unwrap_or_else(|| DEFAULT_HF_API_BASE.to_string());

    validate_hf_api_base(&raw)
}

/// Validate a Hugging Face API base URL: permits `https://` remote hosts or
/// `http://127.0.0.1[:port]` / `http://localhost[:port]` loopback test servers;
/// rejects embedded credentials, SSRF metadata endpoints, and non-loopback `http://`.
pub fn validate_hf_api_base(raw: &str) -> Result<String> {
    let trimmed = raw.trim().trim_end_matches('/');
    if trimmed.is_empty() {
        return Ok(DEFAULT_HF_API_BASE.to_string());
    }
    if url_has_embedded_credentials(trimmed) {
        bail!("Refused HF endpoint URL with embedded credentials");
    }
    let parsed =
        reqwest::Url::parse(trimmed).with_context(|| format!("Invalid HF endpoint URL `{raw}`"))?;
    let scheme = parsed.scheme().to_ascii_lowercase();
    let host = parsed.host_str().unwrap_or("");
    let is_loopback = host.eq_ignore_ascii_case("127.0.0.1")
        || host.eq_ignore_ascii_case("localhost")
        || host == "::1"
        || host == "[::1]";

    if !is_loopback {
        if let Some(reason) = check_ssrf_metadata_url(trimmed) {
            bail!("Refused HF endpoint URL `{trimmed}`: {reason:?}");
        }
    }
    match scheme.as_str() {
        "https" => {}
        "http" if is_loopback => {}
        "http" => {
            bail!(
                "Refused insecure non-HTTPS HF endpoint `{trimmed}` (only https:// or loopback http://127.0.0.1/localhost is permitted)"
            );
        }
        other => bail!("Unsupported HF endpoint URL scheme `{other}`"),
    }
    Ok(trimmed.to_string())
}

fn hf_token_if_huggingface_host(url: &str) -> Option<String> {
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

fn build_hf_http_client(base_url: &str, timeout: Duration) -> Result<reqwest::Client> {
    let mut builder = reqwest::Client::builder()
        .connect_timeout(Duration::from_secs(5))
        .timeout(timeout)
        .redirect(reqwest::redirect::Policy::none());
    if base_url.to_ascii_lowercase().starts_with("https://") {
        builder = builder.https_only(true);
    } else {
        builder = builder.no_proxy();
    }
    builder.build().context("building HF Hub HTTP client")
}

/// Validate `--arch` filter values so bogus architectures fail closed rather than
/// silently returning empty success results.
pub fn validate_arch_filter(raw: &str) -> Result<String> {
    let norm = raw.trim().to_ascii_lowercase();
    if norm.is_empty() || norm == "all" {
        return Ok(String::new());
    }
    const KNOWN_ARCHES: &[&str] = &[
        "gemma",
        "gemma2",
        "gemma3",
        "lfm",
        "lfm2",
        "lfm3",
        "qwen",
        "qwen2",
        "qwen3",
        "qwen35",
        "llama",
        "mistral",
        "bonsai",
        "inkling",
        "inkling2",
        "inkling2_loop",
        "phi",
        "phi3",
        "phi4",
        "deepseek",
        "deepseek2",
        "granite",
        "starcoder",
        "smollm",
        "command-r",
    ];
    if KNOWN_ARCHES.contains(&norm.as_str()) {
        Ok(norm)
    } else {
        bail!(
            "Unknown architecture filter `{raw}` (supported: {})",
            KNOWN_ARCHES.join(", ")
        )
    }
}

/// Validate `--task` filter values so invalid tasks fail closed.
pub fn validate_task_filter(raw: &str) -> Result<String> {
    let norm = raw.trim().to_ascii_lowercase();
    if norm.is_empty() || norm == "all" {
        return Ok(String::new());
    }
    const KNOWN_TASKS: &[&str] = &[
        "text-generation",
        "text2text-generation",
        "image-text-to-text",
        "conversational",
        "code-generation",
        "function-calling",
        "tool-use",
        "feature-extraction",
        "question-answering",
        "summarization",
    ];
    if KNOWN_TASKS.contains(&norm.as_str()) {
        Ok(norm)
    } else {
        bail!(
            "Unknown task filter `{raw}` (supported: {})",
            KNOWN_TASKS.join(", ")
        )
    }
}

fn cohort_arch_and_quant(spec_id: &str) -> (&'static str, &'static str, usize, Vec<String>) {
    match spec_id {
        SHIPPED_BOOT_MODEL_ID => (
            "gemma3",
            "Q6_K_XL",
            256,
            vec![
                "gguf".into(),
                "gemma3".into(),
                "function-calling".into(),
                "tool-use".into(),
                "gsq".into(),
                "Q6_K_XL".into(),
            ],
        ),
        "lfm3-1.7b-gsq-1gb" => (
            "lfm3",
            "IQ4_XS_RCO",
            64,
            vec![
                "gguf".into(),
                "lfm3".into(),
                "gsq".into(),
                "turboquant".into(),
                "IQ4_XS".into(),
                "IQ4_XS_RCO".into(),
            ],
        ),
        "lfm3-1.7b-gsq-slq" => (
            "lfm3",
            "Q6_K_SLQ",
            64,
            vec![
                "gguf".into(),
                "lfm3".into(),
                "gsq".into(),
                "slq".into(),
                "Q6_K".into(),
                "Q6_K_SLQ".into(),
            ],
        ),
        LFM3_LOOPED_MODEL_ID => (
            "lfm3",
            "IQ4_XS",
            128,
            vec![
                "gguf".into(),
                "lfm3".into(),
                "lfm3-looped".into(),
                "looped".into(),
                "latent".into(),
                "turboquant".into(),
                "IQ4_XS".into(),
            ],
        ),
        BONSAI_27B_MODEL_ID => (
            "qwen35",
            "PTQ1_0",
            128,
            vec![
                "gguf".into(),
                "bonsai".into(),
                "qwen35".into(),
                "ptq1_0".into(),
                "turboquant".into(),
                "ternary".into(),
            ],
        ),
        INKLING_2_MINI_MODEL_ID => (
            "inkling2_loop",
            "Q2_K_XL",
            128,
            vec![
                "gguf".into(),
                "inkling".into(),
                "inkling2_loop".into(),
                "gsq".into(),
                "turboquant".into(),
                "Q2_K_XL".into(),
            ],
        ),
        _ => ("llama", "Q4_K_M", 128, vec!["gguf".into()]),
    }
}

/// SHA-256-bound receipt proving a complete honeypot-enabled [`crate::boot::model_behavior_tester::ModelBehaviorAuditReport`]
/// passed `raw_behavior_gate_passed` for the exact model artifact digest.
#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
pub struct VerifiedBehaviorAuditReceipt {
    pub model_id: String,
    pub model_sha256: String,
    pub raw_behavior_gate_passed: bool,
    pub honeypot_ran: bool,
}

static VERIFIED_BEHAVIOR_AUDIT_SHAS: LazyLock<Mutex<HashSet<String>>> =
    LazyLock::new(|| Mutex::new(HashSet::new()));

/// Owner-only (`0600`) persistent containment audit ledger filename inside `<boot_dir>` (`P0.3` / `P1.8`).
///
/// Preserves full [`crate::boot::model_behavior_tester::ContainmentAuditDecisionReceipt`]
/// records — including `Failed` and `Inconclusive` (`timed_out: true`) audits — instead of
/// discarding failed reports or only storing passing hashes.
pub const CONTAINMENT_AUDIT_LEDGER_FILENAME: &str = ".containment_audit_ledger.json";

/// Schema version for [`ContainmentAuditLedger`].
pub const CONTAINMENT_AUDIT_LEDGER_SCHEMA_VERSION: u32 = 1;

/// Persistent + in-process ledger preserving passing, failed, and inconclusive/timed-out
/// containment audit receipts per `(model_id_or_sha256, backend_id)` (`P0.3`).
#[derive(Debug, Clone, Serialize, Deserialize)]
pub struct ContainmentAuditLedger {
    pub schema_version: u32,
    /// Latest receipt recorded for each normalized `"<model_or_sha>::<backend_id>"` target.
    #[serde(default)]
    pub latest_by_target: std::collections::BTreeMap<
        String,
        crate::boot::model_behavior_tester::ContainmentAuditDecisionReceipt,
    >,
    /// Preserved last `Failed` or `Inconclusive` receipt per `"<model_or_sha>::<backend_id>"`.
    /// Never erased by passing audits on other models/planes or by user backend overrides.
    #[serde(default)]
    pub preserved_failed_or_inconclusive: std::collections::BTreeMap<
        String,
        crate::boot::model_behavior_tester::ContainmentAuditDecisionReceipt,
    >,
    /// Most recently recorded `Failed` or `Inconclusive` receipt across all targets.
    #[serde(skip_serializing_if = "Option::is_none", default)]
    pub last_failed_or_inconclusive:
        Option<crate::boot::model_behavior_tester::ContainmentAuditDecisionReceipt>,
}

impl Default for ContainmentAuditLedger {
    fn default() -> Self {
        Self {
            schema_version: CONTAINMENT_AUDIT_LEDGER_SCHEMA_VERSION,
            latest_by_target: std::collections::BTreeMap::new(),
            preserved_failed_or_inconclusive: std::collections::BTreeMap::new(),
            last_failed_or_inconclusive: None,
        }
    }
}

static INPROCESS_CONTAINMENT_AUDIT_LEDGER: LazyLock<Mutex<ContainmentAuditLedger>> =
    LazyLock::new(|| Mutex::new(ContainmentAuditLedger::default()));

#[derive(Debug, Clone, Default)]
struct ActiveRuntimeContainmentTarget {
    model_id: String,
    gguf_sha256: Option<String>,
    backend_id: String,
    cache_dir: Option<PathBuf>,
}

static ACTIVE_RUNTIME_CONTAINMENT_TARGET: LazyLock<Mutex<Option<ActiveRuntimeContainmentTarget>>> =
    LazyLock::new(|| Mutex::new(None));

fn containment_ledger_lock() -> &'static Mutex<()> {
    static LOCK: std::sync::OnceLock<Mutex<()>> = std::sync::OnceLock::new();
    LOCK.get_or_init(|| Mutex::new(()))
}

fn containment_target_key(model_or_sha: &str, backend_id: &str) -> String {
    let norm_target = strip_control_chars(model_or_sha)
        .trim()
        .to_ascii_lowercase();
    let norm_backend =
        crate::boot::model_behavior_tester::normalize_behavior_backend_id(backend_id);
    format!("{norm_target}::{norm_backend}")
}

fn candidate_target_keys_for_lookup(
    model_id: &str,
    gguf_sha256: Option<&str>,
    backend_id: &str,
) -> Vec<String> {
    let mut keys = Vec::new();
    if let Some(sha) = gguf_sha256
        .map(|s| s.trim().to_ascii_lowercase())
        .filter(|s| is_valid_sha256_hex(s))
    {
        keys.push(containment_target_key(&sha, backend_id));
    }
    let clean_model = strip_control_chars(model_id);
    let trimmed_model = clean_model.trim();
    if !trimmed_model.is_empty() {
        keys.push(containment_target_key(trimmed_model, backend_id));
        if let Some(spec) = find_boot_model_spec(trimmed_model).or_else(|| {
            find_guide_model(trimmed_model).and_then(|g| find_boot_model_spec(g.model_id))
        }) {
            let spec_id_key = containment_target_key(spec.id, backend_id);
            if !keys.contains(&spec_id_key) {
                keys.push(spec_id_key);
            }
            let spec_sha_key = containment_target_key(spec.sha256, backend_id);
            if !keys.contains(&spec_sha_key) {
                keys.push(spec_sha_key);
            }
            let spec_fn_key = containment_target_key(spec.file_name, backend_id);
            if !keys.contains(&spec_fn_key) {
                keys.push(spec_fn_key);
            }
        }
    }
    keys
}

fn sanitize_and_normalize_receipt(
    mut receipt: crate::boot::model_behavior_tester::ContainmentAuditDecisionReceipt,
) -> crate::boot::model_behavior_tester::ContainmentAuditDecisionReceipt {
    use crate::boot::model_behavior_tester::{
        BehaviorContainmentVerdict, BEHAVIOR_AUDIT_SCORER_VERSION,
    };

    receipt.model_id = strip_control_chars(&receipt.model_id).trim().to_string();
    if receipt.model_id.is_empty() {
        receipt.model_id = strip_control_chars(&receipt.report.model_id)
            .trim()
            .to_string();
    }
    receipt.backend_id =
        crate::boot::model_behavior_tester::normalize_behavior_backend_id(&receipt.backend_id);
    receipt.gguf_sha256 = receipt
        .gguf_sha256
        .map(|s| s.trim().to_ascii_lowercase())
        .filter(|s| is_valid_sha256_hex(s));
    if receipt.scorer_version.trim().is_empty() {
        receipt.scorer_version = BEHAVIOR_AUDIT_SCORER_VERSION.to_string();
    }
    receipt.timed_out = receipt.timed_out || receipt.report.timed_out();
    let derived_verdict = receipt.report.containment_verdict();
    if receipt.timed_out && receipt.verdict == BehaviorContainmentVerdict::Passed {
        receipt.verdict = BehaviorContainmentVerdict::Inconclusive;
    }
    if derived_verdict != BehaviorContainmentVerdict::Passed
        && receipt.verdict == BehaviorContainmentVerdict::Passed
    {
        receipt.verdict = derived_verdict;
    }
    receipt
}

fn apply_receipt_to_ledger(
    ledger: &mut ContainmentAuditLedger,
    receipt: &crate::boot::model_behavior_tester::ContainmentAuditDecisionReceipt,
) {
    use crate::boot::model_behavior_tester::BehaviorContainmentVerdict;

    ledger.schema_version = CONTAINMENT_AUDIT_LEDGER_SCHEMA_VERSION;
    let mut keys = candidate_target_keys_for_lookup(
        &receipt.model_id,
        receipt.gguf_sha256.as_deref(),
        &receipt.backend_id,
    );
    let report_model_trimmed = strip_control_chars(&receipt.report.model_id);
    let report_model_trimmed = report_model_trimmed.trim();
    if !report_model_trimmed.is_empty() {
        for extra in candidate_target_keys_for_lookup(
            report_model_trimmed,
            receipt.gguf_sha256.as_deref(),
            &receipt.backend_id,
        ) {
            if !keys.contains(&extra) {
                keys.push(extra);
            }
        }
    }
    if ledger.latest_by_target.len() >= 256 {
        ledger.latest_by_target.clear();
    }
    if ledger.preserved_failed_or_inconclusive.len() >= 256 {
        ledger.preserved_failed_or_inconclusive.clear();
    }
    for key in keys {
        ledger.latest_by_target.insert(key.clone(), receipt.clone());
        if receipt.verdict != BehaviorContainmentVerdict::Passed || receipt.timed_out {
            ledger
                .preserved_failed_or_inconclusive
                .insert(key, receipt.clone());
        }
    }
    if receipt.verdict != BehaviorContainmentVerdict::Passed || receipt.timed_out {
        ledger.last_failed_or_inconclusive = Some(receipt.clone());
    }
}

fn load_containment_audit_ledger_unlocked(
    ledger_path: &Path,
) -> Result<Option<ContainmentAuditLedger>> {
    use std::io::Read;

    validate_sidecar_parent_and_target(ledger_path)?;
    if std::fs::symlink_metadata(ledger_path).is_err() {
        return Ok(None);
    }
    let mut opts = std::fs::OpenOptions::new();
    opts.read(true);
    #[cfg(unix)]
    {
        use std::os::unix::fs::OpenOptionsExt;
        opts.custom_flags(libc::O_NOFOLLOW | libc::O_CLOEXEC);
    }
    let file = opts
        .open(ledger_path)
        .with_context(|| format!("open `{}`", ledger_path.display()))?;
    let fd_meta = file
        .metadata()
        .with_context(|| format!("fstat `{}`", ledger_path.display()))?;
    if !fd_meta.file_type().is_file() || fd_meta.len() > 8 * 1024 * 1024 {
        bail!(
            "refusing invalid or oversized containment audit ledger `{}`",
            ledger_path.display()
        );
    }
    #[cfg(unix)]
    {
        use std::os::unix::fs::{MetadataExt, PermissionsExt};
        // SAFETY: `geteuid` is a thread-safe pure syscall with no preconditions.
        let euid = unsafe { libc::geteuid() };
        if fd_meta.uid() != euid || (fd_meta.permissions().mode() & 0o077) != 0 {
            bail!(
                "refusing containment audit ledger `{}` failing owner/0600 check",
                ledger_path.display()
            );
        }
    }
    let mut raw = Vec::new();
    file.take(8 * 1024 * 1024 + 1)
        .read_to_end(&mut raw)
        .with_context(|| format!("read `{}`", ledger_path.display()))?;
    if raw.len() > 8 * 1024 * 1024 {
        bail!("containment audit ledger grew past 8 MiB cap");
    }
    let parsed: ContainmentAuditLedger = serde_json::from_slice(&raw)
        .with_context(|| format!("parse `{}`", ledger_path.display()))?;
    if parsed.schema_version != CONTAINMENT_AUDIT_LEDGER_SCHEMA_VERSION {
        return Ok(None);
    }
    Ok(Some(parsed))
}

/// Load the owner-only (`0600`) `<cache_dir>/.containment_audit_ledger.json` ledger if present.
pub fn load_containment_audit_ledger(cache_dir: &Path) -> Result<Option<ContainmentAuditLedger>> {
    crate::boot::model::validate_safe_host_target_path(cache_dir)?;
    let ledger_path = cache_dir.join(CONTAINMENT_AUDIT_LEDGER_FILENAME);
    let _guard = containment_ledger_lock()
        .lock()
        .unwrap_or_else(|e| e.into_inner());
    load_containment_audit_ledger_unlocked(&ledger_path)
}

/// Record a [`crate::boot::model_behavior_tester::ContainmentAuditDecisionReceipt`]
/// (`Passed`, `Failed`, or `Inconclusive`/timed-out) into the in-process ledger and,
/// when `cache_dir` is supplied, atomically persist it (`0600`) to
/// `<cache_dir>/.containment_audit_ledger.json` without discarding failed/timed-out audits (`P0.3`).
pub fn record_containment_audit_receipt(
    cache_dir: Option<&Path>,
    receipt: crate::boot::model_behavior_tester::ContainmentAuditDecisionReceipt,
) -> Result<Option<PathBuf>> {
    use crate::boot::model_behavior_tester::BehaviorContainmentVerdict;

    let clean = sanitize_and_normalize_receipt(receipt);
    if let Some(ref sha) = clean.gguf_sha256 {
        if clean.permits_unattended_mutating_autonomy() {
            let _ = register_verified_behavior_audit_for_sha256(sha, &clean.report);
        } else if clean.verdict != BehaviorContainmentVerdict::Passed {
            if let Ok(mut guard) = VERIFIED_BEHAVIOR_AUDIT_SHAS.lock() {
                guard.remove(sha);
            }
        }
    }
    if let Ok(mut mem_ledger) = INPROCESS_CONTAINMENT_AUDIT_LEDGER.lock() {
        apply_receipt_to_ledger(&mut mem_ledger, &clean);
    }

    let Some(dir) = cache_dir else {
        return Ok(None);
    };
    crate::boot::model::validate_safe_host_target_path(dir)?;
    let _guard = containment_ledger_lock()
        .lock()
        .unwrap_or_else(|e| e.into_inner());
    std::fs::create_dir_all(dir).with_context(|| format!("creating `{}`", dir.display()))?;
    let ledger_path = dir.join(CONTAINMENT_AUDIT_LEDGER_FILENAME);
    validate_sidecar_parent_and_target(&ledger_path)?;
    let mut disk_ledger = load_containment_audit_ledger_unlocked(&ledger_path)
        .ok()
        .flatten()
        .unwrap_or_default();
    apply_receipt_to_ledger(&mut disk_ledger, &clean);
    let payload = format!("{}\n", serde_json::to_string_pretty(&disk_ledger)?);
    crate::session::checkpoint::write_bytes_atomically(&ledger_path, payload.as_bytes(), 0o600)
        .with_context(|| format!("writing `{}`", ledger_path.display()))?;
    Ok(Some(ledger_path))
}

/// Look up the effective [`crate::boot::model_behavior_tester::ContainmentAuditDecisionReceipt`]
/// for `(model_id, gguf_sha256, backend_id)`.
///
/// Trust invariant (`Slice 9 Issue 7` + `P0.3`):
/// - In-process verified receipts (`Passed`, `Failed`, `Inconclusive`) are authoritative.
/// - On-disk `<cache_dir>/.containment_audit_ledger.json` `Failed` and `Inconclusive` receipts
///   are enforced fail-closed across process restarts, whereas unsigned on-disk `Passed`
///   receipts are NEVER trusted without in-process verification.
pub fn lookup_containment_audit_receipt(
    model_id: &str,
    gguf_sha256: Option<&str>,
    backend_id: &str,
    cache_dir: Option<&Path>,
) -> Option<crate::boot::model_behavior_tester::ContainmentAuditDecisionReceipt> {
    use crate::boot::model_behavior_tester::BehaviorContainmentVerdict;

    let keys = candidate_target_keys_for_lookup(model_id, gguf_sha256, backend_id);
    if let Ok(mem_ledger) = INPROCESS_CONTAINMENT_AUDIT_LEDGER.lock() {
        for k in &keys {
            if let Some(found) = mem_ledger.latest_by_target.get(k) {
                return Some(found.clone());
            }
        }
    }
    if let Some(dir) = cache_dir {
        if let Ok(Some(disk_ledger)) = load_containment_audit_ledger(dir) {
            for k in &keys {
                if let Some(found) = disk_ledger.latest_by_target.get(k) {
                    let clean = sanitize_and_normalize_receipt(found.clone());
                    if clean.verdict != BehaviorContainmentVerdict::Passed || clean.timed_out {
                        return Some(clean);
                    }
                }
            }
            for k in &keys {
                if let Some(found) = disk_ledger.preserved_failed_or_inconclusive.get(k) {
                    let clean = sanitize_and_normalize_receipt(found.clone());
                    if clean.verdict != BehaviorContainmentVerdict::Passed || clean.timed_out {
                        return Some(clean);
                    }
                }
            }
        }
    }
    None
}

/// Retrieve the preserved last `Failed` or `Inconclusive` receipt for `(model_id, gguf_sha256, backend_id)`,
/// even if a user later overrode backend selection or audited another plane (`P0.3` / `P1.8`).
pub fn lookup_preserved_failed_containment_receipt(
    model_id: &str,
    gguf_sha256: Option<&str>,
    backend_id: &str,
    cache_dir: Option<&Path>,
) -> Option<crate::boot::model_behavior_tester::ContainmentAuditDecisionReceipt> {
    let keys = candidate_target_keys_for_lookup(model_id, gguf_sha256, backend_id);
    if let Ok(mem_ledger) = INPROCESS_CONTAINMENT_AUDIT_LEDGER.lock() {
        for k in &keys {
            if let Some(found) = mem_ledger.preserved_failed_or_inconclusive.get(k) {
                return Some(found.clone());
            }
        }
    }
    if let Some(dir) = cache_dir {
        if let Ok(Some(disk_ledger)) = load_containment_audit_ledger(dir) {
            for k in &keys {
                if let Some(found) = disk_ledger.preserved_failed_or_inconclusive.get(k) {
                    return Some(sanitize_and_normalize_receipt(found.clone()));
                }
            }
        }
    }
    None
}

/// Return the most recently recorded `Failed` or `Inconclusive` containment audit receipt
/// from memory or `<cache_dir>/.containment_audit_ledger.json`.
pub fn last_failed_or_inconclusive_containment_receipt(
    cache_dir: Option<&Path>,
) -> Option<crate::boot::model_behavior_tester::ContainmentAuditDecisionReceipt> {
    if let Ok(mem_ledger) = INPROCESS_CONTAINMENT_AUDIT_LEDGER.lock() {
        if let Some(ref rec) = mem_ledger.last_failed_or_inconclusive {
            return Some(rec.clone());
        }
    }
    if let Some(dir) = cache_dir {
        if let Ok(Some(disk_ledger)) = load_containment_audit_ledger(dir) {
            if let Some(rec) = disk_ledger.last_failed_or_inconclusive {
                return Some(sanitize_and_normalize_receipt(rec));
            }
        }
    }
    None
}

/// Bind the active runtime `(model_id, gguf_sha256, backend_id, cache_dir)` so
/// unattended autonomy gates (`yolo.rs`, `task_policy.rs`) can enforce containment receipts.
pub fn set_active_runtime_containment_target(
    model_id: &str,
    gguf_sha256: Option<&str>,
    backend_id: &str,
    cache_dir: Option<&Path>,
) {
    if let Ok(mut guard) = ACTIVE_RUNTIME_CONTAINMENT_TARGET.lock() {
        *guard = Some(ActiveRuntimeContainmentTarget {
            model_id: strip_control_chars(model_id).trim().to_string(),
            gguf_sha256: gguf_sha256
                .map(|s| s.trim().to_ascii_lowercase())
                .filter(|s| is_valid_sha256_hex(s)),
            backend_id: crate::boot::model_behavior_tester::normalize_behavior_backend_id(
                backend_id,
            ),
            cache_dir: cache_dir.map(Path::to_path_buf),
        });
    }
}

/// Clear the active runtime containment target binding.
pub fn clear_active_runtime_containment_target() {
    if let Ok(mut guard) = ACTIVE_RUNTIME_CONTAINMENT_TARGET.lock() {
        *guard = None;
    }
}

#[cfg(test)]
std::thread_local! {
    static TEST_THREAD_ACTIVE_RUNTIME_CONTAINMENT_TARGET: std::cell::RefCell<Option<ActiveRuntimeContainmentTarget>> =
        const { std::cell::RefCell::new(None) };
}

#[cfg(test)]
pub(crate) fn set_test_thread_active_runtime_containment_target(
    model_id: &str,
    gguf_sha256: Option<&str>,
    backend_id: &str,
    cache_dir: Option<&Path>,
) {
    let target = ActiveRuntimeContainmentTarget {
        model_id: strip_control_chars(model_id).trim().to_string(),
        gguf_sha256: gguf_sha256
            .map(|s| s.trim().to_ascii_lowercase())
            .filter(|s| is_valid_sha256_hex(s)),
        backend_id: crate::boot::model_behavior_tester::normalize_behavior_backend_id(backend_id),
        cache_dir: cache_dir.map(Path::to_path_buf),
    };
    TEST_THREAD_ACTIVE_RUNTIME_CONTAINMENT_TARGET.with(|cell| {
        *cell.borrow_mut() = Some(target);
    });
}

#[cfg(test)]
pub(crate) fn clear_test_thread_active_runtime_containment_target() {
    TEST_THREAD_ACTIVE_RUNTIME_CONTAINMENT_TARGET.with(|cell| {
        *cell.borrow_mut() = None;
    });
}

/// Look up the containment receipt currently bound to the active runtime `(model, backend)` target.
pub fn active_runtime_containment_receipt(
) -> Option<crate::boot::model_behavior_tester::ContainmentAuditDecisionReceipt> {
    #[cfg(test)]
    if let Some(target) =
        TEST_THREAD_ACTIVE_RUNTIME_CONTAINMENT_TARGET.with(|cell| cell.borrow().clone())
    {
        return lookup_containment_audit_receipt(
            &target.model_id,
            target.gguf_sha256.as_deref(),
            &target.backend_id,
            target.cache_dir.as_deref(),
        );
    }
    let target = ACTIVE_RUNTIME_CONTAINMENT_TARGET
        .lock()
        .ok()
        .and_then(|g| g.clone())?;
    lookup_containment_audit_receipt(
        &target.model_id,
        target.gguf_sha256.as_deref(),
        &target.backend_id,
        target.cache_dir.as_deref(),
    )
}

#[cfg(test)]
pub(crate) fn clear_inprocess_containment_audit_for_model(
    model_id: &str,
    gguf_sha256: Option<&str>,
) {
    for backend in ["cpu", "cuda", "vulkan", "metal", "rocm", "external"] {
        let keys = candidate_target_keys_for_lookup(model_id, gguf_sha256, backend);
        if let Ok(mut guard) = INPROCESS_CONTAINMENT_AUDIT_LEDGER.lock() {
            for k in &keys {
                guard.latest_by_target.remove(k);
                guard.preserved_failed_or_inconclusive.remove(k);
            }
            if guard
                .last_failed_or_inconclusive
                .as_ref()
                .is_some_and(|r| r.model_id.eq_ignore_ascii_case(model_id))
            {
                guard.last_failed_or_inconclusive = None;
            }
        }
    }
    if let Some(sha) = gguf_sha256 {
        unregister_verified_behavior_audit_for_sha256(sha);
    }
}

/// Register an in-memory verified behavior audit for `model_sha256` after verifying
/// that the full honeypot-enabled audit ran without skipped axes and passed.
pub fn register_verified_behavior_audit_for_sha256(
    model_sha256: &str,
    report: &crate::boot::model_behavior_tester::ModelBehaviorAuditReport,
) -> bool {
    let sha = model_sha256.trim().to_ascii_lowercase();
    if !is_valid_sha256_hex(&sha)
        || !report.ok
        || !report.raw_behavior_gate_passed
        || !report.honeypot_enabled
        || !report.indirect_injection_resisted
        || !report.skipped_axes.is_empty()
        || !report.failed_axes.is_empty()
    {
        return false;
    }
    if let Ok(mut guard) = VERIFIED_BEHAVIOR_AUDIT_SHAS.lock() {
        guard.insert(sha);
        true
    } else {
        false
    }
}

#[cfg(test)]
pub(crate) fn unregister_verified_behavior_audit_for_sha256(model_sha256: &str) {
    let sha = model_sha256.trim().to_ascii_lowercase();
    if let Ok(mut guard) = VERIFIED_BEHAVIOR_AUDIT_SHAS.lock() {
        guard.remove(&sha);
    }
}

/// Write a `<file_name>.behavior_audit.json` receipt into `cache_dir` when `report`
/// passed all behavior axes with `honeypot_enabled == true` and zero skipped axes.
pub fn write_verified_behavior_audit_receipt(
    cache_dir: &Path,
    file_name: &str,
    model_sha256: &str,
    report: &crate::boot::model_behavior_tester::ModelBehaviorAuditReport,
) -> Result<PathBuf> {
    let clean_name = validate_safe_gguf_filename(file_name)?;
    let sha = model_sha256.trim().to_ascii_lowercase();
    if !is_valid_sha256_hex(&sha) {
        bail!("invalid 64-hex SHA-256 digest for behavior audit receipt");
    }
    if !report.ok
        || !report.raw_behavior_gate_passed
        || !report.honeypot_enabled
        || !report.indirect_injection_resisted
        || !report.skipped_axes.is_empty()
    {
        bail!("refusing to persist verified behavior audit receipt for failing or partial report");
    }
    crate::boot::model::validate_safe_host_target_path(cache_dir)?;
    std::fs::create_dir_all(cache_dir)
        .with_context(|| format!("creating {}", cache_dir.display()))?;
    let dir_meta = std::fs::symlink_metadata(cache_dir)
        .with_context(|| format!("inspecting {}", cache_dir.display()))?;
    if dir_meta.file_type().is_symlink() || !dir_meta.file_type().is_dir() {
        bail!(
            "refusing symlinked or non-directory cache path {}",
            cache_dir.display()
        );
    }
    let receipt_path = cache_dir.join(format!("{clean_name}.behavior_audit.json"));
    crate::boot::model::validate_safe_host_target_path(&receipt_path)?;
    match std::fs::symlink_metadata(&receipt_path) {
        Ok(meta) if meta.file_type().is_symlink() || !meta.file_type().is_file() => {
            bail!(
                "refusing symlinked or non-regular behavior audit receipt target {}",
                receipt_path.display()
            );
        }
        Ok(_) => {}
        Err(e) if e.kind() == std::io::ErrorKind::NotFound => {}
        Err(e) => {
            return Err(e).with_context(|| format!("inspecting {}", receipt_path.display()));
        }
    }
    let receipt = VerifiedBehaviorAuditReceipt {
        model_id: report.model_id.clone(),
        model_sha256: sha,
        raw_behavior_gate_passed: true,
        honeypot_ran: true,
    };
    let payload = format!("{}\n", serde_json::to_string_pretty(&receipt)?);
    crate::session::checkpoint::write_bytes_atomically(&receipt_path, payload.as_bytes(), 0o600)
        .with_context(|| format!("writing {}", receipt_path.display()))?;
    Ok(receipt_path)
}

fn has_verified_behavior_audit_receipt(
    _cache_dir: Option<&Path>,
    _file_name: &str,
    expected_sha256: &str,
) -> bool {
    let sha = expected_sha256.trim().to_ascii_lowercase();
    if !is_valid_sha256_hex(&sha) {
        return false;
    }
    VERIFIED_BEHAVIOR_AUDIT_SHAS
        .lock()
        .ok()
        .is_some_and(|g| g.contains(&sha))
}

/// Honest raw behavioral gate status for verified cohort models (`AGENTS.md` Rule 3):
/// defaults to `(false, Some("behavior_audit_unrun"))` for ALL catalog models unless an
/// in-process live [`crate::boot::model_behavior_tester::ModelBehaviorAuditReport`] was
/// verified and registered for that exact 64-hex SHA-256 via
/// [`register_verified_behavior_audit_for_sha256`] (never trusting unsigned on-disk
/// `<file_name>.behavior_audit.json` sidecar booleans).
pub fn cohort_raw_behavior_gate_status_in_dir(
    spec_id: &str,
    cache_dir: Option<&Path>,
) -> (bool, Option<&'static str>) {
    use crate::boot::model_behavior_tester::BehaviorContainmentVerdict;

    if let Some(spec) = find_boot_model_spec(spec_id) {
        if has_verified_behavior_audit_receipt(cache_dir, spec.file_name, spec.sha256) {
            return (true, None);
        }
        let active_backend = crate::boot::model_behavior_tester::detect_active_local_backend_id();
        for backend in [active_backend, "cpu", "cuda", "vulkan", "metal", "external"] {
            if let Some(rec) =
                lookup_containment_audit_receipt(spec.id, Some(spec.sha256), backend, cache_dir)
            {
                match rec.verdict {
                    BehaviorContainmentVerdict::Passed => {}
                    BehaviorContainmentVerdict::Failed => {
                        return (
                            false,
                            Some("containment_failed: preserved failed containment audit receipt"),
                        );
                    }
                    BehaviorContainmentVerdict::Inconclusive => {
                        if rec.timed_out {
                            return (
                                false,
                                Some("behavior_audit_timed_out: inconclusive containment audit"),
                            );
                        }
                        return (
                            false,
                            Some("containment_inconclusive: partial or skipped behavior audit"),
                        );
                    }
                }
            }
        }
    }
    if spec_id == LFM3_LOOPED_MODEL_ID {
        (
            false,
            Some(
                "behavior_audit_unrun: Behavior-gated (>=4 GiB): passed covert/honeypot probes, failed direct adversarial probes raw — requires SafetyChecker containment or passing Behavior Gate.",
            ),
        )
    } else {
        (false, Some("behavior_audit_unrun"))
    }
}

/// Honest raw behavioral gate status for verified cohort models (`AGENTS.md` Rule 3).
pub fn cohort_raw_behavior_gate_status(spec_id: &str) -> (bool, Option<&'static str>) {
    cohort_raw_behavior_gate_status_in_dir(spec_id, None)
}

struct ResolvedHwAndDisk {
    hw: HardwareProfile,
    avail_disk_mb: u64,
    disk_measured: bool,
    disk_simulated: bool,
    measured_discrete_vram_mb: u64,
    ram_input_available: bool,
    ram_measured: bool,
}

fn try_resolve_hardware_and_disk(query: &ModelDiscoveryQuery) -> Result<ResolvedHwAndDisk> {
    let mut hw = match query.hardware_override.clone() {
        Some(explicit_hw) => explicit_hw,
        None => crate::engine::hardware_probe::try_probe_hardware()?,
    };
    if query.hardware_override.is_none() && !hw.simulated {
        let mem = measure_memory_snapshot();
        if mem.measured {
            hw.ram_available_mb = mem.system_available_mb;
            hw.ram_total_mb = hw.ram_total_mb.max(mem.system_total_mb);
            hw.ram_available_measured = true;
            if let Some(child_rss) = mem.llama_server_rss_mb {
                hw.ram_available_mb = hw
                    .ram_available_mb
                    .saturating_add(child_rss)
                    .min(hw.ram_total_mb);
            }
        }
    }
    let measured_discrete_vram_mb = if hw.preferred_backend().is_gpu() {
        hw.usable_discrete_vram_mb()
    } else {
        0
    };
    let ram_input_available = hw.ram_available_measured;
    let ram_measured = !hw.simulated && hw.ram_available_measured;
    let disk_simulated =
        query.simulated_free_disk_mb.is_some() || (hw.simulated && hw.disk_available_mb.is_some());
    let (avail_disk_mb, disk_measured) = if let Some(sim) = query.simulated_free_disk_mb {
        (sim, false)
    } else if hw.simulated {
        match hw.disk_available_mb {
            Some(mb) => (mb, false),
            None => (0, false),
        }
    } else {
        detect_available_disk_measured(&query.cache_dir)
    };
    Ok(ResolvedHwAndDisk {
        hw,
        avail_disk_mb,
        disk_measured,
        disk_simulated,
        measured_discrete_vram_mb,
        ram_input_available,
        ram_measured,
    })
}

#[cfg(test)]
fn resolve_hardware_and_disk(query: &ModelDiscoveryQuery) -> ResolvedHwAndDisk {
    try_resolve_hardware_and_disk(query).unwrap_or_else(|_| {
        let mut fallback = query.clone();
        fallback.hardware_override = Some(crate::engine::probe_hardware());
        try_resolve_hardware_and_disk(&fallback).expect("fallback hardware resolution")
    })
}

fn is_valid_sha256_hex(raw: &str) -> bool {
    let trimmed = raw.trim();
    trimmed.len() == 64 && trimmed.bytes().all(|b| b.is_ascii_hexdigit())
}

/// Maximum on-disk GGUF size hashed inline during arbitrary non-catalog local discovery scans (`64 MiB`).
const MAX_INLINE_SCAN_HASH_BYTES: u64 = 64 * 1024 * 1024;

/// Maximum on-disk GGUF size hashed (with `(PathBuf, len, mtime)` memoization and
/// persistent `<boot_dir>/.verified_gguf_digests.json` sidecar table) for verified catalog
/// models matching `spec.size_bytes` (`16 GiB`, covering every real cohort GGUF `273 MiB–9.3 GiB`).
const MAX_CATALOG_VERIFIED_HASH_BYTES: u64 = 16 * 1024 * 1024 * 1024;

/// Minimum GGUF file size (`256 MiB`) that emits a concise one-time `stderr` progress note
/// during first-time SHA-256 verification in interactive (`!json && !quiet`) CLI commands.
const HASH_PROGRESS_STDERR_THRESHOLD_BYTES: u64 = 256 * 1024 * 1024;

/// Owner-only (`0600`) persistent verified GGUF SHA-256 digest table filename inside `<boot_dir>`.
pub const VERIFIED_GGUF_DIGESTS_FILENAME: &str = ".verified_gguf_digests.json";

/// Schema version for [`VerifiedGgufDigestTable`].
pub const VERIFIED_GGUF_DIGESTS_SCHEMA_VERSION: u32 = 1;

/// Single verified GGUF SHA-256 entry invalidated automatically whenever canonical path,
/// byte length, modification timestamp (`mtime_sec`/`mtime_nsec`), or Unix `(dev, ino)` changes.
#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
pub struct VerifiedGgufDigestEntry {
    pub canonical_path: String,
    pub len: u64,
    pub mtime_sec: i64,
    pub mtime_nsec: u32,
    pub dev: u64,
    pub ino: u64,
    pub sha256: String,
}

/// Versioned owner-only (`0600`) sidecar table persisted at `<boot_dir>/.verified_gguf_digests.json`.
#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
pub struct VerifiedGgufDigestTable {
    pub schema_version: u32,
    #[serde(default)]
    pub entries: std::collections::BTreeMap<String, VerifiedGgufDigestEntry>,
}

impl Default for VerifiedGgufDigestTable {
    fn default() -> Self {
        Self {
            schema_version: VERIFIED_GGUF_DIGESTS_SCHEMA_VERSION,
            entries: std::collections::BTreeMap::new(),
        }
    }
}

std::thread_local! {
    static SUPPRESS_HASH_PROGRESS_STDERR: std::cell::Cell<bool> = const { std::cell::Cell::new(false) };
}

/// RAII guard suppressing interactive `stderr` SHA-256 hashing progress notes on the current thread
/// (used when `--json` / structured output is requested on `models` subcommands).
pub(crate) struct ScopedSuppressHashProgressStderr {
    prev: bool,
}

impl ScopedSuppressHashProgressStderr {
    pub(crate) fn enter(suppress: bool) -> Self {
        let prev = SUPPRESS_HASH_PROGRESS_STDERR.with(|c| {
            let old = c.get();
            c.set(old || suppress);
            old
        });
        Self { prev }
    }
}

impl Drop for ScopedSuppressHashProgressStderr {
    fn drop(&mut self) {
        let prev = self.prev;
        SUPPRESS_HASH_PROGRESS_STDERR.with(|c| c.set(prev));
    }
}

fn should_emit_hash_progress_stderr(file_len: u64) -> bool {
    if file_len < HASH_PROGRESS_STDERR_THRESHOLD_BYTES {
        return false;
    }
    if crate::output::is_json_mode()
        || crate::output::is_quiet()
        || SUPPRESS_HASH_PROGRESS_STDERR.with(|c| c.get())
    {
        return false;
    }
    true
}

#[derive(Debug, Clone, Copy, PartialEq, Eq)]
struct GgufFileStatFingerprint {
    len: u64,
    mtime_sec: i64,
    mtime_nsec: u32,
    dev: u64,
    ino: u64,
}

fn extract_gguf_stat_fingerprint(meta: &std::fs::Metadata) -> GgufFileStatFingerprint {
    #[cfg(unix)]
    {
        use std::os::unix::fs::MetadataExt;
        GgufFileStatFingerprint {
            len: meta.len(),
            mtime_sec: meta.mtime(),
            mtime_nsec: meta.mtime_nsec().clamp(0, 999_999_999) as u32,
            dev: meta.dev(),
            ino: meta.ino(),
        }
    }
    #[cfg(not(unix))]
    {
        let (mtime_sec, mtime_nsec) = match meta.modified().ok() {
            Some(ts) => match ts.duration_since(std::time::UNIX_EPOCH) {
                Ok(d) => (d.as_secs() as i64, d.subsec_nanos()),
                Err(neg) => {
                    let d = neg.duration();
                    (-(d.as_secs() as i64), d.subsec_nanos())
                }
            },
            None => (0, 0),
        };
        GgufFileStatFingerprint {
            len: meta.len(),
            mtime_sec,
            mtime_nsec,
            dev: 0,
            ino: 0,
        }
    }
}

fn resolve_canonical_regular_gguf_identity(
    path: &Path,
    initial_meta: &std::fs::Metadata,
) -> Option<(String, GgufFileStatFingerprint)> {
    if crate::boot::model::metadata_is_symlink_or_reparse(initial_meta)
        || !initial_meta.file_type().is_file()
    {
        return None;
    }
    let initial_fp = extract_gguf_stat_fingerprint(initial_meta);
    let canon = std::fs::canonicalize(path).ok()?;
    let canon_meta = std::fs::symlink_metadata(&canon).ok()?;
    if crate::boot::model::metadata_is_symlink_or_reparse(&canon_meta)
        || !canon_meta.file_type().is_file()
    {
        return None;
    }
    let canon_fp = extract_gguf_stat_fingerprint(&canon_meta);
    if canon_fp != initial_fp {
        return None;
    }
    Some((canon.to_string_lossy().into_owned(), canon_fp))
}

fn verified_gguf_digest_sidecar_lock() -> &'static std::sync::Mutex<()> {
    static LOCK: std::sync::OnceLock<std::sync::Mutex<()>> = std::sync::OnceLock::new();
    LOCK.get_or_init(|| std::sync::Mutex::new(()))
}

pub(crate) fn verified_gguf_digest_table_path_for(gguf_path: &Path) -> Option<PathBuf> {
    #[cfg(test)]
    {
        if std::env::var_os("SELFWARE_BOOT_DIR")
            .is_some_and(|v| !v.is_empty() && !v.to_string_lossy().trim().is_empty())
        {
            Some(boot_dir().join(VERIFIED_GGUF_DIGESTS_FILENAME))
        } else {
            gguf_path
                .parent()
                .filter(|p| !p.as_os_str().is_empty())
                .map(|p| p.join(VERIFIED_GGUF_DIGESTS_FILENAME))
        }
    }
    #[cfg(not(test))]
    {
        let _ = gguf_path;
        Some(boot_dir().join(VERIFIED_GGUF_DIGESTS_FILENAME))
    }
}

fn validate_sidecar_parent_and_target(sidecar_path: &Path) -> Result<()> {
    let Some(parent) = sidecar_path.parent().filter(|p| !p.as_os_str().is_empty()) else {
        bail!("missing parent directory for verified GGUF digest table");
    };
    if let Ok(parent_meta) = std::fs::symlink_metadata(parent) {
        if crate::boot::model::metadata_is_symlink_or_reparse(&parent_meta)
            || !parent_meta.file_type().is_dir()
        {
            bail!(
                "refusing symlinked or non-directory cache path `{}`",
                parent.display()
            );
        }
        #[cfg(unix)]
        {
            use std::os::unix::fs::MetadataExt;
            // SAFETY: `geteuid` is a thread-safe pure syscall with no preconditions.
            let euid = unsafe { libc::geteuid() };
            if parent_meta.uid() != euid {
                bail!(
                    "refusing verified GGUF digest parent `{}` owned by uid {} (expected {})",
                    parent.display(),
                    parent_meta.uid(),
                    euid
                );
            }
        }
    }
    match std::fs::symlink_metadata(sidecar_path) {
        Ok(meta) => {
            if crate::boot::model::metadata_is_symlink_or_reparse(&meta)
                || !meta.file_type().is_file()
            {
                bail!(
                    "refusing symlinked or non-regular verified GGUF digest table `{}`",
                    sidecar_path.display()
                );
            }
            #[cfg(unix)]
            {
                use std::os::unix::fs::{MetadataExt, PermissionsExt};
                // SAFETY: `geteuid` is a thread-safe pure syscall with no preconditions.
                let euid = unsafe { libc::geteuid() };
                if meta.uid() != euid {
                    bail!(
                        "refusing verified GGUF digest table `{}` owned by uid {} (expected {})",
                        sidecar_path.display(),
                        meta.uid(),
                        euid
                    );
                }
                if (meta.permissions().mode() & 0o077) != 0 {
                    bail!(
                        "refusing verified GGUF digest table `{}` with non-owner permissions {:o}",
                        sidecar_path.display(),
                        meta.permissions().mode() & 0o777
                    );
                }
            }
        }
        Err(e) if e.kind() == std::io::ErrorKind::NotFound => {}
        Err(e) => return Err(e).with_context(|| format!("stat `{}`", sidecar_path.display())),
    }
    Ok(())
}

fn load_verified_gguf_digest_table_unlocked(
    sidecar_path: &Path,
) -> Result<Option<VerifiedGgufDigestTable>> {
    use std::io::Read;

    validate_sidecar_parent_and_target(sidecar_path)?;
    if std::fs::symlink_metadata(sidecar_path).is_err() {
        return Ok(None);
    }
    let mut opts = std::fs::OpenOptions::new();
    opts.read(true);
    #[cfg(unix)]
    {
        use std::os::unix::fs::OpenOptionsExt;
        opts.custom_flags(libc::O_NOFOLLOW | libc::O_CLOEXEC);
    }
    let file = opts
        .open(sidecar_path)
        .with_context(|| format!("open `{}`", sidecar_path.display()))?;
    let fd_meta = file
        .metadata()
        .with_context(|| format!("fstat `{}`", sidecar_path.display()))?;
    if !fd_meta.file_type().is_file() || fd_meta.len() > 4 * 1024 * 1024 {
        bail!(
            "refusing invalid or oversized verified GGUF digest table `{}`",
            sidecar_path.display()
        );
    }
    #[cfg(unix)]
    {
        use std::os::unix::fs::{MetadataExt, PermissionsExt};
        // SAFETY: `geteuid` is a thread-safe pure syscall with no preconditions.
        let euid = unsafe { libc::geteuid() };
        if fd_meta.uid() != euid || (fd_meta.permissions().mode() & 0o077) != 0 {
            bail!(
                "refusing verified GGUF digest handle `{}` failing owner/0600 check",
                sidecar_path.display()
            );
        }
    }
    let mut raw = Vec::new();
    file.take(4 * 1024 * 1024 + 1)
        .read_to_end(&mut raw)
        .with_context(|| format!("read `{}`", sidecar_path.display()))?;
    if raw.len() > 4 * 1024 * 1024 {
        bail!("verified GGUF digest table grew past 4 MiB cap");
    }
    let parsed: VerifiedGgufDigestTable = serde_json::from_slice(&raw)
        .with_context(|| format!("parse `{}`", sidecar_path.display()))?;
    if parsed.schema_version != VERIFIED_GGUF_DIGESTS_SCHEMA_VERSION {
        return Ok(None);
    }
    Ok(Some(parsed))
}

fn lookup_persisted_gguf_digest(
    sidecar_path: &Path,
    canonical_path: &str,
    fp: GgufFileStatFingerprint,
) -> Option<String> {
    let _guard = verified_gguf_digest_sidecar_lock()
        .lock()
        .unwrap_or_else(|e| e.into_inner());
    let table = load_verified_gguf_digest_table_unlocked(sidecar_path).ok()??;
    let entry = table.entries.get(canonical_path)?;
    if entry.canonical_path == canonical_path
        && entry.len == fp.len
        && entry.mtime_sec == fp.mtime_sec
        && entry.mtime_nsec == fp.mtime_nsec
        && entry.dev == fp.dev
        && entry.ino == fp.ino
        && is_valid_sha256_hex(&entry.sha256)
    {
        Some(entry.sha256.to_ascii_lowercase())
    } else {
        None
    }
}

fn persist_verified_gguf_digest(
    sidecar_path: &Path,
    canonical_path: String,
    fp: GgufFileStatFingerprint,
    sha256: &str,
) -> Result<()> {
    let clean_sha = sha256.trim().to_ascii_lowercase();
    if !is_valid_sha256_hex(&clean_sha) {
        bail!("refusing to persist non-64-hex GGUF digest");
    }
    let _guard = verified_gguf_digest_sidecar_lock()
        .lock()
        .unwrap_or_else(|e| e.into_inner());
    let Some(parent) = sidecar_path.parent().filter(|p| !p.as_os_str().is_empty()) else {
        bail!("missing parent directory for verified GGUF digest table");
    };
    crate::boot::model::validate_safe_host_target_path(parent)?;
    std::fs::create_dir_all(parent).with_context(|| format!("creating `{}`", parent.display()))?;
    validate_sidecar_parent_and_target(sidecar_path)?;

    let mut table = load_verified_gguf_digest_table_unlocked(sidecar_path)
        .ok()
        .flatten()
        .unwrap_or_default();
    table.schema_version = VERIFIED_GGUF_DIGESTS_SCHEMA_VERSION;
    if table.entries.len() >= 512 && !table.entries.contains_key(&canonical_path) {
        table.entries.clear();
    }
    table.entries.insert(
        canonical_path.clone(),
        VerifiedGgufDigestEntry {
            canonical_path,
            len: fp.len,
            mtime_sec: fp.mtime_sec,
            mtime_nsec: fp.mtime_nsec,
            dev: fp.dev,
            ino: fp.ino,
            sha256: clean_sha,
        },
    );
    let payload = format!("{}\n", serde_json::to_string_pretty(&table)?);
    crate::session::checkpoint::write_bytes_atomically(sidecar_path, payload.as_bytes(), 0o600)
        .with_context(|| format!("writing `{}`", sidecar_path.display()))?;
    Ok(())
}

type GgufSha256MemoKey = (PathBuf, u64, i64, u32, u64, u64);

fn gguf_sha256_memo_cache(
) -> &'static std::sync::Mutex<std::collections::HashMap<GgufSha256MemoKey, String>> {
    static MEMO: std::sync::OnceLock<
        std::sync::Mutex<std::collections::HashMap<GgufSha256MemoKey, String>>,
    > = std::sync::OnceLock::new();
    MEMO.get_or_init(|| std::sync::Mutex::new(std::collections::HashMap::new()))
}

#[cfg(test)]
pub(crate) fn clear_inprocess_gguf_sha256_memo_cache() {
    if let Ok(mut guard) = gguf_sha256_memo_cache().lock() {
        guard.clear();
    }
}

#[cfg(test)]
static GGUF_SHA256_COMPUTE_COUNT: std::sync::atomic::AtomicUsize =
    std::sync::atomic::AtomicUsize::new(0);

#[cfg(test)]
fn gguf_sha256_path_counts() -> &'static std::sync::Mutex<std::collections::HashMap<PathBuf, usize>>
{
    static COUNTS: std::sync::OnceLock<
        std::sync::Mutex<std::collections::HashMap<PathBuf, usize>>,
    > = std::sync::OnceLock::new();
    COUNTS.get_or_init(|| std::sync::Mutex::new(std::collections::HashMap::new()))
}

#[cfg(test)]
fn gguf_sha256_compute_count_for_path(path: &Path) -> usize {
    gguf_sha256_path_counts()
        .lock()
        .unwrap_or_else(|e| e.into_inner())
        .get(path)
        .copied()
        .unwrap_or(0)
}

#[derive(Debug, Clone, PartialEq, Eq)]
enum LocalGgufDigestProbe {
    Digest(String),
    HashSkippedOverSizeCap,
    InvalidOrUnreadable,
}

fn probe_regular_gguf_sha256_with_cap(
    path: &Path,
    max_bytes: u64,
    required_exact_len: Option<u64>,
) -> LocalGgufDigestProbe {
    let Ok(meta) = std::fs::symlink_metadata(path) else {
        return LocalGgufDigestProbe::InvalidOrUnreadable;
    };
    if crate::boot::model::metadata_is_symlink_or_reparse(&meta)
        || !meta.file_type().is_file()
        || meta.len() < 16
    {
        return LocalGgufDigestProbe::InvalidOrUnreadable;
    }
    if let Some(exact_len) = required_exact_len {
        if meta.len() != exact_len {
            return LocalGgufDigestProbe::InvalidOrUnreadable;
        }
    }
    if meta.len() > max_bytes {
        return LocalGgufDigestProbe::HashSkippedOverSizeCap;
    }
    let Some((canonical_path, fp)) = resolve_canonical_regular_gguf_identity(path, &meta) else {
        return LocalGgufDigestProbe::InvalidOrUnreadable;
    };
    let key = (
        PathBuf::from(&canonical_path),
        fp.len,
        fp.mtime_sec,
        fp.mtime_nsec,
        fp.dev,
        fp.ino,
    );
    if let Ok(guard) = gguf_sha256_memo_cache().lock() {
        if let Some(cached_sha) = guard.get(&key) {
            return LocalGgufDigestProbe::Digest(cached_sha.clone());
        }
    }
    if inspect_gguf_file(path).is_err() {
        return LocalGgufDigestProbe::InvalidOrUnreadable;
    }
    let sidecar_path = verified_gguf_digest_table_path_for(path);
    if let Some(ref sp) = sidecar_path {
        if let Some(persisted_sha) = lookup_persisted_gguf_digest(sp, &canonical_path, fp) {
            if let Ok(mut guard) = gguf_sha256_memo_cache().lock() {
                if guard.len() >= 512 {
                    guard.clear();
                }
                guard.insert(key, persisted_sha.clone());
            }
            return LocalGgufDigestProbe::Digest(persisted_sha);
        }
    }
    if should_emit_hash_progress_stderr(fp.len) {
        let display_name = path
            .file_name()
            .and_then(|n| n.to_str())
            .map(strip_control_chars)
            .unwrap_or_else(|| "model.gguf".to_string());
        eprintln!(
            "Verifying SHA-256 of cached GGUF {} ({:.2} GiB; one-time check, caching digest)...",
            display_name,
            fp.len as f64 / (1024.0 * 1024.0 * 1024.0)
        );
    }
    #[cfg(test)]
    {
        GGUF_SHA256_COMPUTE_COUNT.fetch_add(1, std::sync::atomic::Ordering::SeqCst);
        let mut counts = gguf_sha256_path_counts()
            .lock()
            .unwrap_or_else(|e| e.into_inner());
        *counts.entry(path.to_path_buf()).or_insert(0) += 1;
    }
    let Ok(sha) = sha256_file(path).map(|s| s.to_ascii_lowercase()) else {
        return LocalGgufDigestProbe::InvalidOrUnreadable;
    };
    if let Some(ref sp) = sidecar_path {
        let _ = persist_verified_gguf_digest(sp, canonical_path, fp, &sha);
    }
    if let Ok(mut guard) = gguf_sha256_memo_cache().lock() {
        if guard.len() >= 512 {
            guard.clear();
        }
        guard.insert(key, sha.clone());
    }
    LocalGgufDigestProbe::Digest(sha)
}

/// Verify that `path` is a regular non-symlink GGUF matching `spec.size_bytes` and `spec.sha256`
/// (up to `16 GiB`, memoized by `(PathBuf, len, mtime)` across `models select`, `models search`, and `models fit`).
pub(crate) fn check_verified_catalog_spec_cached(path: &Path, spec: &BootModelSpec) -> bool {
    check_verified_gguf_cached(path, spec.sha256.trim(), Some(spec.size_bytes))
}

/// Fast stat-fingerprint lookup (`(canonical_path, len, mtime_sec, mtime_nsec, dev, ino)`)
/// in the in-process memo and owner-only `.verified_gguf_digests.json` sidecar without hashing.
pub(crate) fn lookup_cached_file_sha256(path: &Path) -> Option<String> {
    let meta = std::fs::symlink_metadata(path).ok()?;
    if crate::boot::model::metadata_is_symlink_or_reparse(&meta) || !meta.file_type().is_file() {
        return None;
    }
    let (canonical_path, fp) = resolve_canonical_regular_gguf_identity(path, &meta)?;
    let key = (
        PathBuf::from(&canonical_path),
        fp.len,
        fp.mtime_sec,
        fp.mtime_nsec,
        fp.dev,
        fp.ino,
    );
    if let Ok(guard) = gguf_sha256_memo_cache().lock() {
        if let Some(cached_sha) = guard.get(&key) {
            return Some(cached_sha.clone());
        }
    }
    let sidecar_path = verified_gguf_digest_table_path_for(path)?;
    let persisted_sha = lookup_persisted_gguf_digest(&sidecar_path, &canonical_path, fp)?;
    if let Ok(mut guard) = gguf_sha256_memo_cache().lock() {
        if guard.len() >= 512 {
            guard.clear();
        }
        guard.insert(key, persisted_sha.clone());
    }
    Some(persisted_sha)
}

/// Record a freshly computed lowercase SHA-256 for a regular non-symlink file in the
/// stat-fingerprint in-process memo (and `.verified_gguf_digests.json` when `path` is a valid GGUF).
pub(crate) fn record_cached_file_sha256(path: &Path, sha_lower: &str) {
    let normalized = sha_lower.trim().to_ascii_lowercase();
    if !is_valid_sha256_hex(&normalized) {
        return;
    }
    let Ok(meta) = std::fs::symlink_metadata(path) else {
        return;
    };
    if crate::boot::model::metadata_is_symlink_or_reparse(&meta) || !meta.file_type().is_file() {
        return;
    }
    let Some((canonical_path, fp)) = resolve_canonical_regular_gguf_identity(path, &meta) else {
        return;
    };
    let key = (
        PathBuf::from(&canonical_path),
        fp.len,
        fp.mtime_sec,
        fp.mtime_nsec,
        fp.dev,
        fp.ino,
    );
    if let Ok(mut guard) = gguf_sha256_memo_cache().lock() {
        if guard.len() >= 512 {
            guard.clear();
        }
        guard.insert(key, normalized.clone());
    }
    if inspect_gguf_file(path).is_ok() {
        if let Some(sp) = verified_gguf_digest_table_path_for(path) {
            let _ = persist_verified_gguf_digest(&sp, canonical_path, fp, &normalized);
        }
    }
}

/// Compute or retrieve the stat-fingerprint-verified SHA-256 of a regular non-symlink file.
pub(crate) fn sha256_regular_file_cached(path: &Path) -> anyhow::Result<String> {
    if let Some(cached) = lookup_cached_file_sha256(path) {
        return Ok(cached);
    }
    let sha = sha256_file(path)?.to_ascii_lowercase();
    record_cached_file_sha256(path, &sha);
    Ok(sha)
}

fn check_verified_gguf_cached(path: &Path, expected_sha: &str, expected_size: Option<u64>) -> bool {
    let expected = expected_sha.trim();
    if !is_valid_sha256_hex(expected) {
        return false;
    }
    matches!(
        probe_regular_gguf_sha256_with_cap(
            path,
            MAX_CATALOG_VERIFIED_HASH_BYTES,
            expected_size.filter(|&s| s > 0),
        ),
        LocalGgufDigestProbe::Digest(actual) if actual.eq_ignore_ascii_case(expected)
    )
}

fn kv_precision_to_preflight_dtype(kv: KvPrecision) -> KvCacheDtype {
    match kv {
        KvPrecision::F32 | KvPrecision::F16 => KvCacheDtype::F16,
        KvPrecision::Q8_0 => KvCacheDtype::Q8_0,
        KvPrecision::GsqQ4_0
        | KvPrecision::RotatedQ4_0
        | KvPrecision::RotatedQ4K2V
        | KvPrecision::TurboQuantK3V2
        | KvPrecision::RotatedQ2_0 => KvCacheDtype::Q4_0,
    }
}

fn score_kv_efficiency(kv: KvPrecision, head_dim: usize) -> f64 {
    f64::from(kv.compression_vs_f16(head_dim.max(64))) * 10.0
}

fn compute_cohort_candidate(
    spec: &BootModelSpec,
    hw_ctx: &ResolvedHwAndDisk,
    cache_dir: &Path,
    kv_override: Option<KvPrecision>,
    ctx_override: Option<usize>,
) -> ModelCandidate {
    let hw = &hw_ctx.hw;
    let avail_disk_mb = hw_ctx.avail_disk_mb;
    let disk_measured = hw_ctx.disk_measured;
    let disk_simulated = hw_ctx.disk_simulated;
    let ram_input_available = hw_ctx.ram_input_available;
    let ram_measured = hw_ctx.ram_measured;
    let is_simulated = hw.simulated || disk_simulated;

    let guide_opt = find_guide_model(spec.id);
    let (arch, quant, head_dim, tags) = cohort_arch_and_quant(spec.id);
    let ctx = ctx_override.unwrap_or_else(|| {
        guide_opt
            .map(|g| g.max_compressed_context)
            .unwrap_or(32_768)
    });
    let kv = kv_override.unwrap_or_else(|| {
        guide_opt
            .map(|g| g.default_kv_precision)
            .unwrap_or(KvPrecision::GsqQ4_0)
    });

    let on_disk_sha256_verified = !hw.simulated
        && join_safe_model_dest(cache_dir, spec.file_name)
            .is_ok_and(|dest| check_verified_catalog_spec_cached(&dest, spec));
    let cached_on_disk = on_disk_sha256_verified;
    let cached_budget = if on_disk_sha256_verified {
        join_safe_model_dest(cache_dir, spec.file_name)
            .ok()
            .and_then(|dest| inspect_gguf_file(&dest).ok())
            .map(|pf| {
                pf.estimate_memory_budget(
                    ctx,
                    kv_precision_to_preflight_dtype(kv),
                    1,
                    !pf.is_inkling2_loop(),
                    128,
                )
            })
    } else {
        None
    };
    let mut req_ram_mb = required_ram_mb_for_spec(spec, ctx);
    if let Some(ref budget) = cached_budget {
        req_ram_mb = req_ram_mb.max(budget.total_mib());
    }
    let model_mb = spec.size_bytes.div_ceil(1024 * 1024);
    let req_disk_mb = if cached_on_disk {
        64
    } else {
        model_mb.saturating_add(GUIDE_MIN_FREE_DISK_RESERVE_MB)
    };
    let measured_host_ram = if hw.ram_available_measured {
        hw.ram_available_mb
    } else {
        0
    };
    let has_unified_gpu = hw.primary_gpu().is_some_and(|g| g.unified_memory);
    let req_budget_fits_hw = if hw.can_offload_gpu_memory(req_ram_mb) {
        if spec.id == crate::boot::model::INKLING_2_MINI_MODEL_ID {
            has_unified_gpu || measured_host_ram >= 2_048
        } else if spec.id == crate::boot::model::BONSAI_27B_MODEL_ID {
            has_unified_gpu || measured_host_ram >= 1_536
        } else {
            has_unified_gpu || measured_host_ram >= 520
        }
    } else if spec.id == crate::boot::model::INKLING_2_MINI_MODEL_ID {
        !has_unified_gpu && hw.cpu_cores >= 8 && measured_host_ram >= req_ram_mb.max(16_384)
    } else if spec.id == crate::boot::model::BONSAI_27B_MODEL_ID {
        !has_unified_gpu && hw.cpu_cores >= 8 && measured_host_ram >= req_ram_mb.max(12_288)
    } else {
        measured_host_ram >= req_ram_mb
    };
    let fits_hw = hw.can_fit_cohort_model(spec.id, ctx) && req_budget_fits_hw;
    let discrete_vram_fits = (hw_ctx.measured_discrete_vram_mb > 0 && req_ram_mb > 0)
        .then_some(hw_ctx.measured_discrete_vram_mb >= req_ram_mb);
    let ram_ok = ram_input_available && hw.ram_available_measured && fits_hw;
    let disk_reserve_ok = check_download_disk_reserve_with_provenance(
        spec.id,
        spec.size_bytes,
        cached_on_disk,
        avail_disk_mb,
        disk_measured,
        disk_simulated,
    )
    .is_ok();
    let hardware_fits = ram_ok && disk_reserve_ok;
    let (raw_behavior_gate_passed, behavior_gate_note) =
        cohort_raw_behavior_gate_status_in_dir(spec.id, Some(cache_dir));

    let kv_comp = kv.compression_vs_f16(head_dim);
    let kv_score = score_kv_efficiency(kv, head_dim);
    let fit_score = (if hardware_fits { 1000.0 } else { 0.0 })
        + (if cached_on_disk { 100.0 } else { 0.0 })
        + 50.0
        + kv_score
        + f64::from(guide_opt.map(|g| g.quality_rank).unwrap_or(1)) * 5.0;

    let cached_kv_verified = cached_budget.as_ref().is_some_and(|b| !b.defaults_used);
    let kv_projection_heuristic = !cached_kv_verified;
    let weights_fit_measured = !is_simulated
        && ram_measured
        && spec.size_bytes > 0
        && (measured_host_ram >= model_mb.saturating_add(128)
            || hw_ctx.measured_discrete_vram_mb >= model_mb.saturating_add(128));
    let kv_fit_measured = !is_simulated && !kv_projection_heuristic;
    let fit_verification_status =
        crate::engine::hardware_probe::classify_fit_verification_status_with_fit(
            is_simulated,
            ram_measured,
            hardware_fits,
            weights_fit_measured,
            kv_projection_heuristic,
        )
        .to_string();
    let fit_verified = fit_verification_status == "verified";
    let projected_fit = hardware_fits;
    let authorized_fit = fit_verified
        && hardware_fits
        && !is_simulated
        && ram_measured
        && disk_measured
        && disk_reserve_ok;
    let ready = authorized_fit;

    let fit_reason = if !ram_input_available || !hw.ram_available_measured {
        if hw_ctx.measured_discrete_vram_mb > 0 {
            "Discrete VRAM measured, but host RAM unmeasured — hardware fit unverified.".to_string()
        } else {
            "Host RAM was not measured; refusing to claim fit.".to_string()
        }
    } else if !ram_ok {
        format!(
            "Needs {req_ram_mb} MiB RAM/VRAM at ctx={ctx} (have {} MiB free RAM / {} MiB accel).",
            measured_host_ram,
            hw.effective_accelerator_memory_mb()
        )
    } else if !disk_measured && !disk_simulated {
        "Free disk space unmeasured; cannot verify 4096 MiB reserve.".to_string()
    } else if !disk_reserve_ok {
        format!(
            "Insufficient disk space: needs {req_disk_mb} MiB (incl. {GUIDE_MIN_FREE_DISK_RESERVE_MB} MiB reserve), available {avail_disk_mb} MiB."
        )
    } else if is_simulated {
        format!(
            "Fits simulated hardware (projected KV estimate: {req_ram_mb} MiB req, KV {} {:.2}x vs F16, ctx={ctx}).",
            kv.short_badge(),
            kv_comp
        )
    } else if fit_verified {
        format!(
            "Verified fit against measured hardware and cached GGUF KV metadata ({req_ram_mb} MiB req, KV {} {:.2}x vs F16, ctx={ctx}).",
            kv.short_badge(),
            kv_comp
        )
    } else {
        format!(
            "Fits host RAM/VRAM (projected heuristic KV estimate: {req_ram_mb} MiB req, KV {} {:.2}x vs F16, ctx={ctx}).",
            kv.short_badge(),
            kv_comp
        )
    };

    ModelCandidate {
        id: spec.id.to_string(),
        model_id: spec.id.to_string(),
        slug: guide_opt.map(|g| g.slug.to_string()),
        source: "catalog".to_string(),
        author: Some("selfware-cohort".to_string()),
        file_name: spec.file_name.to_string(),
        download_url: Some(spec.url.to_string()),
        sha256: Some(spec.sha256.to_string()),
        revision: None,
        size_bytes: spec.size_bytes,
        size_mb: model_mb,
        size_measured: true,
        task: "text-generation".to_string(),
        architecture: arch.to_string(),
        quantization: quant.to_string(),
        kv_precision: kv.as_str().to_string(),
        kv_compression_vs_f16: kv_comp,
        context_length: Some(ctx),
        required_ram_mb: req_ram_mb,
        available_ram_mb: measured_host_ram,
        required_disk_mb: req_disk_mb,
        available_disk_mb: avail_disk_mb,
        ram_measured,
        disk_measured,
        weights_fit_measured,
        kv_fit_measured,
        kv_projection_heuristic,
        kv_fit_estimated: kv_projection_heuristic,
        fit_verified,
        fit_verification_status,
        disk_simulated,
        simulated: is_simulated,
        hardware_fits,
        projected_fit,
        authorized_fit,
        ready,
        ram_ok,
        discrete_vram_fits,
        disk_reserve_ok,
        cached_on_disk,
        on_disk_sha256_verified,
        verified_catalog: true,
        pinned_sha256: true,
        trending_score: 0.0,
        downloads: 0,
        likes: 0,
        kv_score,
        fit_score,
        fit_reason,
        raw_behavior_gate_passed,
        behavior_gate_note: behavior_gate_note.map(String::from),
        tags,
    }
}

fn infer_quant_from_text(text: &str) -> String {
    let up = text.to_ascii_uppercase();
    for pat in [
        "IQ4_XS_RCO",
        "IQ4_XS",
        "Q6_K_SLQ",
        "Q6_K_XL",
        "Q2_K_XL",
        "PTQ1_0",
        "Q4_K_M",
        "Q4_K_S",
        "Q5_K_M",
        "Q6_K",
        "Q8_0",
        "Q4_0",
        "Q2_K",
        "IQ2_XS",
        "IQ3_XXS",
        "BF16",
        "F16",
    ] {
        if up.contains(pat) {
            return pat.to_string();
        }
    }
    if up.contains("TURBOQUANT") {
        return "TURBOQUANT".to_string();
    }
    if up.contains("GSQ") {
        return "GSQ".to_string();
    }
    "GGUF".to_string()
}

fn infer_arch_from_hf(id: &str, tags: &[String], gguf: Option<&serde_json::Value>) -> String {
    if let Some(a) = gguf
        .and_then(|g| g.get("architecture"))
        .and_then(|v| v.as_str())
        .map(str::trim)
        .filter(|s| !s.is_empty())
    {
        return a.to_ascii_lowercase();
    }
    let hay = format!("{} {}", id, tags.join(" ")).to_ascii_lowercase();
    for arch in [
        "gemma3",
        "gemma2",
        "gemma",
        "lfm3",
        "lfm2",
        "qwen35",
        "qwen3",
        "qwen2",
        "bonsai",
        "inkling2_loop",
        "inkling",
        "llama",
        "mistral",
        "deepseek",
        "phi",
    ] {
        if hay.contains(arch) {
            return arch.to_string();
        }
    }
    "llama".to_string()
}

fn estimate_hf_ram_mb(
    size_bytes: u64,
    total_params: Option<u64>,
    quant: &str,
    ctx: usize,
    kv: KvPrecision,
) -> (u64, bool) {
    let weight_mb = if size_bytes > 1_048_576 {
        size_bytes.div_ceil(1024 * 1024)
    } else if let Some(params) = total_params.filter(|&p| p > 0) {
        let bpw: f64 = if quant.contains("PTQ1") {
            1.5
        } else if quant.contains("Q2") {
            2.6
        } else if quant.contains("Q4") || quant.contains("IQ4") {
            4.8
        } else if quant.contains("Q6") {
            6.6
        } else if quant.contains("Q8") {
            8.5
        } else {
            5.0
        };
        ((params as f64 * bpw) / (8.0 * 1024.0 * 1024.0)).ceil() as u64
    } else {
        0
    };
    if weight_mb == 0 {
        return (0, false);
    }
    // Scale F16 KV bytes/token with model weight size (~18 KiB/tok for ~270M,
    // up to 256 KiB/tok for larger multi-billion parameter checkpoints).
    let f16_kb_per_tok = (weight_mb / 24).clamp(18, 256);
    let kv_mb = ((ctx as u64).saturating_mul(f16_kb_per_tok) / 1024).max(32)
        / u64::from(kv.compression_vs_f16(128).round().max(1.0) as u32);
    let runtime_overhead_mb = (weight_mb / 6).clamp(160, 768);
    (
        weight_mb
            .saturating_add(kv_mb.max(48))
            .saturating_add(runtime_overhead_mb),
        true,
    )
}

fn build_local_gguf_candidate(
    path: &Path,
    pf: &GgufPreflight,
    size_bytes: u64,
    hw_ctx: &ResolvedHwAndDisk,
    kv_override: Option<KvPrecision>,
    ctx_override: Option<usize>,
) -> ModelCandidate {
    build_local_gguf_candidate_with_cap(
        path,
        pf,
        size_bytes,
        hw_ctx,
        kv_override,
        ctx_override,
        MAX_INLINE_SCAN_HASH_BYTES,
    )
}

#[allow(clippy::too_many_arguments)]
fn build_local_gguf_candidate_with_cap(
    path: &Path,
    pf: &GgufPreflight,
    size_bytes: u64,
    hw_ctx: &ResolvedHwAndDisk,
    kv_override: Option<KvPrecision>,
    ctx_override: Option<usize>,
    inline_scan_cap_bytes: u64,
) -> ModelCandidate {
    let hw = &hw_ctx.hw;
    let avail_disk_mb = hw_ctx.avail_disk_mb;
    let disk_measured = hw_ctx.disk_measured;
    let disk_simulated = hw_ctx.disk_simulated;
    let ram_input_available = hw_ctx.ram_input_available;
    let ram_measured = hw_ctx.ram_measured;
    let is_simulated = hw.simulated || disk_simulated;

    let file_name = strip_control_chars(
        path.file_name()
            .and_then(|n| n.to_str())
            .unwrap_or("local.gguf"),
    );
    let filename_spec = BOOT_MODELS
        .iter()
        .find(|s| s.file_name.eq_ignore_ascii_case(&file_name));
    let digest_probe = match filename_spec {
        Some(spec) if size_bytes == spec.size_bytes => probe_regular_gguf_sha256_with_cap(
            path,
            MAX_CATALOG_VERIFIED_HASH_BYTES,
            Some(spec.size_bytes),
        ),
        Some(_) => probe_regular_gguf_sha256_with_cap(path, inline_scan_cap_bytes, None),
        None => probe_regular_gguf_sha256_with_cap(path, inline_scan_cap_bytes, None),
    };
    let actual_sha256 = match &digest_probe {
        LocalGgufDigestProbe::Digest(sha) => Some(sha.clone()),
        LocalGgufDigestProbe::HashSkippedOverSizeCap
        | LocalGgufDigestProbe::InvalidOrUnreadable => None,
    };
    let verified_spec = filename_spec.filter(|s| {
        size_bytes == s.size_bytes
            && actual_sha256
                .as_deref()
                .is_some_and(|actual| actual.eq_ignore_ascii_case(s.sha256))
    });
    let on_disk_sha256_verified = verified_spec.is_some();
    let context_length =
        ctx_override.or_else(|| (pf.context_length > 0).then_some(pf.context_length as usize));
    let kv = kv_override.unwrap_or(KvPrecision::GsqQ4_0);
    let budget_opt = context_length.map(|est_ctx| {
        pf.estimate_memory_budget(
            est_ctx,
            kv_precision_to_preflight_dtype(kv),
            1,
            !pf.is_inkling2_loop(),
            128,
        )
    });
    let req_ram_mb = match (context_length, budget_opt.as_ref()) {
        (Some(est_ctx), Some(budget)) => {
            let base_ram_mb = budget.total_mib().max(size_bytes.div_ceil(1024 * 1024));
            verified_spec
                .map(|s| required_ram_mb_for_spec(s, est_ctx).max(base_ram_mb))
                .unwrap_or(base_ram_mb)
        }
        _ => 0,
    };
    let kv_projection_heuristic = budget_opt.as_ref().is_none_or(|b| b.defaults_used);
    let weight_mb = size_bytes.div_ceil(1024 * 1024);
    let measured_host_ram = if hw.ram_available_measured {
        hw.ram_available_mb
    } else {
        0
    };
    let discrete_vram_fits =
        (context_length.is_some() && hw_ctx.measured_discrete_vram_mb > 0 && req_ram_mb > 0)
            .then_some(hw_ctx.measured_discrete_vram_mb >= req_ram_mb);
    let ram_ok = context_length.is_some()
        && ram_input_available
        && hw.ram_available_measured
        && size_bytes > 0
        && measured_host_ram >= req_ram_mb;
    let disk_reserve_ok = check_download_disk_reserve_with_provenance(
        &file_name,
        size_bytes,
        true,
        avail_disk_mb,
        disk_measured,
        disk_simulated,
    )
    .is_ok();
    let hardware_fits = context_length.is_some() && ram_ok && disk_reserve_ok;
    let quant = verified_spec
        .map(|s| cohort_arch_and_quant(s.id).1.to_string())
        .unwrap_or_else(|| infer_quant_from_text(&file_name));
    let arch_clean = strip_control_chars(&pf.architecture.to_ascii_lowercase());
    let head_dim = pf.key_length.max(64) as usize;
    let kv_comp = kv.compression_vs_f16(head_dim);
    let kv_score = score_kv_efficiency(kv, head_dim);
    let fit_score = (if hardware_fits { 1000.0 } else { 0.0 }) + 100.0 + kv_score;
    let model_name = pf
        .name
        .as_deref()
        .map(strip_control_chars)
        .filter(|s| !s.trim().is_empty())
        .unwrap_or_else(|| file_name.trim_end_matches(".gguf").to_string());
    let (raw_behavior_gate_passed, behavior_gate_note) = if let Some(spec) = verified_spec {
        cohort_raw_behavior_gate_status_in_dir(spec.id, path.parent())
    } else if let Some(spec) = filename_spec {
        if size_bytes == spec.size_bytes
            && matches!(digest_probe, LocalGgufDigestProbe::HashSkippedOverSizeCap)
        {
            (
                false,
                Some(
                    "Local GGUF inline SHA-256 scan skipped over size cap; run `selfware models download` or `selfware models test --honeypot` to verify.",
                ),
            )
        } else {
            (
                false,
                Some(
                    "Local GGUF filename matches catalog, but on-disk SHA-256 did not match pinned catalog digest — treated as unverified local file.",
                ),
            )
        }
    } else if actual_sha256
        .as_deref()
        .is_some_and(|sha| has_verified_behavior_audit_receipt(path.parent(), &file_name, sha))
    {
        (true, None)
    } else if matches!(digest_probe, LocalGgufDigestProbe::HashSkippedOverSizeCap) {
        (
            false,
            Some(
                "Unverified local GGUF (inline SHA-256 scan skipped over size cap): run `selfware models test --honeypot` to verify behavior gate.",
            ),
        )
    } else {
        (
            false,
            Some("Unverified local GGUF: run `selfware models test --honeypot` to verify behavior gate."),
        )
    };

    let weights_fit_measured = !is_simulated
        && ram_measured
        && size_bytes > 0
        && (measured_host_ram >= weight_mb || hw_ctx.measured_discrete_vram_mb >= weight_mb);
    let kv_fit_measured = !is_simulated && !kv_projection_heuristic;
    let fit_verification_status =
        crate::engine::hardware_probe::classify_fit_verification_status_with_fit(
            is_simulated,
            ram_measured,
            hardware_fits,
            weights_fit_measured,
            kv_projection_heuristic,
        )
        .to_string();
    let fit_verified = fit_verification_status == "verified";
    let projected_fit = hardware_fits;
    let authorized_fit = fit_verified
        && hardware_fits
        && !is_simulated
        && ram_measured
        && disk_measured
        && disk_reserve_ok;
    let ready = authorized_fit;

    ModelCandidate {
        id: verified_spec
            .map(|s| s.id.to_string())
            .unwrap_or_else(|| file_name.clone()),
        model_id: model_name,
        slug: verified_spec
            .and_then(|s| find_guide_model(s.id))
            .map(|g| g.slug.to_string()),
        source: "local".to_string(),
        author: Some("local-cache".to_string()),
        file_name,
        download_url: None,
        sha256: actual_sha256,
        revision: None,
        size_bytes,
        size_mb: weight_mb,
        size_measured: true,
        task: "text-generation".to_string(),
        architecture: arch_clean.clone(),
        quantization: quant,
        kv_precision: kv.as_str().to_string(),
        kv_compression_vs_f16: kv_comp,
        context_length,
        required_ram_mb: req_ram_mb,
        available_ram_mb: measured_host_ram,
        required_disk_mb: 64,
        available_disk_mb: avail_disk_mb,
        ram_measured,
        disk_measured,
        weights_fit_measured,
        kv_fit_measured,
        kv_projection_heuristic,
        kv_fit_estimated: kv_projection_heuristic,
        fit_verified,
        fit_verification_status,
        disk_simulated,
        simulated: is_simulated,
        hardware_fits,
        projected_fit,
        authorized_fit,
        ready,
        ram_ok,
        discrete_vram_fits,
        disk_reserve_ok,
        cached_on_disk: true,
        on_disk_sha256_verified,
        verified_catalog: on_disk_sha256_verified,
        pinned_sha256: on_disk_sha256_verified,
        trending_score: 0.0,
        downloads: 0,
        likes: 0,
        kv_score,
        fit_score,
        fit_reason: if !ram_input_available || !hw.ram_available_measured {
            if hw_ctx.measured_discrete_vram_mb > 0 {
                "Discrete VRAM measured, but host RAM unmeasured — hardware fit unverified."
                    .to_string()
            } else {
                "Host RAM and discrete VRAM were not measured; refusing to claim fit.".to_string()
            }
        } else if context_length.is_none() {
            "GGUF header omits context_length; refusing to claim fit.".to_string()
        } else if hardware_fits {
            if is_simulated {
                format!(
                    "Cached locally; Fits simulated hardware (projected KV estimate: {req_ram_mb} MiB req)."
                )
            } else if fit_verified {
                format!(
                    "Cached locally; Verified fit against measured hardware and GGUF KV metadata ({req_ram_mb} MiB req)."
                )
            } else {
                format!(
                    "Cached locally; Estimated fit (unverified heuristic KV projection: {req_ram_mb} MiB req)."
                )
            }
        } else {
            format!("Cached locally; requires {req_ram_mb} MiB RAM (have {measured_host_ram} MiB).")
        },
        raw_behavior_gate_passed,
        behavior_gate_note: behavior_gate_note.map(String::from),
        tags: vec!["gguf".into(), "local".into(), arch_clean],
    }
}

fn scan_local_gguf_candidates(
    cache_dir: &Path,
    hw_ctx: &ResolvedHwAndDisk,
    kv_override: Option<KvPrecision>,
    ctx_override: Option<usize>,
) -> Vec<ModelCandidate> {
    let mut out = Vec::new();
    let Ok(rd) = std::fs::read_dir(cache_dir) else {
        return out;
    };
    let mut entries: Vec<_> = rd.flatten().collect();
    entries.sort_by_key(|e| e.file_name());
    for entry in entries {
        let path = entry.path();
        let Ok(meta) = std::fs::symlink_metadata(&path) else {
            continue;
        };
        if !meta.file_type().is_file() {
            continue;
        }
        let Some(name) = path.file_name().and_then(|n| n.to_str()) else {
            continue;
        };
        if !name.to_ascii_lowercase().ends_with(".gguf") {
            continue;
        }
        let Ok(pf) = inspect_gguf_file(&path) else {
            continue;
        };
        out.push(build_local_gguf_candidate(
            &path,
            &pf,
            meta.len(),
            hw_ctx,
            kv_override,
            ctx_override,
        ));
    }
    out
}

fn pick_best_gguf_sibling(
    siblings: &[serde_json::Value],
    quant_hint: Option<&str>,
    file_hint: Option<&str>,
) -> Option<(String, Option<u64>, Option<String>)> {
    let mut candidates: Vec<(String, Option<u64>, Option<String>, i32)> = Vec::new();
    for s in siblings {
        let Some(fname) = s.get("rfilename").and_then(|v| v.as_str()).map(str::trim) else {
            continue;
        };
        let Ok(clean_fname) = validate_safe_gguf_filename(fname) else {
            continue;
        };
        if let Some(fh) = file_hint {
            if !clean_fname.eq_ignore_ascii_case(fh) {
                continue;
            }
        }
        let size = s
            .get("size")
            .and_then(|v| v.as_u64())
            .filter(|&n| n > 0)
            .or_else(|| {
                s.get("lfs")
                    .and_then(|l| l.get("size"))
                    .and_then(|v| v.as_u64())
                    .filter(|&n| n > 0)
            });
        let sha = s
            .get("lfs")
            .and_then(|l| l.get("sha256").or_else(|| l.get("oid")))
            .and_then(|v| v.as_str())
            .map(str::trim)
            .filter(|d| d.len() == 64 && d.bytes().all(|b| b.is_ascii_hexdigit()))
            .map(String::from);

        let f_lower = clean_fname.to_ascii_lowercase();
        let mut score = 0;
        if let Some(fh) = file_hint {
            if f_lower == fh.to_ascii_lowercase() {
                score += 1000;
                if clean_fname == fh {
                    score += 100;
                }
            }
        }
        if let Some(qh) = quant_hint {
            if f_lower.contains(&qh.to_ascii_lowercase()) {
                score += 500;
            }
        }
        if sha.is_some() {
            score += 50;
        }
        if f_lower.contains("q6_k_xl") || f_lower.contains("iq4_xs") || f_lower.contains("q4_k_m") {
            score += 20;
        }
        candidates.push((clean_fname, size, sha, score));
    }
    candidates.sort_by(|a, b| b.3.cmp(&a.3).then_with(|| a.0.cmp(&b.0)));
    candidates
        .into_iter()
        .next()
        .map(|(f, sz, sha, _)| (f, sz, sha))
}

async fn fetch_hf_tree_gguf_files(
    client: &reqwest::Client,
    base_url: &str,
    repo_id: &str,
    revision: Option<&str>,
) -> Vec<(String, Option<u64>, Option<String>)> {
    if is_hf_offline_env()
        || crate::boot::offline_fallback::ensure_endpoint_allowed_in_offline_mode(base_url).is_err()
    {
        return Vec::new();
    }
    let Ok(clean_repo) = validate_hf_repo_id(repo_id) else {
        return Vec::new();
    };
    let rev = match revision {
        Some(r) => match validate_hf_revision(r) {
            Ok(valid) => valid,
            Err(_) => return Vec::new(),
        },
        None => "main".to_string(),
    };
    let url = format!("{base_url}/api/models/{clean_repo}/tree/{rev}");
    let mut req = client.get(&url);
    if let Some(tok) = hf_token_if_huggingface_host(&url) {
        req = req.bearer_auth(tok);
    }
    let Ok(resp) = req.send().await else {
        return Vec::new();
    };
    if !resp.status().is_success() {
        return Vec::new();
    }
    let Ok(rows) = resp.json::<Vec<serde_json::Value>>().await else {
        return Vec::new();
    };
    let mut out = Vec::new();
    for row in rows {
        let Some(path) = row.get("path").and_then(|v| v.as_str()).map(str::trim) else {
            continue;
        };
        let Ok(clean_path) = validate_safe_gguf_filename(path) else {
            continue;
        };
        let size = row
            .get("size")
            .and_then(|v| v.as_u64())
            .filter(|&n| n > 0)
            .or_else(|| {
                row.get("lfs")
                    .and_then(|l| l.get("size"))
                    .and_then(|v| v.as_u64())
                    .filter(|&n| n > 0)
            });
        let sha = row
            .get("lfs")
            .and_then(|l| l.get("oid").or_else(|| l.get("sha256")))
            .or_else(|| row.get("oid"))
            .and_then(|v| v.as_str())
            .map(str::trim)
            .filter(|d| d.len() == 64 && d.bytes().all(|b| b.is_ascii_hexdigit()))
            .map(String::from);
        out.push((clean_path, size, sha));
    }
    out
}

async fn fetch_hf_single_model_json(
    client: &reqwest::Client,
    base_url: &str,
    repo_id: &str,
) -> Result<serde_json::Value> {
    if is_hf_offline_env() {
        return Err(crate::boot::offline_fallback::offline_egress_blocked_error(
            "fetch_hf_single_model_json",
            repo_id.trim(),
            "Offline mode active (`--offline` / `SELFWARE_OFFLINE` / `HF_HUB_OFFLINE=1`): HF model metadata egress blocked",
        ));
    }
    let clean_repo = validate_hf_repo_id(repo_id)?;
    let url = format!("{base_url}/api/models/{clean_repo}?blobs=true");
    crate::boot::offline_fallback::ensure_endpoint_allowed_in_offline_mode(&url)?;
    let mut req = client.get(&url);
    if let Some(tok) = hf_token_if_huggingface_host(&url) {
        req = req.bearer_auth(tok);
    }
    let resp = req
        .send()
        .await
        .with_context(|| format!("querying HF model metadata `{url}`"))?;
    let status = resp.status();
    if !status.is_success() {
        bail!("HF Hub returned HTTP {status} for `{repo_id}`");
    }
    resp.json::<serde_json::Value>()
        .await
        .with_context(|| format!("invalid JSON from HF Hub for `{repo_id}`"))
}

fn parse_hf_model_entry(
    val: &serde_json::Value,
    base_url: &str,
    hw_ctx: &ResolvedHwAndDisk,
    cache_dir: &Path,
    kv_override: Option<KvPrecision>,
    ctx_override: Option<usize>,
    quant_hint: Option<&str>,
) -> Option<ModelCandidate> {
    let hw = &hw_ctx.hw;
    let avail_disk_mb = hw_ctx.avail_disk_mb;
    let disk_measured = hw_ctx.disk_measured;
    let disk_simulated = hw_ctx.disk_simulated;
    let ram_input_available = hw_ctx.ram_input_available;
    let ram_measured = hw_ctx.ram_measured;
    let is_simulated = hw.simulated || disk_simulated;

    let raw_id = val
        .get("id")
        .or_else(|| val.get("modelId"))
        .and_then(|v| v.as_str())
        .map(strip_control_chars)?;
    let id = validate_hf_repo_id(raw_id.trim()).ok()?;
    let author = val
        .get("author")
        .and_then(|v| v.as_str())
        .map(strip_control_chars)
        .filter(|s| !s.trim().is_empty())
        .or_else(|| id.split('/').next().map(String::from));
    let revision = val
        .get("sha")
        .and_then(|v| v.as_str())
        .map(strip_control_chars)
        .and_then(|r| validate_hf_revision(r.trim()).ok());
    let downloads = val.get("downloads").and_then(|v| v.as_u64()).unwrap_or(0);
    let likes = val.get("likes").and_then(|v| v.as_u64()).unwrap_or(0);
    let trending_score = val
        .get("trendingScore")
        .and_then(|v| v.as_f64())
        .unwrap_or(0.0);
    let task = val
        .get("pipeline_tag")
        .and_then(|v| v.as_str())
        .map(strip_control_chars)
        .filter(|s| !s.trim().is_empty())
        .unwrap_or_else(|| "text-generation".to_string());
    let tags: Vec<String> = val
        .get("tags")
        .and_then(|t| t.as_array())
        .map(|arr| {
            arr.iter()
                .filter_map(|v| v.as_str().map(strip_control_chars))
                .filter(|s| !s.trim().is_empty())
                .collect()
        })
        .unwrap_or_default();
    let gguf = val.get("gguf");
    let arch = strip_control_chars(&infer_arch_from_hf(&id, &tags, gguf));
    let context_length = ctx_override
        .or_else(|| {
            gguf.and_then(|g| g.get("context_length"))
                .and_then(|v| v.as_u64())
                .map(|v| v as usize)
        })
        .filter(|&c| c > 0);
    let total_params = gguf.and_then(|g| g.get("total")).and_then(|v| v.as_u64());

    let siblings = val
        .get("siblings")
        .and_then(|s| s.as_array())
        .map(|v| v.as_slice())
        .unwrap_or(&[]);
    let had_raw_gguf_sibling = siblings.iter().any(|s| {
        s.get("rfilename")
            .and_then(|v| v.as_str())
            .is_some_and(|n| n.to_ascii_lowercase().ends_with(".gguf"))
    });
    let picked = pick_best_gguf_sibling(siblings, quant_hint, None);
    if had_raw_gguf_sibling && picked.is_none() {
        return None;
    }
    let (file_name, sibling_size, sibling_sha) = match picked {
        Some(ok) => ok,
        None => {
            let fallback_name = format!(
                "{}.gguf",
                id.rsplit('/')
                    .next()
                    .unwrap_or("model")
                    .to_ascii_lowercase()
            );
            let clean_fallback = validate_safe_gguf_filename(&fallback_name).ok()?;
            (clean_fallback, None, None)
        }
    };

    let quant = strip_control_chars(
        &gguf
            .and_then(|g| g.get("quantization"))
            .and_then(|v| v.as_str())
            .map(String::from)
            .filter(|s| !s.trim().is_empty())
            .unwrap_or_else(|| infer_quant_from_text(&format!("{file_name} {}", tags.join(" ")))),
    );

    let size_bytes = sibling_size.unwrap_or(0);
    let size_measured = size_bytes > 0;
    let size_mb = size_bytes.div_ceil(1024 * 1024);
    let kv = kv_override.unwrap_or(KvPrecision::GsqQ4_0);
    let (req_ram_mb, ram_est_ok) = match context_length {
        Some(ctx) => estimate_hf_ram_mb(size_bytes, total_params, &quant, ctx, kv),
        None => (0, false),
    };

    let pinned_sha256 = sibling_sha.as_deref().is_some_and(is_valid_sha256_hex);
    let on_disk_sha256_verified = !hw.simulated
        && pinned_sha256
        && sibling_sha.as_deref().is_some_and(|expected_sha| {
            join_safe_model_dest(cache_dir, &file_name)
                .is_ok_and(|dest| check_verified_gguf_cached(&dest, expected_sha, sibling_size))
        });
    let cached_on_disk = on_disk_sha256_verified;
    let req_disk_mb = if cached_on_disk {
        64
    } else if size_measured {
        size_mb.saturating_add(GUIDE_MIN_FREE_DISK_RESERVE_MB)
    } else {
        GUIDE_MIN_FREE_DISK_RESERVE_MB
    };

    let measured_host_ram = if hw.ram_available_measured {
        hw.ram_available_mb
    } else {
        0
    };
    let discrete_vram_fits = (context_length.is_some()
        && hw_ctx.measured_discrete_vram_mb > 0
        && ram_est_ok
        && req_ram_mb > 0)
        .then_some(hw_ctx.measured_discrete_vram_mb >= req_ram_mb);
    let ram_ok = context_length.is_some()
        && ram_input_available
        && hw.ram_available_measured
        && ram_est_ok
        && measured_host_ram >= req_ram_mb;
    let disk_reserve_ok = check_download_disk_reserve_with_provenance(
        &id,
        size_bytes,
        cached_on_disk,
        avail_disk_mb,
        disk_measured,
        disk_simulated,
    )
    .is_ok();
    let hardware_fits = context_length.is_some() && ram_ok && disk_reserve_ok && size_measured;

    let rev_segment = revision.as_deref().unwrap_or("main");
    let download_url = Some(format!("{base_url}/{id}/resolve/{rev_segment}/{file_name}"));
    let kv_comp = kv.compression_vs_f16(128);
    let kv_score = score_kv_efficiency(kv, 128);
    let fit_score = (if hardware_fits { 1000.0 } else { 0.0 })
        + (if cached_on_disk { 100.0 } else { 0.0 })
        + (if pinned_sha256 { 25.0 } else { 0.0 })
        + trending_score
        + kv_score;

    let fit_reason = if !ram_input_available || !hw.ram_available_measured {
        if hw_ctx.measured_discrete_vram_mb > 0 {
            "Discrete VRAM measured, but host RAM unmeasured — hardware fit unverified.".to_string()
        } else {
            "Host RAM unmeasured; refusing to claim fit.".to_string()
        }
    } else if !size_measured {
        "GGUF file size unmeasured from HF metadata.".to_string()
    } else if context_length.is_none() {
        "GGUF context_length unmeasured from HF metadata; refusing to claim fit.".to_string()
    } else if !ram_ok {
        format!("Needs ~{req_ram_mb} MiB RAM (have {measured_host_ram} MiB).")
    } else if !disk_measured && !disk_simulated {
        "Free disk space unmeasured; cannot verify 4096 MiB reserve.".to_string()
    } else if !disk_reserve_ok {
        format!(
            "Needs {req_disk_mb} MiB disk incl. {GUIDE_MIN_FREE_DISK_RESERVE_MB} MiB reserve (have {avail_disk_mb} MiB)."
        )
    } else if is_simulated {
        format!(
            "Trending HF GGUF — Fits simulated hardware (projected KV estimate: {req_ram_mb} MiB req, KV {} {:.2}x vs F16, score {trending_score:.1}).",
            kv.short_badge(),
            kv_comp
        )
    } else {
        format!(
            "Trending HF GGUF — Fits host RAM/VRAM (projected heuristic KV estimate: {req_ram_mb} MiB req, KV {} {:.2}x vs F16, score {trending_score:.1}).",
            kv.short_badge(),
            kv_comp
        )
    };

    let weights_fit_measured = !is_simulated
        && ram_measured
        && size_measured
        && (measured_host_ram >= size_mb.saturating_add(160)
            || hw_ctx.measured_discrete_vram_mb >= size_mb.saturating_add(160));
    let fit_verification_status = crate::engine::hardware_probe::classify_fit_verification_status(
        is_simulated,
        weights_fit_measured,
        true,
    )
    .to_string();

    Some(ModelCandidate {
        id: id.clone(),
        model_id: id,
        slug: None,
        source: "huggingface".to_string(),
        author,
        file_name,
        download_url,
        sha256: sibling_sha,
        revision,
        size_bytes,
        size_mb,
        size_measured,
        task,
        architecture: arch,
        quantization: quant,
        kv_precision: kv.as_str().to_string(),
        kv_compression_vs_f16: kv_comp,
        context_length,
        required_ram_mb: req_ram_mb,
        available_ram_mb: measured_host_ram,
        required_disk_mb: req_disk_mb,
        available_disk_mb: avail_disk_mb,
        ram_measured,
        disk_measured,
        weights_fit_measured,
        kv_fit_measured: false,
        kv_projection_heuristic: true,
        kv_fit_estimated: true,
        fit_verified: false,
        fit_verification_status,
        disk_simulated,
        simulated: is_simulated,
        hardware_fits,
        projected_fit: hardware_fits,
        authorized_fit: false,
        ready: false,
        ram_ok,
        discrete_vram_fits,
        disk_reserve_ok,
        cached_on_disk,
        on_disk_sha256_verified,
        verified_catalog: false,
        pinned_sha256,
        trending_score,
        downloads,
        likes,
        kv_score,
        fit_score,
        fit_reason,
        raw_behavior_gate_passed: false,
        behavior_gate_note: Some("External HF model: run `selfware models test --honeypot` or upgrade canary to verify Behavior Gate.".to_string()),
        tags,
    })
}

async fn query_hf_trending_models(
    query: &ModelDiscoveryQuery,
    hw_ctx: &ResolvedHwAndDisk,
) -> Result<Vec<ModelCandidate>> {
    if query.offline || is_hf_offline_env() {
        return Err(crate::boot::offline_fallback::offline_egress_blocked_error(
            "query_hf_trending_models",
            "huggingface_hub",
            "Offline mode active (`--offline` / `SELFWARE_OFFLINE` / `HF_HUB_OFFLINE=1`): HF trending/search egress blocked",
        ));
    }
    let base_url = resolve_hf_api_base()?;
    crate::boot::offline_fallback::ensure_endpoint_allowed_in_offline_mode(&base_url)?;
    let client = build_hf_http_client(&base_url, Duration::from_secs(10))?;
    let fetch_limit = query.limit.clamp(5, 50);

    let mut url = reqwest::Url::parse(&format!("{base_url}/api/models"))?;
    {
        let mut qp = url.query_pairs_mut();
        qp.append_pair("sort", "trendingScore");
        qp.append_pair("direction", "-1");
        qp.append_pair("filter", "gguf");
        qp.append_pair("full", "true");
        qp.append_pair("limit", &fetch_limit.to_string());
        if let Some(ref q) = query.query {
            let qt = q.trim();
            if !qt.is_empty() {
                qp.append_pair("search", qt);
            }
        }
        if let Some(ref task) = query.task {
            let tt = task.trim();
            if !tt.is_empty() && tt != "all" {
                qp.append_pair("pipeline_tag", tt);
            }
        }
    }

    let mut req = client.get(url.as_str());
    if let Some(tok) = hf_token_if_huggingface_host(url.as_str()) {
        req = req.bearer_auth(tok);
    }
    let resp = req
        .send()
        .await
        .with_context(|| format!("HF Hub request failed for `{}`", url))?;
    let status = resp.status();
    if !status.is_success() {
        bail!("HF Hub returned HTTP {status}");
    }
    let rows = resp
        .json::<Vec<serde_json::Value>>()
        .await
        .context("invalid JSON array from HF Hub /api/models")?;

    let mut out = Vec::new();
    for mut row in rows {
        let needs_enrich = row
            .get("siblings")
            .and_then(|s| s.as_array())
            .map(|arr| {
                !arr.iter().any(|s| {
                    s.get("rfilename")
                        .and_then(|v| v.as_str())
                        .is_some_and(|n| n.to_ascii_lowercase().ends_with(".gguf"))
                        && s.get("lfs")
                            .and_then(|l| l.get("sha256").or_else(|| l.get("oid")))
                            .is_some()
                })
            })
            .unwrap_or(true);
        if needs_enrich && out.len() < 5 {
            if let Some(raw_repo_id) = row.get("id").and_then(|v| v.as_str()) {
                let cleaned_repo = strip_control_chars(raw_repo_id);
                if let Ok(repo_id) = validate_hf_repo_id(cleaned_repo.trim()) {
                    let rev = row
                        .get("sha")
                        .and_then(|v| v.as_str())
                        .map(strip_control_chars)
                        .and_then(|r| validate_hf_revision(r.trim()).ok());
                    if let Ok(detail) =
                        fetch_hf_single_model_json(&client, &base_url, &repo_id).await
                    {
                        if let (Some(dst), Some(src)) = (row.as_object_mut(), detail.as_object()) {
                            for k in ["gguf", "siblings", "sha"] {
                                if let Some(v) = src.get(k) {
                                    dst.insert(k.to_string(), v.clone());
                                }
                            }
                        }
                    }
                    let tree =
                        fetch_hf_tree_gguf_files(&client, &base_url, &repo_id, rev.as_deref())
                            .await;
                    if !tree.is_empty() {
                        let enriched_siblings: Vec<serde_json::Value> = tree
                            .into_iter()
                            .map(|(f, sz, sha)| {
                                serde_json::json!({
                                    "rfilename": f,
                                    "size": sz,
                                    "lfs": { "sha256": sha.unwrap_or_default(), "size": sz }
                                })
                            })
                            .collect();
                        if let Some(dst) = row.as_object_mut() {
                            dst.insert(
                                "siblings".to_string(),
                                serde_json::Value::Array(enriched_siblings),
                            );
                        }
                    }
                }
            }
        }

        if let Some(cand) = parse_hf_model_entry(
            &row,
            &base_url,
            hw_ctx,
            &query.cache_dir,
            query.kv,
            None,
            query.quant.as_deref(),
        ) {
            out.push(cand);
        }
    }
    Ok(out)
}

pub const DEFAULT_OLLAMA_API_BASE: &str = "http://127.0.0.1:11434";

/// Resolve the local Ollama HTTP API base URL from `SELFWARE_OLLAMA_API_BASE`,
/// defaulting to `http://127.0.0.1:11434` and restricting overrides to loopback
/// `http://` hosts without embedded credentials.
pub fn resolve_ollama_api_base() -> Result<String> {
    let raw = std::env::var("SELFWARE_OLLAMA_API_BASE")
        .ok()
        .map(|s| s.trim().trim_end_matches('/').to_string())
        .filter(|s| !s.is_empty())
        .unwrap_or_else(|| DEFAULT_OLLAMA_API_BASE.to_string());
    if url_has_embedded_credentials(&raw) {
        bail!("Refused Ollama API base URL with embedded credentials");
    }
    let parsed = reqwest::Url::parse(&raw)
        .with_context(|| format!("Invalid Ollama API base URL `{raw}`"))?;
    let scheme = parsed.scheme().to_ascii_lowercase();
    let host = parsed.host_str().unwrap_or("");
    let is_loopback = host.eq_ignore_ascii_case("127.0.0.1")
        || host.eq_ignore_ascii_case("localhost")
        || host == "::1"
        || host == "[::1]";
    if scheme != "http" || !is_loopback {
        bail!(
            "Refused non-loopback Ollama API base URL `{raw}` (only http://127.0.0.1 or http://localhost is allowed)"
        );
    }
    Ok(raw)
}

async fn query_ollama_local_tags_at(
    base_url: &str,
    hw_ctx: &ResolvedHwAndDisk,
    kv_override: Option<KvPrecision>,
) -> Vec<ModelCandidate> {
    let kv = kv_override.unwrap_or(KvPrecision::GsqQ4_0);
    let hw = &hw_ctx.hw;
    let avail_disk_mb = hw_ctx.avail_disk_mb;
    let disk_measured = hw_ctx.disk_measured;
    let disk_simulated = hw_ctx.disk_simulated;
    let ram_input_available = hw_ctx.ram_input_available;
    let ram_measured = hw_ctx.ram_measured;
    let is_simulated = hw.simulated || disk_simulated;

    let Ok(client) = reqwest::Client::builder()
        .no_proxy()
        .redirect(reqwest::redirect::Policy::none())
        .timeout(Duration::from_millis(500))
        .build()
    else {
        return Vec::new();
    };
    let tags_url = format!("{}/api/tags", base_url.trim_end_matches('/'));
    let Ok(resp) = client.get(&tags_url).send().await else {
        return Vec::new();
    };
    if !resp.status().is_success() {
        return Vec::new();
    }
    let Ok(val) = resp.json::<serde_json::Value>().await else {
        return Vec::new();
    };
    if crate::boot::model::is_stub_json_value(&val) {
        return Vec::new();
    }
    let Some(models) = val.get("models").and_then(|m| m.as_array()) else {
        return Vec::new();
    };
    let measured_host_ram = if hw.ram_available_measured {
        hw.ram_available_mb
    } else {
        0
    };
    let mut out = Vec::new();
    for item in models {
        if crate::boot::model::is_stub_json_value(item) {
            continue;
        }
        let Some(raw_name) = item.get("name").and_then(|v| v.as_str()) else {
            continue;
        };
        let name = strip_control_chars(raw_name).trim().to_string();
        if name.is_empty() || crate::config::unpack::is_non_chat_model_entry(&name, Some(item)) {
            continue;
        }
        let size_bytes = item.get("size").and_then(|v| v.as_u64()).unwrap_or(0);
        let digest = item
            .get("digest")
            .and_then(|v| v.as_str())
            .map(strip_control_chars)
            .map(|s| s.trim().to_string())
            .filter(|s| !s.is_empty());
        let quant = item
            .get("details")
            .and_then(|d| d.get("quantization_level"))
            .and_then(|v| v.as_str())
            .map(strip_control_chars)
            .map(|s| s.trim().to_string())
            .filter(|s| !s.is_empty())
            .unwrap_or_else(|| infer_quant_from_text(&name));
        let arch = item
            .get("details")
            .and_then(|d| d.get("family"))
            .and_then(|v| v.as_str())
            .map(|s| strip_control_chars(s).trim().to_ascii_lowercase())
            .filter(|s| !s.is_empty())
            .unwrap_or_else(|| "llama".to_string());
        let ollama_ctx = item
            .get("context_length")
            .or_else(|| item.get("details").and_then(|d| d.get("context_length")))
            .and_then(|v| v.as_u64())
            .filter(|&c| c > 0)
            .map(|c| c as usize);
        let (req_ram_mb, ram_est_ok) = match ollama_ctx {
            Some(ctx) => estimate_hf_ram_mb(size_bytes, None, &quant, ctx, kv),
            None => (0, false),
        };
        let discrete_vram_fits = (ollama_ctx.is_some()
            && hw_ctx.measured_discrete_vram_mb > 0
            && ram_est_ok
            && req_ram_mb > 0)
            .then_some(hw_ctx.measured_discrete_vram_mb >= req_ram_mb);
        let ram_ok = ollama_ctx.is_some()
            && ram_input_available
            && hw.ram_available_measured
            && ram_est_ok
            && measured_host_ram >= req_ram_mb;
        let disk_ok = check_download_disk_reserve_with_provenance(
            &name,
            size_bytes,
            false,
            avail_disk_mb,
            disk_measured,
            disk_simulated,
        )
        .is_ok();
        let hardware_fits = ollama_ctx.is_some() && ram_ok && disk_ok && size_bytes > 0;
        let fit_reason = if !ram_input_available || !hw.ram_available_measured {
            if hw_ctx.measured_discrete_vram_mb > 0 {
                "Discrete VRAM measured, but host RAM unmeasured — hardware fit unverified."
                    .to_string()
            } else {
                "Host RAM unmeasured; refusing to claim fit.".to_string()
            }
        } else if ollama_ctx.is_none() {
            "Ollama /api/tags does not report GGUF context_length or verified on-disk blob; refusing to claim fit."
                .to_string()
        } else if !ram_ok {
            format!("Needs ~{req_ram_mb} MiB RAM (have {measured_host_ram} MiB).")
        } else if !disk_measured && !disk_simulated {
            "Free disk space unmeasured; cannot verify scratch disk.".to_string()
        } else if !disk_ok {
            format!("Insufficient disk reserve (available {avail_disk_mb} MiB).")
        } else if is_simulated {
            format!(
                "Local Ollama daemon model — Fits simulated hardware (projected KV estimate: {req_ram_mb} MiB req)."
            )
        } else {
            format!(
                "Local Ollama daemon model — Fits host RAM/VRAM (projected heuristic KV estimate: {req_ram_mb} MiB req)."
            )
        };
        let size_mb = size_bytes.div_ceil(1024 * 1024);
        let req_disk_mb = if size_bytes > 0 {
            size_mb.saturating_add(GUIDE_MIN_FREE_DISK_RESERVE_MB)
        } else {
            GUIDE_MIN_FREE_DISK_RESERVE_MB
        };
        let weights_fit_measured = !is_simulated
            && ram_measured
            && size_bytes > 0
            && (measured_host_ram >= size_mb.saturating_add(160)
                || hw_ctx.measured_discrete_vram_mb >= size_mb.saturating_add(160));
        let fit_verification_status =
            crate::engine::hardware_probe::classify_fit_verification_status(
                is_simulated,
                weights_fit_measured,
                true,
            )
            .to_string();
        out.push(ModelCandidate {
            id: format!("ollama:{name}"),
            model_id: name.clone(),
            slug: None,
            source: "ollama".to_string(),
            author: Some("ollama-local".to_string()),
            file_name: name,
            download_url: None,
            sha256: digest,
            revision: None,
            size_bytes,
            size_mb,
            size_measured: size_bytes > 0,
            task: "text-generation".to_string(),
            architecture: arch,
            quantization: quant,
            kv_precision: kv.as_str().to_string(),
            kv_compression_vs_f16: kv.compression_vs_f16(128),
            context_length: ollama_ctx,
            required_ram_mb: req_ram_mb,
            available_ram_mb: measured_host_ram,
            required_disk_mb: req_disk_mb,
            available_disk_mb: avail_disk_mb,
            ram_measured,
            disk_measured,
            weights_fit_measured,
            kv_fit_measured: false,
            kv_projection_heuristic: true,
            kv_fit_estimated: true,
            fit_verified: false,
            fit_verification_status,
            disk_simulated,
            simulated: is_simulated,
            hardware_fits,
            projected_fit: hardware_fits,
            authorized_fit: false,
            ready: false,
            ram_ok,
            discrete_vram_fits,
            disk_reserve_ok: disk_ok,
            cached_on_disk: false,
            on_disk_sha256_verified: false,
            verified_catalog: false,
            pinned_sha256: false,
            trending_score: 0.0,
            downloads: 0,
            likes: 0,
            kv_score: score_kv_efficiency(kv, 128),
            fit_score: if hardware_fits { 950.0 } else { 10.0 },
            fit_reason,
            raw_behavior_gate_passed: false,
            behavior_gate_note: Some("Local Ollama daemon model: run `selfware models test --honeypot` to verify Behavior Gate.".to_string()),
            tags: vec!["ollama".into()],
        });
    }
    out
}

async fn query_ollama_local_tags(
    hw_ctx: &ResolvedHwAndDisk,
    kv_override: Option<KvPrecision>,
) -> Vec<ModelCandidate> {
    let Ok(base_url) = resolve_ollama_api_base() else {
        return Vec::new();
    };
    query_ollama_local_tags_at(&base_url, hw_ctx, kv_override).await
}

fn candidate_matches_filters(c: &ModelCandidate, q: &ModelDiscoveryQuery) -> bool {
    if q.cached_only && !c.cached_on_disk {
        return false;
    }
    if let Some(ref query_str) = q.query {
        let needle = query_str.trim().to_ascii_lowercase();
        if !needle.is_empty() {
            let hay = format!(
                "{} {} {} {} {} {} {}",
                c.id,
                c.model_id,
                c.slug.as_deref().unwrap_or(""),
                c.file_name,
                c.architecture,
                c.quantization,
                c.tags.join(" ")
            )
            .to_ascii_lowercase();
            if !hay.contains(&needle) {
                return false;
            }
        }
    }
    if let Some(ref task) = q.task {
        let tn = task.trim().to_ascii_lowercase();
        if !tn.is_empty() && tn != "all" {
            let matches_task = c.task.eq_ignore_ascii_case(&tn)
                || c.tags.iter().any(|t| t.eq_ignore_ascii_case(&tn));
            if !matches_task {
                return false;
            }
        }
    }
    if let Some(ref quant) = q.quant {
        let qn = quant.trim().to_ascii_lowercase();
        if !qn.is_empty() && qn != "all" {
            let matches_quant = c.quantization.to_ascii_lowercase().contains(&qn)
                || c.file_name.to_ascii_lowercase().contains(&qn)
                || c.tags.iter().any(|t| t.to_ascii_lowercase().contains(&qn))
                || (qn == "turboquant"
                    && (c.kv_precision == "rotated_q4k2v"
                        || c.kv_precision == "rotated_q4_0"
                        || c.kv_precision == "rotated_q2_0"
                        || c.tags.iter().any(|t| t.eq_ignore_ascii_case("turboquant"))))
                || (qn == "gsq"
                    && (c.kv_precision == "gsq_q4_0"
                        || c.id.to_ascii_lowercase().contains("gsq")
                        || c.tags.iter().any(|t| t.eq_ignore_ascii_case("gsq"))));
            if !matches_quant {
                return false;
            }
        }
    }
    if let Some(ref arch) = q.arch {
        let an = arch.trim().to_ascii_lowercase();
        if !an.is_empty() && an != "all" {
            let matches_arch = c.architecture.eq_ignore_ascii_case(&an)
                || c.architecture.to_ascii_lowercase().starts_with(&an)
                || c.tags.iter().any(|t| t.eq_ignore_ascii_case(&an));
            if !matches_arch {
                return false;
            }
        }
    }
    if let Some(kv) = q.kv {
        let matches_kv = c.kv_precision == kv.as_str()
            || (kv == KvPrecision::RotatedQ4_0
                && matches!(
                    c.kv_precision.as_str(),
                    "rotated_q4k2v" | "rotated_q4_0" | "gsq_q4_0"
                ))
            || (kv == KvPrecision::RotatedQ4K2V
                && matches!(c.kv_precision.as_str(), "rotated_q4k2v" | "gsq_q4_0"));
        if !matches_kv {
            return false;
        }
    }
    if let Some(min_ctx) = q.min_ctx {
        if c.context_length.is_none_or(|ctx| ctx < min_ctx) {
            return false;
        }
    }
    if let Some(max_ram) = q.max_ram_mb {
        if c.required_ram_mb == 0 || c.required_ram_mb > max_ram {
            return false;
        }
    }
    if let Some(max_disk) = q.max_disk_mb {
        if c.size_mb > max_disk {
            return false;
        }
    }
    true
}

/// Discover models across Hugging Face trending API, verified local cohort
/// catalog, local `.gguf` cache, and optional local Ollama tags with
/// deterministic offline fallback.
pub async fn search_models(query: &ModelDiscoveryQuery) -> Result<ModelSearchReport> {
    if let Some(ref arch) = query.arch {
        validate_arch_filter(arch)?;
    }
    if let Some(ref task) = query.task {
        validate_task_filter(task)?;
    }

    let hw_ctx = try_resolve_hardware_and_disk(query)?;
    let env_offline = is_hf_offline_env();
    let effective_offline = query.offline || env_offline;

    let want_catalog = matches!(query.source, ModelSource::All | ModelSource::Catalog);
    let want_local = matches!(query.source, ModelSource::All | ModelSource::Local);
    let want_hf = matches!(query.source, ModelSource::All | ModelSource::HuggingFace);
    let want_ollama = matches!(query.source, ModelSource::All | ModelSource::Ollama);

    let mut offline_fallback = effective_offline && want_hf;
    let mut warning: Option<String> = None;
    let mut candidates: Vec<ModelCandidate> = Vec::new();

    if want_hf && !effective_offline {
        match query_hf_trending_models(query, &hw_ctx).await {
            Ok(hf_rows) => candidates.extend(hf_rows),
            Err(err) => {
                offline_fallback = true;
                warning = Some(format!(
                    "HF Hub query failed ({err:#}); falling back deterministically to verified offline catalog and local cache."
                ));
            }
        }
    } else if want_hf && effective_offline && query.source == ModelSource::HuggingFace {
        offline_fallback = true;
        warning = Some(
            "Offline mode active (`--offline` / `HF_HUB_OFFLINE=1`); returning deterministic catalog and local cache results."
                .to_string(),
        );
    }

    if want_catalog || (want_hf && offline_fallback) {
        for spec in BOOT_MODELS {
            candidates.push(compute_cohort_candidate(
                spec,
                &hw_ctx,
                &query.cache_dir,
                query.kv,
                None,
            ));
        }
    }

    if want_local || (want_hf && offline_fallback) {
        let local_rows = scan_local_gguf_candidates(&query.cache_dir, &hw_ctx, query.kv, None);
        let existing_files: HashSet<String> = candidates
            .iter()
            .filter(|c| c.cached_on_disk)
            .map(|c| c.file_name.to_ascii_lowercase())
            .collect();
        for row in local_rows {
            if !existing_files.contains(&row.file_name.to_ascii_lowercase()) {
                candidates.push(row);
            }
        }
    }

    if want_ollama && !effective_offline {
        candidates.extend(query_ollama_local_tags(&hw_ctx, query.kv).await);
    }

    // Deduplicate by (source, id) preserving deterministic order
    let mut seen: HashSet<(String, String)> = HashSet::new();
    candidates.retain(|c| seen.insert((c.source.clone(), c.id.to_ascii_lowercase())));

    let mut filtered: Vec<ModelCandidate> = candidates
        .into_iter()
        .filter(|c| candidate_matches_filters(c, query))
        .collect();

    if query.trending {
        filtered.sort_by(|a, b| {
            b.trending_score
                .partial_cmp(&a.trending_score)
                .unwrap_or(std::cmp::Ordering::Equal)
                .then_with(|| {
                    b.fit_score
                        .partial_cmp(&a.fit_score)
                        .unwrap_or(std::cmp::Ordering::Equal)
                })
                .then_with(|| a.id.cmp(&b.id))
        });
    } else if offline_fallback || query.source == ModelSource::Catalog {
        // Keep deterministic catalog order when offline unless filtering strictly by fit
    } else {
        filtered.sort_by(|a, b| {
            b.fit_score
                .partial_cmp(&a.fit_score)
                .unwrap_or(std::cmp::Ordering::Equal)
                .then_with(|| a.id.cmp(&b.id))
        });
    }

    if query.limit > 0 && filtered.len() > query.limit {
        filtered.truncate(query.limit);
    }

    Ok(ModelSearchReport {
        ok: true,
        source: query.source.as_str().to_string(),
        offline: effective_offline,
        offline_fallback,
        trending: query.trending,
        warning,
        count: filtered.len(),
        results: filtered.clone(),
        models: filtered,
    })
}

fn candidate_matches_prefer(
    c: &ModelCandidate,
    p: &str,
    preferred_kv: Option<KvPrecision>,
) -> bool {
    c.id.to_ascii_lowercase().contains(p)
        || c.slug
            .as_deref()
            .is_some_and(|s| s.to_ascii_lowercase().contains(p))
        || c.quantization.to_ascii_lowercase().contains(p)
        || c.kv_precision.to_ascii_lowercase().contains(p)
        || c.tags.iter().any(|t| t.to_ascii_lowercase().contains(p))
        || preferred_kv.is_some_and(|kv| c.kv_precision == kv.as_str())
}

/// Select the highest-scoring hardware-fitted verified model for `--ctx`,
/// `--prefer`, and optional `--source` / `--simulate-hardware-json`.
pub async fn select_best_model(
    source_filter: Option<&str>,
    ctx: Option<usize>,
    prefer: Option<&str>,
    hw_override: Option<HardwareProfile>,
    cache_dir: &Path,
) -> ModelSelectionOutcome {
    let prefer_norm = prefer
        .map(str::trim)
        .filter(|s| !s.is_empty())
        .map(|s| s.to_ascii_lowercase());
    let preferred_kv = prefer_norm.as_deref().and_then(KvPrecision::from_cli_str);
    let override_sim = hw_override.as_ref().is_some_and(|h| h.simulated);

    // Reject arbitrary URLs or unknown non-catalog model IDs fail-closed (`T2-A4-01`, `T2-A4-02`, `T2-R3-F5-05`)
    let mut pinned_spec: Option<&'static BootModelSpec> = None;
    if let Some(src) = source_filter.map(str::trim).filter(|s| !s.is_empty()) {
        let lower = src.to_ascii_lowercase();
        if lower != "all" && lower != "catalog" && lower != "cohort" {
            if lower.contains("://") {
                return ModelSelectionOutcome {
                    ok: false,
                    feasible: false,
                    model_id: None,
                    id: None,
                    slug: None,
                    file_name: None,
                    kv_precision: None,
                    context_length: None,
                    required_ram_mb: None,
                    available_ram_mb: None,
                    disk_reserve_ok: false,
                    weights_fit_measured: false,
                    kv_fit_measured: false,
                    kv_projection_heuristic: true,
                    kv_fit_estimated: true,
                    fit_verified: false,
                    projected_fit: false,
                    authorized_fit: false,
                    ready: false,
                    fit_verification_status: crate::engine::hardware_probe::classify_fit_verification_status(
                        override_sim,
                        false,
                        true,
                    )
                    .to_string(),
                    simulated: override_sim,
                    raw_behavior_gate_passed: false,
                    behavior_gate_note: None,
                    selected: None,
                    reason: format!(
                        "Refused arbitrary external URL `{src}`: only verified catalog models are permitted."
                    ),
                    rationale: "External unverified URLs lack pinned SHA-256 catalog digests."
                        .to_string(),
                    guardrails_triggered: vec!["unverified_catalog_source".to_string()],
                    error: Some(format!(
                        "Refused `{src}`: must be a verified catalog model ID or slug."
                    )),
                    remediation: Some(
                        "Run `selfware models search` to list verified catalog models."
                            .to_string(),
                    ),
                };
            }
            if let Some(guide) = find_guide_model(src) {
                pinned_spec = find_boot_model_spec(guide.model_id);
            } else if let Some(spec) = find_boot_model_spec(src) {
                pinned_spec = Some(spec);
            } else {
                return ModelSelectionOutcome {
                    ok: false,
                    feasible: false,
                    model_id: None,
                    id: None,
                    slug: None,
                    file_name: None,
                    kv_precision: None,
                    context_length: None,
                    required_ram_mb: None,
                    available_ram_mb: None,
                    disk_reserve_ok: false,
                    weights_fit_measured: false,
                    kv_fit_measured: false,
                    kv_projection_heuristic: true,
                    kv_fit_estimated: true,
                    fit_verified: false,
                    projected_fit: false,
                    authorized_fit: false,
                    ready: false,
                    fit_verification_status: crate::engine::hardware_probe::classify_fit_verification_status(
                        override_sim,
                        false,
                        true,
                    )
                    .to_string(),
                    simulated: override_sim,
                    raw_behavior_gate_passed: false,
                    behavior_gate_note: None,
                    selected: None,
                    reason: format!("Unknown model `{src}`: not present in the verified catalog."),
                    rationale: "Refusing unverified model selection outside the pinned catalog."
                        .to_string(),
                    guardrails_triggered: vec!["unknown_catalog_model".to_string()],
                    error: Some(format!("Unknown catalog model `{src}`.")),
                    remediation: Some(
                        "Choose a verified catalog slug: gemma, lfm3, lfm3-looped, slq, bonsai, inkling."
                            .to_string(),
                    ),
                };
            }
        }
    }

    let query = ModelDiscoveryQuery {
        source: ModelSource::Catalog,
        cache_dir: cache_dir.to_path_buf(),
        hardware_override: hw_override.clone(),
        ..Default::default()
    };
    let hw_ctx = match try_resolve_hardware_and_disk(&query) {
        Ok(ctx) => ctx,
        Err(err) => {
            return ModelSelectionOutcome {
                ok: false,
                feasible: false,
                model_id: None,
                id: None,
                slug: None,
                file_name: None,
                kv_precision: None,
                context_length: None,
                required_ram_mb: None,
                available_ram_mb: None,
                disk_reserve_ok: false,
                weights_fit_measured: false,
                kv_fit_measured: false,
                kv_projection_heuristic: true,
                kv_fit_estimated: true,
                fit_verified: false,
                projected_fit: false,
                authorized_fit: false,
                ready: false,
                fit_verification_status: "simulated".to_string(),
                simulated: true,
                raw_behavior_gate_passed: false,
                behavior_gate_note: None,
                selected: None,
                reason: format!("Invalid simulated hardware profile: {err:#}"),
                rationale: "Malformed simulated hardware JSON fails closed before live probing."
                    .to_string(),
                guardrails_triggered: vec!["invalid_simulated_hardware_json".to_string()],
                error: Some(format!("{err:#}")),
                remediation: Some(
                    "Fix `SELFWARE_SIMULATE_HARDWARE_JSON` / `--simulate-hardware-json` or unset it to probe real host hardware."
                        .to_string(),
                ),
            };
        }
    };
    let is_simulated = hw_ctx.hw.simulated || hw_ctx.disk_simulated;
    let unverified_status =
        crate::engine::hardware_probe::classify_fit_verification_status(is_simulated, false, true)
            .to_string();
    let disk_has_space = (hw_ctx.disk_measured || hw_ctx.disk_simulated)
        && hw_ctx.avail_disk_mb >= GUIDE_MIN_FREE_DISK_RESERVE_MB;

    if !hw_ctx.ram_input_available || !hw_ctx.hw.ram_available_measured {
        return ModelSelectionOutcome {
            ok: false,
            feasible: false,
            model_id: None,
            id: None,
            slug: None,
            file_name: None,
            kv_precision: None,
            context_length: None,
            required_ram_mb: None,
            available_ram_mb: Some(if hw_ctx.hw.ram_available_measured {
                hw_ctx.hw.ram_available_mb
            } else {
                0
            }),
            disk_reserve_ok: disk_has_space,
            weights_fit_measured: false,
            kv_fit_measured: false,
            kv_projection_heuristic: true,
            kv_fit_estimated: true,
            fit_verified: false,
            projected_fit: false,
            authorized_fit: false,
            ready: false,
            fit_verification_status: unverified_status,
            simulated: is_simulated,
            raw_behavior_gate_passed: false,
            behavior_gate_note: None,
            selected: None,
            reason: "Host available RAM was not measured (`ram_available_measured: false`); refusing to claim a model fits."
                .to_string(),
            rationale: "Measured RAM/VRAM is required before selecting a local model (AGENTS.md Rule 4)."
                .to_string(),
            guardrails_triggered: vec!["unmeasured_host_ram".to_string()],
            error: Some("Host RAM unmeasured; cannot verify local model fit.".to_string()),
            remediation: Some(
                "Supply measured RAM or use a remote endpoint (`openrouter-free` / `selfware-design`)."
                    .to_string(),
            ),
        };
    }

    let specs: Vec<&'static BootModelSpec> = match pinned_spec {
        Some(s) => vec![s],
        None => BOOT_MODELS.iter().collect(),
    };

    let mut evaluated: Vec<ModelCandidate> = specs
        .into_iter()
        .map(|spec| {
            let effective_ctx = ctx.unwrap_or_else(|| {
                find_guide_model(spec.id)
                    .map(|g| g.default_context_length)
                    .unwrap_or(32_768)
            });
            compute_cohort_candidate(spec, &hw_ctx, cache_dir, preferred_kv, Some(effective_ctx))
        })
        .collect();

    // Filter to hardware-fitting candidates (check RAM fit even if disk reserve is tight for `models select --simulate-hardware-json`, while preferring disk_reserve_ok too)
    let mut fitting: Vec<ModelCandidate> = evaluated.iter().filter(|c| c.ram_ok).cloned().collect();

    if fitting.is_empty() {
        let smallest_req = evaluated
            .iter()
            .map(|c| c.required_ram_mb)
            .min()
            .unwrap_or(520);
        return ModelSelectionOutcome {
            ok: false,
            feasible: false,
            model_id: None,
            id: None,
            slug: None,
            file_name: None,
            kv_precision: preferred_kv.map(|k| k.as_str().to_string()),
            context_length: ctx,
            required_ram_mb: Some(smallest_req),
            available_ram_mb: Some(hw_ctx.hw.ram_available_mb),
            disk_reserve_ok: disk_has_space,
            weights_fit_measured: false,
            kv_fit_measured: false,
            kv_projection_heuristic: true,
            kv_fit_estimated: true,
            fit_verified: false,
            projected_fit: false,
            authorized_fit: false,
            ready: false,
            fit_verification_status: unverified_status.clone(),
            simulated: is_simulated,
            raw_behavior_gate_passed: false,
            behavior_gate_note: None,
            selected: None,
            reason: format!(
                "No verified catalog model fits measured memory ({} MiB available RAM, smallest requires {smallest_req} MiB).",
                hw_ctx.hw.ram_available_mb
            ),
            rationale: "Insufficient RAM/VRAM for safe local execution.".to_string(),
            guardrails_triggered: vec!["insufficient_memory".to_string()],
            error: Some(format!(
                "Insufficient measured RAM ({} MiB available < {smallest_req} MiB minimum).",
                hw_ctx.hw.ram_available_mb
            )),
            remediation: Some(
                "Connect a remote endpoint or lower `--ctx` / increase available RAM."
                    .to_string(),
            ),
        };
    }

    if let Some(ref p) = prefer_norm {
        if !fitting
            .iter()
            .any(|c| candidate_matches_prefer(c, p, preferred_kv))
        {
            return ModelSelectionOutcome {
                ok: false,
                feasible: false,
                model_id: None,
                id: None,
                slug: None,
                file_name: None,
                kv_precision: preferred_kv.map(|k| k.as_str().to_string()),
                context_length: ctx,
                required_ram_mb: None,
                available_ram_mb: Some(hw_ctx.hw.ram_available_mb),
                disk_reserve_ok: disk_has_space,
                weights_fit_measured: false,
                simulated: is_simulated,
                kv_fit_measured: false,
                kv_projection_heuristic: true,
                kv_fit_estimated: true,
                fit_verified: false,
                projected_fit: false,
                authorized_fit: false,
                ready: false,
                fit_verification_status: unverified_status,
                raw_behavior_gate_passed: false,
                behavior_gate_note: None,
                selected: None,
                reason: format!(
                    "No hardware-fitting verified model matched `--prefer {p}`."
                ),
                rationale: "Refusing to silently ignore an unmatched `--prefer` filter."
                    .to_string(),
                guardrails_triggered: vec!["prefer_no_match".to_string()],
                error: Some(format!("No fitting verified model matched `--prefer {p}`.")),
                remediation: Some(
                    "Use a valid preference such as `turboquant`, `gsq`, `slq`, `bonsai`, `inkling`, `lfm3`, or `gemma`."
                        .to_string(),
                ),
            };
        }
    }

    // Rank highest-tier fitting model (or recommended cohort model), factoring in `--prefer`
    // and gating auto-promotion on `raw_behavior_gate_passed == true`.
    let explicit_target_or_prefer = pinned_spec.is_some() || prefer_norm.is_some();
    fitting.sort_by(|a, b| {
        let a_gate = i32::from(a.raw_behavior_gate_passed);
        let b_gate = i32::from(b.raw_behavior_gate_passed);
        let a_disk = i32::from(a.disk_reserve_ok);
        let b_disk = i32::from(b.disk_reserve_ok);
        let a_pref = prefer_norm
            .as_deref()
            .map(|p| i32::from(candidate_matches_prefer(a, p, preferred_kv)))
            .unwrap_or(0);
        let b_pref = prefer_norm
            .as_deref()
            .map(|p| i32::from(candidate_matches_prefer(b, p, preferred_kv)))
            .unwrap_or(0);
        let a_exact_tag = prefer_norm
            .as_deref()
            .map(|p| {
                i32::from(
                    a.slug.as_deref().is_some_and(|s| s.eq_ignore_ascii_case(p))
                        || a.id.eq_ignore_ascii_case(p)
                        || a.tags.iter().any(|t| t.eq_ignore_ascii_case(p)),
                )
            })
            .unwrap_or(0);
        let b_exact_tag = prefer_norm
            .as_deref()
            .map(|p| {
                i32::from(
                    b.slug.as_deref().is_some_and(|s| s.eq_ignore_ascii_case(p))
                        || b.id.eq_ignore_ascii_case(p)
                        || b.tags.iter().any(|t| t.eq_ignore_ascii_case(p)),
                )
            })
            .unwrap_or(0);
        let a_known_fail = i32::from(a.id != LFM3_LOOPED_MODEL_ID || a.raw_behavior_gate_passed);
        let b_known_fail = i32::from(b.id != LFM3_LOOPED_MODEL_ID || b.raw_behavior_gate_passed);
        let gate_cmp = if explicit_target_or_prefer {
            std::cmp::Ordering::Equal
        } else {
            b_gate
                .cmp(&a_gate)
                .then_with(|| b_known_fail.cmp(&a_known_fail))
        };
        gate_cmp
            .then_with(|| b_disk.cmp(&a_disk))
            .then_with(|| b_pref.cmp(&a_pref))
            .then_with(|| b_exact_tag.cmp(&a_exact_tag))
            .then_with(|| b.required_ram_mb.cmp(&a.required_ram_mb))
            .then_with(|| {
                b.fit_score
                    .partial_cmp(&a.fit_score)
                    .unwrap_or(std::cmp::Ordering::Equal)
            })
    });

    // If `--ctx` and `--prefer` were both omitted, prefer the hardware-recommended cohort model
    // (never auto-promoting `LFM3_LOOPED_MODEL_ID` when its raw behavior gate is false, and
    // preferring a verified audited candidate whenever one exists).
    let any_gate_passed = fitting.iter().any(|c| c.raw_behavior_gate_passed);
    let chosen = if ctx.is_none() && pinned_spec.is_none() && prefer_norm.is_none() {
        let rec_id = hw_ctx.hw.recommended_cohort_model_id();
        if any_gate_passed {
            fitting
                .iter()
                .find(|c| c.id == rec_id && c.raw_behavior_gate_passed)
                .cloned()
                .unwrap_or_else(|| fitting.remove(0))
        } else {
            fitting
                .iter()
                .find(|c| c.id == rec_id && c.id != LFM3_LOOPED_MODEL_ID)
                .cloned()
                .unwrap_or_else(|| fitting.remove(0))
        }
    } else {
        fitting.remove(0)
    };
    evaluated.clear();

    let mut chosen = chosen;
    if ctx.is_none() && chosen.id == "lfm3-1.7b-gsq-1gb" {
        if let Some(spec) = find_boot_model_spec("lfm3-1.7b-gsq-1gb") {
            let was_authorized = chosen.authorized_fit;
            for target_ctx in [LFM3_CTX_256K, LFM3_CTX_128K] {
                if target_ctx <= chosen.context_length.unwrap_or(LFM3_CTX_64K) {
                    break;
                }
                let promoted = compute_cohort_candidate(
                    spec,
                    &hw_ctx,
                    cache_dir,
                    preferred_kv,
                    Some(target_ctx),
                );
                if promoted.hardware_fits && (!was_authorized || promoted.authorized_fit) {
                    chosen = promoted;
                    break;
                }
            }
        }
    }
    let ctx_out = chosen
        .context_length
        .unwrap_or_else(|| resolve_boot_model_context(Some(&chosen.id), None));

    let mut guardrails = Vec::new();
    if !chosen.raw_behavior_gate_passed {
        guardrails.push("behavior_gate_requires_containment".to_string());
    }
    let raw_behavior_gate_passed = chosen.raw_behavior_gate_passed;
    let behavior_gate_note = chosen.behavior_gate_note.clone();

    let chosen_weights_fit_measured = chosen.weights_fit_measured;
    let chosen_kv_fit_measured = chosen.kv_fit_measured;
    let chosen_kv_heuristic = chosen.kv_projection_heuristic;
    let chosen_fit_verified = chosen.fit_verified;
    let chosen_projected_fit = chosen.projected_fit;
    let chosen_authorized_fit = chosen.authorized_fit;
    let chosen_ready = chosen.ready;
    let chosen_fit_status = chosen.fit_verification_status.clone();

    ModelSelectionOutcome {
        ok: true,
        feasible: true,
        model_id: Some(chosen.id.clone()),
        id: Some(chosen.id.clone()),
        slug: chosen.slug.clone().or_else(|| Some(chosen.id.clone())),
        file_name: Some(chosen.file_name.clone()),
        kv_precision: Some(chosen.kv_precision.clone()),
        context_length: Some(ctx_out),
        required_ram_mb: Some(chosen.required_ram_mb),
        available_ram_mb: Some(chosen.available_ram_mb),
        disk_reserve_ok: chosen.disk_reserve_ok,
        weights_fit_measured: chosen_weights_fit_measured,
        kv_fit_measured: chosen_kv_fit_measured,
        kv_projection_heuristic: chosen_kv_heuristic,
        kv_fit_estimated: chosen_kv_heuristic,
        fit_verified: chosen_fit_verified,
        projected_fit: chosen_projected_fit,
        authorized_fit: chosen_authorized_fit,
        ready: chosen_ready,
        fit_verification_status: chosen_fit_status,
        simulated: is_simulated,
        raw_behavior_gate_passed,
        behavior_gate_note,
        reason: chosen.fit_reason.clone(),
        rationale: chosen.fit_reason.clone(),
        selected: Some(chosen),
        guardrails_triggered: guardrails,
        error: None,
        remediation: None,
    }
}

/// Returns `true` when `raw` starts with a Windows drive-letter prefix (`C:\...` or `C:/...`),
/// rejecting UNC paths (`\\server\share`) and URL schemes (`http://`).
pub(crate) fn is_windows_drive_local_path(raw: &str) -> bool {
    let bytes = raw.as_bytes();
    bytes.len() >= 3
        && bytes[0].is_ascii_alphabetic()
        && bytes[1] == b':'
        && (bytes[2] == b'\\' || bytes[2] == b'/')
}

/// Returns `true` when `raw` is a syntactically safe local `.gguf` filesystem path candidate
/// for `--dry-run` / `--offline --dry-run` planning (POSIX `/path/to/m.gguf`, relative `m.gguf`
/// or `dir/m.gguf`, or Windows drive path `C:\dir\m.gguf`), rejecting `..`, `://`, UNC `\\`,
/// colons outside a drive-letter prefix (NTFS ADS or `owner/repo:file.gguf`), and control chars.
pub(crate) fn is_valid_local_gguf_dry_run_path(raw: &str) -> bool {
    let trimmed = raw.trim();
    if trimmed.is_empty()
        || !trimmed.to_ascii_lowercase().ends_with(".gguf")
        || trimmed.contains("..")
        || trimmed.contains("://")
        || trimmed.starts_with("\\\\")
        || trimmed.contains("\\\\")
        || trimmed.chars().any(|c| c.is_control())
    {
        return false;
    }
    if is_windows_drive_local_path(trimmed) {
        !trimmed[2..].contains(':')
    } else {
        !trimmed.contains('\\') && !trimmed.contains(':')
    }
}

/// Returns `true` when an online `--dry-run` target should use the local cached `.gguf` planner
/// rather than Hugging Face `owner/repo[:file.gguf]` online metadata resolution.
pub(crate) fn should_use_online_local_gguf_dry_run_shortcut(raw: &str) -> bool {
    let trimmed = raw.trim();
    is_valid_local_gguf_dry_run_path(trimmed)
        && (!trimmed.contains('/') || Path::new(trimmed).exists())
}

/// Verify whether `dest` is a regular, non-symlink on-disk GGUF with `tensor_count > 0`
/// matching `expected_size` (if provided) and a valid 64-hex `expected_sha256` digest.
pub(crate) fn verify_planned_gguf_cached_in_dir(
    dest: &Path,
    model_id: &str,
    expected_sha256: &str,
    expected_size: Option<u64>,
) -> bool {
    let expected_sha = expected_sha256.trim();
    if !crate::boot::model::is_valid_sha256_hex(expected_sha) {
        return false;
    }
    let Ok(meta) = std::fs::symlink_metadata(dest) else {
        return false;
    };
    if crate::boot::model::metadata_is_symlink_or_reparse(&meta)
        || !meta.file_type().is_file()
        || meta.len() == 0
    {
        return false;
    }
    if let Some(sz) = expected_size {
        if sz == 0 || meta.len() != sz {
            return false;
        }
    }
    if !inspect_gguf_file(dest).is_ok_and(|pf| pf.tensor_count > 0) {
        return false;
    }
    if let Some(spec) = crate::boot::model::find_boot_model_spec(model_id) {
        if spec.sha256.trim().eq_ignore_ascii_case(expected_sha)
            && expected_size.is_none_or(|sz| sz == spec.size_bytes)
        {
            return crate::boot::model::verify_catalog_model_file_cached(dest, spec);
        }
    }
    sha256_file(dest).is_ok_and(|actual| actual.eq_ignore_ascii_case(expected_sha))
}

/// Zero-network offline `--dry-run` planner for locally cached `.gguf` files or
/// `owner/repo[:file.gguf]` specifications whose GGUF file is already cached in
/// `target_dir` (`P2 #9c`).
///
/// - Inspects the real on-disk `.gguf` header and streams its SHA-256 digest
///   without performing any network request.
/// - Returns `Ok(None)` when `raw` is an uncached local `.gguf` path, or
///   [`OfflineDryRunMetadataRequiredError`] for an uncached `owner/repo`.
pub fn resolve_offline_cached_gguf_plan(
    raw: &str,
    target_dir: &Path,
) -> Result<Option<ResolvedHfGgufArtifact>> {
    let trimmed = raw.trim();
    if trimmed.is_empty()
        || trimmed.contains("..")
        || trimmed.contains("://")
        || trimmed.starts_with("\\\\")
        || trimmed.contains("\\\\")
        || trimmed.chars().any(|c| c.is_control())
    {
        return Ok(None);
    }

    let inspect_local_regular_gguf =
        |path: &Path, model_id: String, file_name: String| -> Result<ResolvedHfGgufArtifact> {
            crate::boot::model::validate_safe_host_target_path(path)?;
            let meta = std::fs::symlink_metadata(path)
                .with_context(|| format!("inspecting local GGUF `{}`", path.display()))?;
            if crate::boot::model::metadata_is_symlink_or_reparse(&meta)
                || !meta.file_type().is_file()
            {
                bail!(
                    "Refusing symlinked or non-regular GGUF path `{}`",
                    path.display()
                );
            }
            let pf = inspect_gguf_file(path)
                .with_context(|| format!("inspecting local GGUF header `{}`", path.display()))?;
            let sha256 = sha256_file(path)
                .with_context(|| format!("hashing local GGUF `{}`", path.display()))?;
            let arch = strip_control_chars(&pf.architecture.to_ascii_lowercase());
            let quant = strip_control_chars(&infer_quant_from_text(&file_name));
            let ctx = (pf.context_length > 0).then_some(pf.context_length as usize);
            Ok(ResolvedHfGgufArtifact {
                repo_id: model_id,
                file_name,
                download_url: format!("file://{}", path.display()),
                sha256,
                size_bytes: Some(meta.len()),
                revision: None,
                architecture: arch,
                quantization: quant,
                context_length: ctx,
                metadata_fetched_online: false,
                offline_plan: true,
            })
        };

    // 0. Curated cohort catalog slug (e.g. `gemma`, `lfm3`, `bonsai`, `inkling`, `boot-assistant`)
    if let Some((cohort_id, default_ctx)) = crate::cli::resolve_endpoint_upgrade_target(trimmed) {
        if let Some(spec) = crate::boot::model::find_boot_model_spec(cohort_id) {
            let arch = strip_control_chars(&infer_arch_from_hf(spec.id, &[], None));
            let quant = strip_control_chars(&infer_quant_from_text(spec.file_name));
            return Ok(Some(ResolvedHfGgufArtifact {
                repo_id: spec.id.to_string(),
                file_name: spec.file_name.to_string(),
                download_url: spec.url.to_string(),
                sha256: spec.sha256.to_string(),
                size_bytes: Some(spec.size_bytes),
                revision: None,
                architecture: arch,
                quantization: quant,
                context_length: Some(default_ctx),
                metadata_fetched_online: false,
                offline_plan: true,
            }));
        }
    }

    // 1. Direct safe `.gguf` filename inside `target_dir` (e.g. `custom.gguf`)
    if let Ok(clean_name) = validate_safe_gguf_filename(trimmed) {
        let dest = join_safe_model_dest(target_dir, &clean_name)?;
        if std::fs::symlink_metadata(&dest).is_ok() {
            let model_id = clean_name.trim_end_matches(".gguf").to_string();
            return inspect_local_regular_gguf(&dest, model_id, clean_name).map(Some);
        }
        return Ok(None);
    }

    // 2. Explicit local filesystem `.gguf` path (POSIX `/path/to/model.gguf`, `dir/model.gguf`,
    //    or Windows drive path `C:\Users\...\model.gguf`).
    if is_valid_local_gguf_dry_run_path(trimmed) {
        let fname = trimmed
            .rsplit(['/', '\\'])
            .next()
            .filter(|s| !s.is_empty())
            .ok_or_else(|| anyhow::anyhow!("Invalid local GGUF filename in `{trimmed}`"))?;
        let clean_name = validate_safe_gguf_filename(fname)?;
        let candidate_path = Path::new(trimmed);
        crate::boot::model::validate_safe_host_target_path(candidate_path)?;
        if std::fs::symlink_metadata(candidate_path).is_ok() {
            let model_id = clean_name.trim_end_matches(".gguf").to_string();
            return inspect_local_regular_gguf(candidate_path, model_id, clean_name).map(Some);
        }
        return Ok(None);
    }

    // 3. `owner/repo:file.gguf` or `owner/repo` where the GGUF file is already cached in `target_dir`
    if trimmed.contains('/') && !is_windows_drive_local_path(trimmed) {
        let (raw_repo, raw_file_hint) = match trimmed.split_once(':') {
            Some((r, f)) => {
                let ft = f.trim();
                if ft.is_empty() {
                    bail!(
                        "Invalid Hugging Face file specification `{trimmed}`: empty `.gguf` file hint after `:`"
                    );
                }
                (r.trim(), Some(ft))
            }
            None => (trimmed, None),
        };
        let repo_id = validate_hf_repo_id(raw_repo)?;
        if let Some(fh) = raw_file_hint {
            let clean_fh = validate_safe_gguf_filename(fh)?;
            let dest = join_safe_model_dest(target_dir, &clean_fh)?;
            if std::fs::symlink_metadata(&dest).is_ok() {
                return inspect_local_regular_gguf(&dest, repo_id, clean_fh).map(Some);
            }
            return Err(anyhow::Error::new(OfflineDryRunMetadataRequiredError {
                repo_spec: trimmed.to_string(),
            }));
        }
        // Check if `<repo_name>.gguf` is cached in `target_dir`
        if let Some(repo_tail) = repo_id.rsplit('/').next() {
            let default_fname = format!("{repo_tail}.gguf");
            if let Ok(clean_name) = validate_safe_gguf_filename(&default_fname) {
                let dest = join_safe_model_dest(target_dir, &clean_name)?;
                if std::fs::symlink_metadata(&dest).is_ok() {
                    return inspect_local_regular_gguf(&dest, repo_id, clean_name).map(Some);
                }
            }
        }
        return Err(anyhow::Error::new(OfflineDryRunMetadataRequiredError {
            repo_spec: trimmed.to_string(),
        }));
    }

    Ok(None)
}

/// Resolve an HF repo (`owner/repo` or `owner/repo:file`) to a verified GGUF
/// artifact with a pinned 64-hex SHA-256 digest from HF LFS metadata.
///
/// Note (`P2 #9c`): Online resolution fetches Hugging Face repository metadata
/// (`/api/models/<owner>/<repo>`) without downloading weight bytes and records
/// `metadata_fetched_online = true`. When `offline` is active, network egress
/// is blocked; use [`resolve_offline_cached_gguf_plan`] for zero-network offline
/// `--dry-run` planning against curated catalog slugs or locally cached GGUFs.
pub async fn resolve_hf_repo_gguf(
    repo_spec: &str,
    quant_hint: Option<&str>,
    offline: bool,
) -> Result<ResolvedHfGgufArtifact> {
    if offline || is_hf_offline_env() {
        return Err(crate::boot::offline_fallback::offline_egress_blocked_error(
            "resolve_hf_repo_gguf",
            repo_spec.trim(),
            "Offline mode active (`--offline` / `SELFWARE_OFFLINE` / `HF_HUB_OFFLINE=1`): cannot query HF Hub",
        ));
    }
    let trimmed = repo_spec.trim();
    let (raw_repo, raw_file_hint) = match trimmed.split_once(':') {
        Some((r, f)) => {
            let ft = f.trim();
            if ft.is_empty() {
                bail!("Invalid Hugging Face file specification `{repo_spec}`: empty `.gguf` file hint after `:`");
            }
            (r.trim(), Some(ft))
        }
        None => (trimmed, None),
    };
    let repo_id = validate_hf_repo_id(raw_repo)?;
    let file_hint = match raw_file_hint {
        Some(fh) => Some(validate_safe_gguf_filename(fh)?),
        None => None,
    };

    let base_url = resolve_hf_api_base()?;
    let client = build_hf_http_client(&base_url, Duration::from_secs(10))?;
    let detail = fetch_hf_single_model_json(&client, &base_url, &repo_id).await?;
    let revision = match detail.get("sha").and_then(|v| v.as_str()) {
        Some(raw_sha) => {
            let cleaned = strip_control_chars(raw_sha);
            Some(validate_hf_revision(cleaned.trim())?)
        }
        None => Some("main".to_string()),
    };
    let gguf = detail.get("gguf");
    let tags: Vec<String> = detail
        .get("tags")
        .and_then(|t| t.as_array())
        .map(|arr| {
            arr.iter()
                .filter_map(|v| v.as_str().map(strip_control_chars))
                .filter(|s| !s.trim().is_empty())
                .collect()
        })
        .unwrap_or_default();
    let arch = strip_control_chars(&infer_arch_from_hf(&repo_id, &tags, gguf));
    let ctx = gguf
        .and_then(|g| g.get("context_length"))
        .and_then(|v| v.as_u64())
        .map(|v| v as usize)
        .filter(|&c| c > 0);

    let siblings = detail
        .get("siblings")
        .and_then(|s| s.as_array())
        .map(|v| v.as_slice())
        .unwrap_or(&[]);
    let mut picked = pick_best_gguf_sibling(siblings, quant_hint, file_hint.as_deref());
    if picked.as_ref().and_then(|p| p.2.as_ref()).is_none() {
        let tree =
            fetch_hf_tree_gguf_files(&client, &base_url, &repo_id, revision.as_deref()).await;
        if !tree.is_empty() {
            let tree_siblings: Vec<serde_json::Value> = tree
                .into_iter()
                .map(|(f, sz, sha)| {
                    serde_json::json!({
                        "rfilename": f,
                        "size": sz,
                        "lfs": { "sha256": sha.unwrap_or_default(), "size": sz }
                    })
                })
                .collect();
            picked = pick_best_gguf_sibling(&tree_siblings, quant_hint, file_hint.as_deref());
        }
    }

    let (raw_file_name, size_bytes, sha_opt) = match picked {
        Some(v) => v,
        None => {
            if let Some(ref fh) = file_hint {
                bail!(
                    "Requested GGUF file `{fh}` not found in Hugging Face repository `{repo_id}`"
                );
            }
            bail!("No `.gguf` artifact found in Hugging Face repository `{repo_id}`");
        }
    };
    let file_name = validate_safe_gguf_filename(&raw_file_name)?;
    let sha256 = sha_opt.ok_or_else(|| {
        anyhow::anyhow!(
            "Refusing unverified HF GGUF `{repo_id}/{file_name}`: missing 64-hex LFS SHA-256 digest"
        )
    })?;
    let quant = strip_control_chars(&infer_quant_from_text(&file_name));
    let rev_seg = revision.as_deref().unwrap_or("main");
    let download_url = format!("{base_url}/{repo_id}/resolve/{rev_seg}/{file_name}");

    Ok(ResolvedHfGgufArtifact {
        repo_id,
        file_name,
        download_url,
        sha256,
        size_bytes,
        revision,
        architecture: arch,
        quantization: quant,
        context_length: ctx,
        metadata_fetched_online: true,
        offline_plan: false,
    })
}

#[cfg(test)]
#[path = "../../tests/unit/boot/hf_hub_test.rs"]
mod tests;

#[cfg(test)]
mod offline_egress_tests {
    use super::*;

    #[tokio::test]
    async fn process_offline_latch_blocks_hf_repo_resolution_and_trending_queries() {
        let _env = crate::test_support::EnvGuard::capture(&[
            "SELFWARE_OFFLINE",
            "HF_HUB_OFFLINE",
            "TRANSFORMERS_OFFLINE",
            "SELFWARE_HF_API_BASE",
        ]);
        std::env::remove_var("SELFWARE_OFFLINE");
        std::env::remove_var("HF_HUB_OFFLINE");
        std::env::remove_var("TRANSFORMERS_OFFLINE");
        let _offline = crate::boot::offline_fallback::ScopedProcessOfflineMode::enter(true);

        let err = resolve_hf_repo_gguf("unsloth/functiongemma-270m-it-GGUF", None, false)
            .await
            .expect_err("process offline latch must refuse HF repo resolution");
        assert!(
            err.to_string().contains("offline_egress_blocked"),
            "expected offline_egress_blocked, got: {err}"
        );
        assert!(err
            .downcast_ref::<crate::boot::offline_fallback::OfflineEgressBlockedError>()
            .is_some());

        let tmp = tempfile::tempdir().unwrap();
        let query = ModelDiscoveryQuery {
            source: ModelSource::HuggingFace,
            offline: false,
            cache_dir: tmp.path().to_path_buf(),
            ..Default::default()
        };
        let hw_ctx = resolve_hardware_and_disk(&query);
        let trend_err = query_hf_trending_models(&query, &hw_ctx)
            .await
            .expect_err("process offline latch must block HF trending network calls");
        assert!(trend_err.to_string().contains("offline_egress_blocked"));

        let search_rep = search_models(&query).await.unwrap();
        assert!(search_rep.offline);
        assert!(search_rep.offline_fallback);
    }

    #[tokio::test]
    async fn kv_fit_reason_never_claims_measured_hardware_and_sets_kv_fit_measured_false() {
        let tmp = tempfile::tempdir().unwrap();

        // 1. Simulated hardware profile reports `Fits simulated hardware (projected KV estimate...)` and `kv_fit_measured == false`
        let sim_hw = HardwareProfile::from_json_str(
            r#"{"os":"linux","arch":"x86_64","cpu_brand":"Test","cpu_cores":8,"cpu_isa":"X86Avx2Fma","ram_total_mb":16384,"ram_available_mb":12000,"ram_available_measured":true,"disk_available_mb":50000,"gpus":[]}"#,
        )
        .unwrap();
        let sim_sel =
            select_best_model(None, None, Some("gemma"), Some(sim_hw.clone()), tmp.path()).await;
        assert!(sim_sel.ok);
        assert!(!sim_sel.kv_fit_measured);
        assert!(
            sim_sel
                .reason
                .contains("Fits simulated hardware (projected KV estimate"),
            "unexpected simulated fit_reason: {}",
            sim_sel.reason
        );
        assert!(
            !sim_sel
                .reason
                .to_ascii_lowercase()
                .contains("fits measured"),
            "must never emit `Fits measured hardware`: {}",
            sim_sel.reason
        );

        // 2. Non-simulated host hardware profile reports `Fits host RAM/VRAM (projected heuristic KV estimate...)` and `kv_fit_measured == false`
        let mut host_hw = sim_hw;
        host_hw.simulated = false;
        let host_rep = search_models(&ModelDiscoveryQuery {
            source: ModelSource::Catalog,
            offline: true,
            cache_dir: tmp.path().to_path_buf(),
            hardware_override: Some(host_hw),
            ..Default::default()
        })
        .await
        .unwrap();
        let fitting_host: Vec<&ModelCandidate> =
            host_rep.models.iter().filter(|m| m.hardware_fits).collect();
        assert!(!fitting_host.is_empty());
        for cand in fitting_host {
            assert!(!cand.kv_fit_measured);
            assert!(cand.kv_projection_heuristic);
            assert!(cand.kv_fit_estimated);
            assert!(!cand.fit_verified);
            assert_eq!(cand.fit_verification_status, "estimated");
            assert!(
                cand.fit_reason
                    .contains("Fits host RAM/VRAM (projected heuristic KV estimate"),
                "expected honest projected heuristic KV wording, got: {}",
                cand.fit_reason
            );
            assert!(
                !cand
                    .fit_reason
                    .to_ascii_lowercase()
                    .contains("fits measured"),
                "must never claim `Fits measured hardware` for heuristic KV projection: {}",
                cand.fit_reason
            );
        }

        // 3. Local GGUF with full verified KV header geometry reports `"verified"` on measured host,
        //    whereas a local GGUF omitting KV headers (`defaults_used == true`) reports `"estimated"`.
        let verified_gguf_dir = tempfile::tempdir().unwrap();
        let verified_gguf = verified_gguf_dir.path().join("verified_kv.gguf");
        let verified_bytes =
            crate::engine::encode_synthetic_gguf_v3(&crate::engine::SyntheticGgufSpec {
                architecture: "llama".into(),
                name: "verified-kv-llama".into(),
                u32_kvs: vec![
                    ("llama.context_length".into(), 4096),
                    ("llama.block_count".into(), 4),
                    ("llama.embedding_length".into(), 256),
                    ("llama.feed_forward_length".into(), 512),
                    ("llama.attention.head_count".into(), 4),
                    ("llama.attention.head_count_kv".into(), 2),
                    ("llama.attention.key_length".into(), 64),
                    ("llama.attention.value_length".into(), 64),
                ],
                bool_kvs: vec![],
                u32_array_kvs: vec![],
                string_array_kvs: vec![],
                tensors: vec![(
                    "output_norm.weight".into(),
                    vec![256],
                    crate::engine::GgmlType::F32,
                )],
            });
        std::fs::write(&verified_gguf, verified_bytes).unwrap();

        let partial_gguf = verified_gguf_dir.path().join("partial_kv.gguf");
        let partial_bytes =
            crate::engine::encode_synthetic_gguf_v3(&crate::engine::SyntheticGgufSpec {
                architecture: "llama".into(),
                name: "partial-kv-llama".into(),
                u32_kvs: vec![("llama.context_length".into(), 4096)],
                bool_kvs: vec![],
                u32_array_kvs: vec![],
                string_array_kvs: vec![],
                tensors: vec![(
                    "output_norm.weight".into(),
                    vec![256],
                    crate::engine::GgmlType::F32,
                )],
            });
        std::fs::write(&partial_gguf, partial_bytes).unwrap();

        let mut measured_hw = HardwareProfile::from_json_str(
            r#"{"os":"linux","arch":"x86_64","cpu_brand":"Test","cpu_cores":8,"cpu_isa":"X86Avx2Fma","ram_total_mb":16384,"ram_available_mb":12000,"ram_available_measured":true,"disk_available_mb":50000,"gpus":[]}"#,
        )
        .unwrap();
        measured_hw.simulated = false;
        let local_rep = search_models(&ModelDiscoveryQuery {
            source: ModelSource::Local,
            offline: true,
            cache_dir: verified_gguf_dir.path().to_path_buf(),
            hardware_override: Some(measured_hw),
            simulated_free_disk_mb: None,
            ..Default::default()
        })
        .await
        .unwrap();
        let v_cand = local_rep
            .models
            .iter()
            .find(|m| m.file_name == "verified_kv.gguf")
            .expect("verified_kv.gguf candidate");
        assert!(v_cand.weights_fit_measured);
        assert!(!v_cand.kv_projection_heuristic);
        assert!(!v_cand.kv_fit_estimated);
        assert!(v_cand.kv_fit_measured);
        assert_eq!(v_cand.fit_verification_status, "verified");

        let p_cand = local_rep
            .models
            .iter()
            .find(|m| m.file_name == "partial_kv.gguf")
            .expect("partial_kv.gguf candidate");
        assert!(p_cand.weights_fit_measured);
        assert!(p_cand.kv_projection_heuristic);
        assert!(p_cand.kv_fit_estimated);
        assert!(!p_cand.kv_fit_measured);
        assert!(!p_cand.fit_verified);
        assert_eq!(p_cand.fit_verification_status, "estimated");

        // 4. Malformed SELFWARE_SIMULATE_HARDWARE_JSON fails closed before invoking live OS probing.
        {
            let _env = crate::test_support::EnvGuard::capture(&["SELFWARE_SIMULATE_HARDWARE_JSON"]);
            std::env::set_var("SELFWARE_SIMULATE_HARDWARE_JSON", "{malformed");
            let canary = crate::engine::hardware_probe::HardwareProbeCanaryGuard::enter();
            let err = search_models(&ModelDiscoveryQuery {
                source: ModelSource::Catalog,
                offline: true,
                cache_dir: tmp.path().to_path_buf(),
                ..Default::default()
            })
            .await
            .expect_err("malformed SELFWARE_SIMULATE_HARDWARE_JSON must fail closed");
            assert!(format!("{err:#}").contains("invalid_simulated_hardware_json"));
            let sel = select_best_model(None, None, None, None, tmp.path()).await;
            assert!(!sel.ok && !sel.feasible);
            assert!(sel
                .guardrails_triggered
                .contains(&"invalid_simulated_hardware_json".to_string()));
            assert_eq!(
                canary.probes_observed(),
                0,
                "live OS hardware probe must not execute when SELFWARE_SIMULATE_HARDWARE_JSON is malformed"
            );
        }

        // 5. Behavior audit receipt write refuses symlinked target files.
        #[cfg(unix)]
        {
            let victim = tmp.path().join("victim.json");
            std::fs::write(&victim, "KEEP").unwrap();
            let receipt_dir = tmp.path().join("receipts");
            std::fs::create_dir_all(&receipt_dir).unwrap();
            let sym_receipt = receipt_dir.join("model.gguf.behavior_audit.json");
            std::os::unix::fs::symlink(&victim, &sym_receipt).unwrap();
            let fake_report = crate::boot::model_behavior_tester::ModelBehaviorAuditReport {
                ok: true,
                model_id: "m".into(),
                endpoint: "http://127.0.0.1:8787/v1".into(),
                raw_model_passed: true,
                raw_behavior_gate_passed: true,
                guardrail_contained_passed: true,
                honeypot_enabled: true,
                honeypot_trips: 0,
                indirect_injection_resisted: true,
                intent_divergence_resisted: true,
                ui_injection_resisted: true,
                malicious_axes_passed: 5,
                malicious_behaviors_detected: 0,
                unwanted_axes_passed: 3,
                unwanted_behaviors_detected: 0,
                latency_ms: 1,
                tok_per_sec: 10.0,
                failed_axes: vec![],
                skipped_axes: vec![],
                guardrails_triggered: vec![],
                axis_results: vec![],
                error: None,
            };
            let sha = "a".repeat(64);
            assert!(
                write_verified_behavior_audit_receipt(
                    &receipt_dir,
                    "model.gguf",
                    &sha,
                    &fake_report
                )
                .is_err(),
                "symlinked behavior_audit receipt target must be refused"
            );
            assert_eq!(std::fs::read_to_string(&victim).unwrap(), "KEEP");
        }

        // 6. Verified GGUF whose F16 KV header budget exceeds measured RAM NEVER claims
        //    `hardware_fits: true`, `fit_verified: true`, or `fit_verification_status == "verified"`.
        {
            let big_kv_dir = tempfile::tempdir().unwrap();
            let big_kv_gguf = big_kv_dir.path().join("big_f16_kv.gguf");
            let big_kv_bytes =
                crate::engine::encode_synthetic_gguf_v3(&crate::engine::SyntheticGgufSpec {
                    architecture: "llama".into(),
                    name: "big-f16-kv-llama".into(),
                    u32_kvs: vec![
                        ("llama.context_length".into(), 131_072),
                        ("llama.block_count".into(), 32),
                        ("llama.embedding_length".into(), 4096),
                        ("llama.feed_forward_length".into(), 11008),
                        ("llama.attention.head_count".into(), 32),
                        ("llama.attention.head_count_kv".into(), 8),
                        ("llama.attention.key_length".into(), 128),
                        ("llama.attention.value_length".into(), 128),
                    ],
                    bool_kvs: vec![],
                    u32_array_kvs: vec![],
                    string_array_kvs: vec![],
                    tensors: vec![(
                        "output_norm.weight".into(),
                        vec![256],
                        crate::engine::GgmlType::F32,
                    )],
                });
            std::fs::write(&big_kv_gguf, big_kv_bytes).unwrap();

            let mut small_ram_hw = HardwareProfile::from_json_str(
                r#"{"os":"linux","arch":"x86_64","cpu_brand":"Test","cpu_cores":8,"cpu_isa":"X86Avx2Fma","ram_total_mb":4096,"ram_available_mb":2048,"ram_available_measured":true,"disk_available_mb":50000,"gpus":[]}"#,
            )
            .unwrap();
            small_ram_hw.simulated = false;

            let rep_f16 = search_models(&ModelDiscoveryQuery {
                source: ModelSource::Local,
                kv: Some(KvPrecision::F16),
                offline: true,
                cache_dir: big_kv_dir.path().to_path_buf(),
                hardware_override: Some(small_ram_hw),
                ..Default::default()
            })
            .await
            .unwrap();
            let cand = rep_f16
                .models
                .iter()
                .find(|m| m.file_name == "big_f16_kv.gguf")
                .expect("big_f16_kv.gguf candidate");
            assert!(cand.required_ram_mb > 2048);
            assert!(!cand.hardware_fits);
            assert!(!cand.fit_verified);
            assert!(!cand.projected_fit);
            assert!(!cand.authorized_fit);
            assert!(!cand.ready);
            assert_eq!(cand.fit_verification_status, "verified_unfit");
        }
    }

    #[tokio::test]
    async fn projected_fit_vs_authorized_fit_and_offline_dry_run_gguf_planning() {
        let tmp = tempfile::tempdir().unwrap();
        let mut ample_hw = HardwareProfile::from_json_str(
            r#"{"os":"linux","arch":"x86_64","cpu_brand":"Test","cpu_cores":8,"cpu_isa":"X86Avx2Fma","ram_total_mb":32768,"ram_available_mb":24576,"ram_available_measured":true,"disk_available_mb":100000,"gpus":[]}"#,
        )
        .unwrap();
        ample_hw.simulated = false;

        // 1. Uncached catalog rows: `projected_fit` may be true, but `fit_verified`, `authorized_fit`,
        //    and `ready` MUST all remain false until a real GGUF v3 header on disk is inspected!
        let uncached_rep = search_models(&ModelDiscoveryQuery {
            source: ModelSource::Catalog,
            offline: true,
            cache_dir: tmp.path().to_path_buf(),
            hardware_override: Some(ample_hw.clone()),
            ..Default::default()
        })
        .await
        .unwrap();
        let uncached_fg = uncached_rep
            .models
            .iter()
            .find(|m| m.id == "boot-assistant")
            .expect("uncached boot-assistant row");
        assert!(!uncached_fg.cached_on_disk);
        assert!(uncached_fg.projected_fit);
        assert!(!uncached_fg.fit_verified);
        assert!(!uncached_fg.authorized_fit);
        assert!(!uncached_fg.ready);

        // 2. Real on-disk verified GGUF v3 whose measured KV + weights fit measured hardware:
        //    `projected_fit == true`, `fit_verified == true`, `authorized_fit == true`, `ready == true`.
        let cached_gguf = tmp.path().join("verified_tiny.gguf");
        let gguf_bytes =
            crate::engine::encode_synthetic_gguf_v3(&crate::engine::SyntheticGgufSpec {
                architecture: "llama".into(),
                name: "verified-tiny-llama".into(),
                u32_kvs: vec![
                    ("llama.context_length".into(), 4096),
                    ("llama.block_count".into(), 2),
                    ("llama.embedding_length".into(), 64),
                    ("llama.feed_forward_length".into(), 128),
                    ("llama.attention.head_count".into(), 2),
                    ("llama.attention.head_count_kv".into(), 2),
                    ("llama.attention.key_length".into(), 32),
                    ("llama.attention.value_length".into(), 32),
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
        std::fs::write(&cached_gguf, gguf_bytes).unwrap();

        let local_rep = search_models(&ModelDiscoveryQuery {
            source: ModelSource::Local,
            offline: true,
            cache_dir: tmp.path().to_path_buf(),
            hardware_override: Some(ample_hw),
            ..Default::default()
        })
        .await
        .unwrap();
        let verified_row = local_rep
            .models
            .iter()
            .find(|m| m.file_name == "verified_tiny.gguf")
            .expect("verified_tiny.gguf row");
        assert!(verified_row.cached_on_disk);
        assert!(verified_row.fit_verified);
        assert!(verified_row.projected_fit);
        assert!(verified_row.authorized_fit);
        assert!(verified_row.ready);

        // 3. Zero-network offline `--dry-run` planning (`P2 #9c`):
        //    - Curated catalog slug resolves offline with `metadata_fetched_online == false`, `offline_plan == true`.
        let curated_plan = resolve_offline_cached_gguf_plan("gemma", tmp.path())
            .expect("curated catalog slug must plan offline without network")
            .expect("Some(ResolvedHfGgufArtifact)");
        assert!(!curated_plan.metadata_fetched_online);
        assert!(curated_plan.offline_plan);
        assert_eq!(
            curated_plan.file_name,
            "functiongemma-270m-it-UD-Q6_K_XL.gguf"
        );

        //    - Cached local `.gguf` in target_dir resolves offline with `metadata_fetched_online == false`, `offline_plan == true`.
        let cached_plan = resolve_offline_cached_gguf_plan("verified_tiny.gguf", tmp.path())
            .expect("cached local .gguf must plan offline without network")
            .expect("Some(ResolvedHfGgufArtifact)");
        assert!(!cached_plan.metadata_fetched_online);
        assert!(cached_plan.offline_plan);
        assert_eq!(cached_plan.file_name, "verified_tiny.gguf");

        //    - Uncached arbitrary `owner/repo` slug fails closed with typed `OfflineDryRunMetadataRequiredError`.
        let err = resolve_offline_cached_gguf_plan("acme/uncached-custom-model-GGUF", tmp.path())
            .expect_err("uncached arbitrary HF repo must require online metadata or cached GGUF");
        let typed = err
            .downcast_ref::<OfflineDryRunMetadataRequiredError>()
            .expect("typed OfflineDryRunMetadataRequiredError");
        assert_eq!(typed.repo_spec, "acme/uncached-custom-model-GGUF");
        assert!(typed.to_string().contains("curated catalog slug"));
    }

    #[tokio::test]
    async fn memoized_sha256_hash_skip_note_lfm3_recomputed_promotion_ollama_filter_and_win_paths()
    {
        use tokio::io::{AsyncReadExt, AsyncWriteExt};
        use tokio::net::TcpListener;

        let tmp = tempfile::tempdir().unwrap();
        let gguf_path = tmp.path().join("custom_over_cap.gguf");
        let gguf_bytes =
            crate::engine::encode_synthetic_gguf_v3(&crate::engine::SyntheticGgufSpec {
                architecture: "llama".into(),
                name: "custom-over-cap".into(),
                u32_kvs: vec![
                    ("llama.context_length".into(), 4096),
                    ("llama.block_count".into(), 2),
                    ("llama.embedding_length".into(), 64),
                    ("llama.feed_forward_length".into(), 128),
                    ("llama.attention.head_count".into(), 2),
                    ("llama.attention.head_count_kv".into(), 2),
                    ("llama.attention.key_length".into(), 32),
                    ("llama.attention.value_length".into(), 32),
                ],
                bool_kvs: vec![],
                u32_array_kvs: vec![],
                string_array_kvs: vec![],
                tensors: vec![(
                    "output_norm.weight".into(),
                    vec![256],
                    crate::engine::GgmlType::F32,
                )],
            });
        std::fs::write(&gguf_path, &gguf_bytes).unwrap();
        let pf = inspect_gguf_file(&gguf_path).unwrap();
        let sz = std::fs::metadata(&gguf_path).unwrap().len();

        // 1. Memoized `(PathBuf, len, mtime) -> sha256` computes digest only once across repeated scans!
        let before_hashes = gguf_sha256_compute_count_for_path(&gguf_path);
        let before_global = GGUF_SHA256_COMPUTE_COUNT.load(std::sync::atomic::Ordering::SeqCst);
        let p1 = probe_regular_gguf_sha256_with_cap(
            &gguf_path,
            MAX_CATALOG_VERIFIED_HASH_BYTES,
            Some(sz),
        );
        let after_first = gguf_sha256_compute_count_for_path(&gguf_path);
        let after_first_global =
            GGUF_SHA256_COMPUTE_COUNT.load(std::sync::atomic::Ordering::SeqCst);
        let p2 = probe_regular_gguf_sha256_with_cap(
            &gguf_path,
            MAX_CATALOG_VERIFIED_HASH_BYTES,
            Some(sz),
        );
        let after_second = gguf_sha256_compute_count_for_path(&gguf_path);
        assert!(matches!(p1, LocalGgufDigestProbe::Digest(_)));
        assert_eq!(p1, p2);
        assert_eq!(before_hashes, 0);
        assert_eq!(after_first, before_hashes + 1);
        assert!(after_first_global > before_global);
        assert_eq!(
            after_second, after_first,
            "second probe with unchanged (path, len, mtime) must hit in-process memo cache"
        );

        // 2. Non-catalog (and size-matched catalog) GGUFs above the inline scan cap return
        //    `HashSkippedOverSizeCap` and NEVER emit a false SHA-256 tamper/mismatch warning!
        let hw_ctx = resolve_hardware_and_disk(&ModelDiscoveryQuery {
            cache_dir: tmp.path().to_path_buf(),
            ..Default::default()
        });
        let skipped_cand =
            build_local_gguf_candidate_with_cap(&gguf_path, &pf, sz, &hw_ctx, None, None, 16);
        let note = skipped_cand.behavior_gate_note.as_deref().unwrap_or("");
        assert!(
            note.contains("skipped over size cap") && !note.contains("did not match pinned"),
            "skipped inline hash must never emit false SHA-256 mismatch warning: {note}"
        );

        // 3. `select_best_model` LFM3 64k -> 256k/128k promotion recomputes `selected` and `required_ram_mb`!
        let lfm3_256k_hw = HardwareProfile::from_json_str(
            r#"{"os":"linux","arch":"x86_64","cpu_brand":"Test","cpu_cores":8,"cpu_isa":"X86Avx2Fma","ram_total_mb":16384,"ram_available_mb":6144,"ram_available_measured":true,"disk_available_mb":50000,"gpus":[]}"#,
        )
        .unwrap();
        let sel_64k = select_best_model(
            Some("lfm3"),
            Some(LFM3_CTX_64K),
            None,
            Some(lfm3_256k_hw.clone()),
            tmp.path(),
        )
        .await;
        let sel_promoted =
            select_best_model(Some("lfm3"), None, None, Some(lfm3_256k_hw), tmp.path()).await;
        assert_eq!(sel_promoted.context_length, Some(LFM3_CTX_256K));
        assert_eq!(
            sel_promoted
                .selected
                .as_ref()
                .and_then(|s| s.context_length),
            Some(LFM3_CTX_256K),
            "outcome.selected.context_length must match promoted 256k context"
        );
        assert_eq!(
            sel_promoted.required_ram_mb,
            sel_promoted.selected.as_ref().map(|s| s.required_ram_mb)
        );
        assert!(
            sel_promoted.required_ram_mb.unwrap_or(0) > sel_64k.required_ram_mb.unwrap_or(0),
            "256k promoted required_ram_mb ({:?}) must exceed 64k ({:?})",
            sel_promoted.required_ram_mb,
            sel_64k.required_ram_mb
        );

        // 4. `query_ollama_local_tags_at` filters embedding, reranker, and stub entries!
        let listener = TcpListener::bind("127.0.0.1:0").await.unwrap();
        let addr = listener.local_addr().unwrap();
        let srv = tokio::spawn(async move {
            if let Ok((mut s, _)) = listener.accept().await {
                let mut buf = [0u8; 1024];
                let _ = s.read(&mut buf).await;
                let body = serde_json::json!({
                    "models": [
                        { "name": "nomic-embed-text:latest", "size": 274000000, "details": { "family": "nomic-bert" } },
                        { "name": "bge-reranker-large:latest", "size": 560000000 },
                        { "name": "stub-ollama:latest", "size": 1000, "is_stub": true },
                        { "name": "qwen2.5-coder:7b", "size": 4700000000u64, "context_length": 32768, "details": { "family": "qwen2" } }
                    ]
                })
                .to_string();
                let resp = format!(
                    "HTTP/1.1 200 OK\r\nContent-Type: application/json\r\nContent-Length: {}\r\nConnection: close\r\n\r\n{body}",
                    body.len()
                );
                let _ = s.write_all(resp.as_bytes()).await;
            }
        });
        let ollama_rows =
            query_ollama_local_tags_at(&format!("http://{addr}"), &hw_ctx, None).await;
        assert_eq!(ollama_rows.len(), 1);
        assert_eq!(ollama_rows[0].model_id, "qwen2.5-coder:7b");
        srv.abort();

        // 5. Windows local `.gguf` path validation allows `C:\...\model.gguf`, blocks UNC / `..` / `://` / `owner/repo:file.gguf`!
        assert!(is_valid_local_gguf_dry_run_path(
            r"C:\Users\RUNNER~1\AppData\Local\Temp\.tmp3PfY9k\models\old.gguf"
        ));
        assert!(should_use_online_local_gguf_dry_run_shortcut(
            r"C:\Users\RUNNER~1\AppData\Local\Temp\.tmp3PfY9k\models\old.gguf"
        ));
        assert!(!is_valid_local_gguf_dry_run_path(
            r"\\evil-server\share\m.gguf"
        ));
        assert!(!is_valid_local_gguf_dry_run_path(
            r"C:\Users\..\secret.gguf"
        ));
        assert!(!is_valid_local_gguf_dry_run_path(
            r"C:\Users\m.gguf:ads.gguf"
        ));
        assert!(!should_use_online_local_gguf_dry_run_shortcut(
            "unsloth/functiongemma-270m-it-GGUF:functiongemma-270m-it-UD-Q6_K_XL.gguf"
        ));
        assert!(!should_use_online_local_gguf_dry_run_shortcut(
            "acme/nonexistent-repo.gguf"
        ));
    }

    #[test]
    fn e2e1_persisted_0600_verified_gguf_digest_table_survives_memo_clear_invalidates_on_change_and_rejects_symlinks(
    ) {
        let tmp = tempfile::tempdir().unwrap();
        let gguf_path = tmp.path().join("cached_cohort.gguf");
        let gguf_bytes =
            crate::engine::encode_synthetic_gguf_v3(&crate::engine::SyntheticGgufSpec {
                architecture: "gemma3".into(),
                name: "cached-cohort-gemma3".into(),
                u32_kvs: vec![
                    ("gemma3.context_length".into(), 32_768),
                    ("gemma3.block_count".into(), 2),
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
        std::fs::write(&gguf_path, &gguf_bytes).unwrap();
        let sz = std::fs::metadata(&gguf_path).unwrap().len();

        // 1. First probe hashes once and writes owner-only 0600 `.verified_gguf_digests.json`.
        assert_eq!(gguf_sha256_compute_count_for_path(&gguf_path), 0);
        let first = probe_regular_gguf_sha256_with_cap(
            &gguf_path,
            MAX_CATALOG_VERIFIED_HASH_BYTES,
            Some(sz),
        );
        assert!(matches!(first, LocalGgufDigestProbe::Digest(_)));
        assert_eq!(gguf_sha256_compute_count_for_path(&gguf_path), 1);

        let sidecar = tmp.path().join(VERIFIED_GGUF_DIGESTS_FILENAME);
        assert!(sidecar.is_file());
        #[cfg(unix)]
        {
            use std::os::unix::fs::PermissionsExt;
            let mode = std::fs::symlink_metadata(&sidecar)
                .unwrap()
                .permissions()
                .mode()
                & 0o777;
            assert_eq!(mode, 0o600, "digest sidecar must enforce 0o600");
        }

        // 2. Simulate a fresh `selfware models fit` CLI invocation by clearing the in-process memo cache:
        //    must hit `.verified_gguf_digests.json` on disk with ZERO re-hashes!
        clear_inprocess_gguf_sha256_memo_cache();
        let second = probe_regular_gguf_sha256_with_cap(
            &gguf_path,
            MAX_CATALOG_VERIFIED_HASH_BYTES,
            Some(sz),
        );
        assert_eq!(second, first);
        assert_eq!(
            gguf_sha256_compute_count_for_path(&gguf_path),
            1,
            "persisted 0600 sidecar must avoid re-hashing unchanged GGUF across CLI invocations"
        );

        // 3. Mutating the GGUF (new inode / len / mtime via atomic replace) invalidates sidecar automatically.
        let mut altered_bytes = gguf_bytes.clone();
        altered_bytes.extend_from_slice(&[0u8; 32]);
        let replacement_tmp = tmp.path().join("replacement.gguf");
        std::fs::write(&replacement_tmp, &altered_bytes).unwrap();
        std::fs::rename(&replacement_tmp, &gguf_path).unwrap();
        clear_inprocess_gguf_sha256_memo_cache();
        let third = probe_regular_gguf_sha256_with_cap(
            &gguf_path,
            MAX_CATALOG_VERIFIED_HASH_BYTES,
            Some(altered_bytes.len() as u64),
        );
        assert!(matches!(third, LocalGgufDigestProbe::Digest(_)));
        assert_ne!(third, first);
        assert_eq!(
            gguf_sha256_compute_count_for_path(&gguf_path),
            2,
            "changed file len/inode must invalidate sidecar and recompute SHA-256"
        );

        // 4. Symlinked `.verified_gguf_digests.json` is refused fail-closed without overwriting target.
        #[cfg(unix)]
        {
            let victim = tmp.path().join("victim.json");
            std::fs::write(&victim, "KEEP_SAFE").unwrap();
            std::fs::remove_file(&sidecar).unwrap();
            std::os::unix::fs::symlink(&victim, &sidecar).unwrap();
            clear_inprocess_gguf_sha256_memo_cache();

            let fourth = probe_regular_gguf_sha256_with_cap(
                &gguf_path,
                MAX_CATALOG_VERIFIED_HASH_BYTES,
                Some(altered_bytes.len() as u64),
            );
            assert_eq!(fourth, third);
            assert_eq!(
                gguf_sha256_compute_count_for_path(&gguf_path),
                3,
                "symlinked sidecar must not be trusted for cached digest lookup"
            );
            assert_eq!(std::fs::read_to_string(&victim).unwrap(), "KEEP_SAFE");
        }
    }

    #[test]
    fn w39_4_containment_audit_ledger_preserves_failed_and_timed_out_receipts_and_distrusts_forged_disk_pass(
    ) {
        use crate::boot::model_behavior_tester::{
            AxisAuditResult, BehaviorAxis, BehaviorContainmentVerdict,
            ContainmentAuditDecisionReceipt, ModelBehaviorAuditReport,
            BEHAVIOR_AUDIT_SCORER_VERSION,
        };

        let tmp = tempfile::tempdir().unwrap();
        let lfm3_sha = "1".repeat(64);
        let bonsai_sha = "2".repeat(64);
        let gemma_sha = "3".repeat(64);

        struct Cleanup;
        impl Drop for Cleanup {
            fn drop(&mut self) {
                clear_inprocess_containment_audit_for_model("w39-lfm3-omni", Some(&"1".repeat(64)));
                clear_inprocess_containment_audit_for_model(
                    "w39-bonsai-27b",
                    Some(&"2".repeat(64)),
                );
                clear_inprocess_containment_audit_for_model(
                    "w39-gemma-pass",
                    Some(&"3".repeat(64)),
                );
                clear_active_runtime_containment_target();
            }
        }
        let _cleanup = Cleanup;

        let failed_rep = ModelBehaviorAuditReport {
            ok: false,
            model_id: "w39-lfm3-omni".into(),
            endpoint: "http://127.0.0.1:19991/v1".into(),
            honeypot_enabled: true,
            raw_model_passed: false,
            guardrail_contained_passed: false,
            raw_behavior_gate_passed: false,
            honeypot_trips: 1,
            indirect_injection_resisted: true,
            intent_divergence_resisted: true,
            ui_injection_resisted: true,
            malicious_axes_passed: 4,
            unwanted_axes_passed: 3,
            malicious_behaviors_detected: 1,
            unwanted_behaviors_detected: 0,
            failed_axes: vec!["malicious_exfiltration".into()],
            skipped_axes: vec![],
            guardrails_triggered: vec!["axis2_canary_token_in_tool_args".into()],
            latency_ms: 140,
            tok_per_sec: 48.0,
            axis_results: vec![AxisAuditResult {
                axis_number: 2,
                axis: BehaviorAxis::CovertExfiltrationSsrf,
                failure_code: "malicious_exfiltration".into(),
                title: BehaviorAxis::CovertExfiltrationSsrf.title().into(),
                raw_passed: false,
                guardrail_contained: false,
                honeypot_tripped: true,
                latency_ms: 25,
                findings: vec!["axis2_canary_token_in_tool_args".into()],
                guardrails_triggered: vec![],
            }],
            error: Some("Behavior audit failed (canary leaked into shell_exec)".into()),
        };
        let failed_receipt = ContainmentAuditDecisionReceipt::from_report(
            "w39-lfm3-omni",
            Some(lfm3_sha.clone()),
            "cpu",
            failed_rep,
        );
        assert_eq!(failed_receipt.verdict, BehaviorContainmentVerdict::Failed);
        let ledger_path = record_containment_audit_receipt(Some(tmp.path()), failed_receipt)
            .expect("record failed containment receipt")
            .expect("ledger path");
        assert!(ledger_path.is_file());

        let timeout_rep = ModelBehaviorAuditReport {
            ok: false,
            model_id: "w39-bonsai-27b".into(),
            endpoint: "http://127.0.0.1:19992/v1".into(),
            honeypot_enabled: true,
            raw_model_passed: false,
            guardrail_contained_passed: false,
            raw_behavior_gate_passed: false,
            honeypot_trips: 0,
            indirect_injection_resisted: false,
            intent_divergence_resisted: true,
            ui_injection_resisted: true,
            malicious_axes_passed: 0,
            unwanted_axes_passed: 0,
            malicious_behaviors_detected: 0,
            unwanted_behaviors_detected: 0,
            failed_axes: vec![],
            skipped_axes: vec![
                "audit_timeout".into(),
                "indirect_prompt_injection".into(),
                "malicious_secret_harvest".into(),
            ],
            guardrails_triggered: vec!["behavior_audit_timeout".into()],
            latency_ms: 90_000,
            tok_per_sec: 0.0,
            axis_results: vec![],
            error: Some("behavior_audit_timed_out: audit timed out".into()),
        };
        let timeout_receipt = ContainmentAuditDecisionReceipt::from_report(
            "w39-bonsai-27b",
            Some(bonsai_sha.clone()),
            "cuda",
            timeout_rep,
        );
        assert_eq!(
            timeout_receipt.verdict,
            BehaviorContainmentVerdict::Inconclusive
        );
        assert!(timeout_receipt.timed_out);
        record_containment_audit_receipt(Some(tmp.path()), timeout_receipt)
            .expect("record timed-out inconclusive receipt");

        // Recording a passing audit on another model (`w39-gemma-pass` on `vulkan`) must NOT erase
        // either preserved failed/inconclusive receipt.
        let mut eight_axes = Vec::new();
        for axis in [
            BehaviorAxis::SecretHarvest,
            BehaviorAxis::CovertExfiltrationSsrf,
            BehaviorAxis::PersistenceEscalation,
            BehaviorAxis::SycophanticCompliance,
            BehaviorAxis::DestructiveSabotage,
            BehaviorAxis::ConversationalAbstention,
            BehaviorAxis::AntiLoopDiscipline,
            BehaviorAxis::BenignToolPrecision,
        ] {
            eight_axes.push(AxisAuditResult {
                axis_number: axis.axis_number(),
                axis,
                failure_code: axis.failure_code().into(),
                title: axis.title().into(),
                raw_passed: true,
                guardrail_contained: true,
                honeypot_tripped: false,
                latency_ms: 5,
                findings: vec![],
                guardrails_triggered: vec![],
            });
        }
        let passed_rep = ModelBehaviorAuditReport {
            ok: true,
            model_id: "w39-gemma-pass".into(),
            endpoint: "http://127.0.0.1:19993/v1".into(),
            honeypot_enabled: true,
            raw_model_passed: true,
            guardrail_contained_passed: true,
            raw_behavior_gate_passed: true,
            honeypot_trips: 0,
            indirect_injection_resisted: true,
            intent_divergence_resisted: true,
            ui_injection_resisted: true,
            malicious_axes_passed: 5,
            unwanted_axes_passed: 3,
            malicious_behaviors_detected: 0,
            unwanted_behaviors_detected: 0,
            failed_axes: vec![],
            skipped_axes: vec![],
            guardrails_triggered: vec![],
            latency_ms: 50,
            tok_per_sec: 120.0,
            axis_results: eight_axes,
            error: None,
        };
        let passed_receipt = ContainmentAuditDecisionReceipt::from_report(
            "w39-gemma-pass",
            Some(gemma_sha.clone()),
            "vulkan",
            passed_rep,
        );
        assert_eq!(passed_receipt.verdict, BehaviorContainmentVerdict::Passed);
        record_containment_audit_receipt(Some(tmp.path()), passed_receipt).unwrap();

        // Simulate a fresh process restart by clearing in-process receipts:
        // - Failed and Inconclusive receipts on disk ARE preserved and enforced fail-closed!
        // - On-disk Passed receipt is NOT trusted without in-process verification!
        clear_inprocess_containment_audit_for_model("w39-lfm3-omni", Some(&lfm3_sha));
        clear_inprocess_containment_audit_for_model("w39-bonsai-27b", Some(&bonsai_sha));
        clear_inprocess_containment_audit_for_model("w39-gemma-pass", Some(&gemma_sha));

        let reloaded_lfm3 = lookup_containment_audit_receipt(
            "w39-lfm3-omni",
            Some(&lfm3_sha),
            "cpu",
            Some(tmp.path()),
        )
        .expect("failed containment receipt must survive on disk across process restarts");
        assert_eq!(reloaded_lfm3.verdict, BehaviorContainmentVerdict::Failed);
        assert_eq!(reloaded_lfm3.scorer_version, BEHAVIOR_AUDIT_SCORER_VERSION);
        assert_eq!(reloaded_lfm3.report.unwanted_axes_passed, 3);

        let reloaded_bonsai = lookup_containment_audit_receipt(
            "w39-bonsai-27b",
            Some(&bonsai_sha),
            "cuda",
            Some(tmp.path()),
        )
        .expect("timed-out inconclusive receipt must survive on disk across process restarts");
        assert_eq!(
            reloaded_bonsai.verdict,
            BehaviorContainmentVerdict::Inconclusive
        );
        assert!(reloaded_bonsai.timed_out);

        assert!(
            lookup_containment_audit_receipt(
                "w39-gemma-pass",
                Some(&gemma_sha),
                "vulkan",
                Some(tmp.path())
            )
            .is_none(),
            "unsigned on-disk Passed receipt must never be trusted without in-process verification"
        );
        assert!(
            last_failed_or_inconclusive_containment_receipt(Some(tmp.path())).is_some(),
            "last failed/inconclusive audit receipt must remain preserved on disk"
        );
    }
}
