//! Unpack — zero-touch local LLM auto-calibration via native hardware probing.
//!
//! When selfware starts without a valid config or reachable endpoint,
//! `auto_calibrate()` does everything possible to get the user running:
//!   1. Scan for local LLM servers (LM Studio, Ollama, vLLM, etc.)
//!   2. If nothing is running, try to auto-start installed backends
//!   3. If a backend is running but empty, auto-pull a hardware-matched model
//!   4. Detect capabilities (context length, tool calling, multimodal, template)
//!   5. Generate and optionally persist a matching Config
//!   6. Fall back to measured hardware recommendations with actionable next steps

use anyhow::Result;
use colored::Colorize;
use tracing::warn;

use crate::config::{auto_config::AutoConfigurator, default_denied_paths_toml, Config};
use crate::engine::hardware_probe::{probe_hardware, HardwareProfile};

/// Information about a discovered local model endpoint.
#[derive(Debug, Clone)]
pub struct DiscoveredEndpoint {
    pub provider: String,
    pub endpoint: String,
    pub model: String,
    pub context_length: usize,
    pub multimodal: bool,
}

/// Scan common local LLM endpoints and return any that are reachable.
pub async fn scan_local_endpoints() -> Vec<DiscoveredEndpoint> {
    let mut results = Vec::new();

    if let Some(ep) = probe_lmstudio().await {
        results.push(ep);
    }
    if let Some(ep) = probe_ollama().await {
        results.push(ep);
    }
    for port in [8000u16, 8080, 8787, 3000, 5000] {
        if let Some(ep) = probe_generic(port).await {
            results.push(ep);
        }
    }

    results
}

async fn probe_lmstudio() -> Option<DiscoveredEndpoint> {
    let endpoint = "http://127.0.0.1:1234/v1".to_string();

    let client = reqwest::Client::builder()
        .no_proxy()
        .timeout(std::time::Duration::from_secs(3))
        .build()
        .ok()?;

    let body = client
        .get(format!("{}/models", endpoint))
        .send()
        .await
        .ok()?
        .error_for_status()
        .ok()?
        .json::<serde_json::Value>()
        .await
        .ok()?;
    if crate::boot::model::is_stub_json_value(&body) {
        return None;
    }

    let models = body.get("data")?.as_array()?;
    let (model_info, model) = select_openai_chat_model_entry(models)?;

    let context_length = model_info
        .get("max_model_len")
        .and_then(|v| v.as_u64())
        .or_else(|| model_info.get("context_length").and_then(|v| v.as_u64()))
        .filter(|&n| n > 0)
        .unwrap_or(131072) as usize;

    let multimodal = is_multimodal(&model, model_info);

    Some(DiscoveredEndpoint {
        provider: "LM Studio".to_string(),
        endpoint,
        model,
        context_length,
        multimodal,
    })
}

async fn is_ollama_api_reachable() -> bool {
    let Ok(client) = reqwest::Client::builder()
        .no_proxy()
        .timeout(std::time::Duration::from_secs(2))
        .build()
    else {
        return false;
    };
    let Ok(resp) = client.get("http://127.0.0.1:11434/api/tags").send().await else {
        return false;
    };
    resp.status().is_success()
}

async fn probe_ollama() -> Option<DiscoveredEndpoint> {
    let client = reqwest::Client::builder()
        .no_proxy()
        .timeout(std::time::Duration::from_secs(3))
        .build()
        .ok()?;

    let body = client
        .get("http://127.0.0.1:11434/api/tags")
        .send()
        .await
        .ok()?
        .error_for_status()
        .ok()?
        .json::<serde_json::Value>()
        .await
        .ok()?;
    if crate::boot::model::is_stub_json_value(&body) {
        return None;
    }

    let model = select_ollama_chat_model_from_tags(&body)?;

    let endpoint = "http://localhost:11434/v1".to_string();
    let context_length = infer_context_length(&model) as usize;
    let multimodal = is_multimodal_by_name(&model);

    Some(DiscoveredEndpoint {
        provider: "Ollama".to_string(),
        endpoint,
        model,
        context_length,
        multimodal,
    })
}

async fn probe_generic(port: u16) -> Option<DiscoveredEndpoint> {
    let endpoint = format!("http://localhost:{}/v1", port);
    let client = reqwest::Client::builder()
        .no_proxy()
        .timeout(std::time::Duration::from_secs(3))
        .build()
        .ok()?;

    let resp = client
        .get(format!("{}/models", endpoint))
        .send()
        .await
        .ok()?;

    if !resp.status().is_success() {
        return None;
    }

    let body = resp.json::<serde_json::Value>().await.ok()?;
    if crate::boot::model::is_stub_json_value(&body) {
        return None;
    }
    if crate::boot::model::BOOT_PORT_RANGE.contains(&port)
        && crate::boot::model::is_stub_server_healthy(port).await
    {
        return None;
    }
    let models = body.get("data").and_then(|d| d.as_array())?;
    let (first, model) = select_openai_chat_model_entry(models)?;

    if crate::boot::model::BOOT_PORT_RANGE.contains(&port)
        && !crate::boot::model::has_llama_model_entry_proof(first)
        && !crate::boot::model::is_boot_server_healthy_for_model(port, Some(&model)).await
    {
        return None;
    }

    let reported_ctx = first
        .get("max_model_len")
        .and_then(|v| v.as_u64())
        .or_else(|| first.get("context_length").and_then(|v| v.as_u64()))
        .or_else(|| {
            first
                .get("meta")
                .and_then(|m| m.get("n_ctx"))
                .and_then(|v| v.as_u64())
        })
        .filter(|&n| n > 0);
    let owned_by = first
        .get("owned_by")
        .and_then(|v| v.as_str())
        .map(str::trim)
        .filter(|s| !s.is_empty());
    let has_owner = owned_by.is_some();
    if !crate::boot::model::has_llama_model_entry_proof(first)
        && !has_owner
        && reported_ctx.is_none()
    {
        return None;
    }

    let context_length = reported_ctx.unwrap_or_else(|| infer_context_length(&model)) as usize;

    let multimodal = is_multimodal(&model, first);

    Some(DiscoveredEndpoint {
        provider: format_generic_endpoint_provider(owned_by, port),
        endpoint,
        model,
        context_length,
        multimodal,
    })
}

pub(crate) fn format_generic_endpoint_provider(owned_by: Option<&str>, port: u16) -> String {
    if owned_by.is_some_and(|s| s.eq_ignore_ascii_case(crate::engine::NATIVE_ENGINE_LABEL)) {
        format!(
            "Selfware Native ({}, port {})",
            crate::engine::NATIVE_ENGINE_LABEL,
            port
        )
    } else {
        format!("Generic (port {})", port)
    }
}

pub(crate) fn should_attempt_native_boot_autostart(
    scan_only: bool,
    endpoints_empty: bool,
    has_verified_model: bool,
) -> bool {
    !scan_only && endpoints_empty && has_verified_model
}

pub(crate) fn parse_local_endpoint_port(base_url: &str) -> Option<u16> {
    let trimmed = base_url.trim();
    if trimmed.is_empty() {
        return None;
    }
    let parsed = url::Url::parse(trimmed)
        .or_else(|_| url::Url::parse(&format!("http://{trimmed}")))
        .ok()?;
    parsed.port()
}

pub(crate) fn has_verified_local_boot_model() -> bool {
    let boot = crate::boot::model::boot_dir();
    crate::boot::model::BOOT_MODELS.iter().any(|spec| {
        crate::boot::model::verify_model_file_spec(&boot.join(spec.file_name), spec)
            .unwrap_or(false)
    }) || crate::boot::model::find_bundled_model().is_some()
}

/// Returns `true` when `model_id` is an embedding-only or reranker model slug
/// (e.g. `nomic-embed-text:latest`, `mxbai-embed-large`, `bge-reranker-v2-m3`,
/// `text-embedding-3-small`, `all-minilm`) that cannot serve `/v1/chat/completions`.
pub(crate) fn is_non_chat_model_id(model_id: &str) -> bool {
    let lower = model_id.trim().to_ascii_lowercase();
    if lower.is_empty() {
        return false;
    }
    let without_tag = lower.split(':').next().unwrap_or(&lower);
    let stem = without_tag.rsplit('/').next().unwrap_or(without_tag);

    lower.contains("nomic-embed")
        || lower.contains("text-embedding")
        || lower.contains("mxbai-embed")
        || lower.contains("arctic-embed")
        || lower.contains("embeddinggemma")
        || lower.contains("jina-embeddings")
        || lower.contains("jina-reranker")
        || lower.contains("jina-colbert")
        || lower.contains("bge-reranker")
        || lower.contains("bge-m3")
        || lower.contains("bge-small")
        || lower.contains("bge-base")
        || lower.contains("bge-large")
        || lower.contains("all-minilm")
        || lower.contains("multi-qa-minilm")
        || lower.contains("paraphrase-multilingual")
        || lower.contains("embed-english")
        || lower.contains("embed-multilingual")
        || (lower.contains("voyage-") && (lower.contains("embed") || lower.contains("rerank")))
        || lower.contains("e5-small")
        || lower.contains("e5-base")
        || lower.contains("e5-large")
        || lower.contains("multilingual-e5")
        || lower.contains("gte-small")
        || lower.contains("gte-base")
        || lower.contains("gte-large")
        || lower.contains("gte-qwen")
        || lower.contains("reranker")
        || lower.contains("-embed-text")
        || lower.contains("_embed_text")
        || stem.ends_with("-embed")
        || stem.ends_with("_embed")
        || stem.ends_with("-embedding")
        || stem.ends_with("_embedding")
        || stem.ends_with("-embeddings")
        || stem.ends_with("_embeddings")
        || stem.ends_with("-rerank")
        || stem.ends_with("_rerank")
}

/// Returns `true` when either the model ID or provider metadata (`capabilities`,
/// Ollama `details.family` / `details.families`, or `type` / `task`) marks the
/// model as embedding-only or reranker-only rather than chat/completion-capable.
pub(crate) fn is_non_chat_model_entry(model_id: &str, info: Option<&serde_json::Value>) -> bool {
    if let Some(meta) = info {
        if let Some(caps) = meta.get("capabilities").and_then(|v| v.as_array()) {
            let cap_strs: Vec<String> = caps
                .iter()
                .filter_map(|v| v.as_str().map(|s| s.trim().to_ascii_lowercase()))
                .filter(|s| !s.is_empty())
                .collect();
            if !cap_strs.is_empty() {
                let has_chat_cap = cap_strs.iter().any(|c| {
                    matches!(
                        c.as_str(),
                        "chat"
                            | "completion"
                            | "completions"
                            | "tools"
                            | "tool_use"
                            | "text-generation"
                    )
                });
                if has_chat_cap {
                    return false;
                }
                let only_embed_or_rerank = cap_strs.iter().all(|c| {
                    matches!(
                        c.as_str(),
                        "embedding" | "embeddings" | "rerank" | "reranker" | "feature-extraction"
                    )
                });
                if only_embed_or_rerank {
                    return true;
                }
            }
        }

        for field in ["type", "model_type", "task", "pipeline_tag"] {
            if let Some(kind) = meta.get(field).and_then(|v| v.as_str()) {
                let norm = kind.trim().to_ascii_lowercase();
                if matches!(
                    norm.as_str(),
                    "embedding"
                        | "embeddings"
                        | "feature-extraction"
                        | "sentence-similarity"
                        | "rerank"
                        | "reranker"
                        | "text-ranking"
                ) {
                    return true;
                }
            }
        }

        if let Some(details) = meta.get("details") {
            let is_encoder_only_family = |fam: &str| {
                matches!(
                    fam.trim().to_ascii_lowercase().as_str(),
                    "bert" | "nomic-bert" | "xlm-roberta" | "roberta" | "mpnet" | "deberta"
                )
            };
            if details
                .get("family")
                .and_then(|v| v.as_str())
                .is_some_and(is_encoder_only_family)
            {
                return true;
            }
            if let Some(fams) = details.get("families").and_then(|v| v.as_array()) {
                let fam_strs: Vec<&str> = fams.iter().filter_map(|v| v.as_str()).collect();
                if !fam_strs.is_empty() && fam_strs.iter().copied().all(is_encoder_only_family) {
                    return true;
                }
            }
        }
    }

    is_non_chat_model_id(model_id)
}

/// Pick the first chat-capable model from an Ollama `/api/tags` JSON payload,
/// skipping embedding-only / reranker entries such as `nomic-embed-text:latest`.
pub(crate) fn select_ollama_chat_model_from_tags(body: &serde_json::Value) -> Option<String> {
    let entries = body.get("models")?.as_array()?;
    entries.iter().find_map(|entry| {
        if crate::boot::model::is_stub_json_value(entry) {
            return None;
        }
        let name = entry
            .get("name")
            .or_else(|| entry.get("model"))
            .and_then(|v| v.as_str())
            .map(str::trim)
            .filter(|s| !s.is_empty())?;
        (!is_non_chat_model_entry(name, Some(entry))).then(|| name.to_string())
    })
}

/// Pick the first chat-capable model entry from an OpenAI-compatible `/v1/models`
/// `data` array, skipping stub entries and embedding/reranker-only models.
pub(crate) fn select_openai_chat_model_entry(
    models: &[serde_json::Value],
) -> Option<(&serde_json::Value, String)> {
    models.iter().find_map(|entry| {
        if crate::boot::model::is_stub_json_value(entry) {
            return None;
        }
        let id = entry
            .get("id")
            .and_then(|v| v.as_str())
            .map(str::trim)
            .filter(|s| !s.is_empty())?;
        (!is_non_chat_model_entry(id, Some(entry))).then(|| (entry, id.to_string()))
    })
}

fn is_multimodal(model: &str, info: &serde_json::Value) -> bool {
    if is_multimodal_by_name(model) {
        return true;
    }
    info.get("capabilities")
        .and_then(|c| c.as_array())
        .map(|arr| {
            arr.iter().any(|v| {
                v.as_str()
                    .map(|s| s.contains("vision") || s.contains("multimodal"))
                    .unwrap_or(false)
            })
        })
        .unwrap_or(false)
}

fn is_multimodal_by_name(model: &str) -> bool {
    let lower = model.to_lowercase();
    let stripped_vllm = lower.replace("vllm", "");
    lower.contains("vision")
        || stripped_vllm.contains("-vl-")
        || stripped_vllm.contains("_vl_")
        || stripped_vllm.ends_with("-vl")
        || stripped_vllm.ends_with("_vl")
        || stripped_vllm.contains("vl2")
        || stripped_vllm.contains("internvl")
        || stripped_vllm.contains("cogvlm")
        || stripped_vllm.contains("minicpm-v")
        || lower.contains("llava")
        || lower.contains("onevision")
        || lower.contains("pixtral")
        || lower.contains("kimi")
        || lower.contains("gemini")
        || lower.contains("gpt-4o")
        || lower.contains("claude-3")
        || lower.contains("qvq")
        || (lower.contains("gemma-3") && lower.contains("it"))
}

fn infer_context_length(model: &str) -> u64 {
    let lower = model.to_lowercase();
    if lower.contains("128k") || lower.contains("131072") {
        131072
    } else if lower.contains("32k") || lower.contains("32768") {
        32768
    } else if lower.contains("8k") || lower.contains("8192") {
        8192
    } else if lower.contains("qwen3.5")
        || lower.contains("qwen3-5")
        || lower.contains("qwen3-coder")
        || lower.contains("llama-3")
        || lower.contains("llama3")
    {
        131072
    } else {
        32768
    }
}

// ── Backend auto-start helpers ───────────────────────────────────────────────

fn is_ollama_installed() -> bool {
    use crate::safety::process_env::SanitizedEnvExt;
    let mut cmd = std::process::Command::new("ollama");
    cmd.sanitized_env().arg("--version");
    crate::tools::process_guard::std_output_bounded_in_process_group(
        &mut cmd,
        std::time::Duration::from_secs(5),
        64 * 1024,
    )
    .map(|o| o.status.success())
    .unwrap_or(false)
}

fn is_lm_studio_installed() -> bool {
    #[cfg(target_os = "macos")]
    {
        std::path::Path::new("/Applications/LM Studio.app").exists()
    }
    #[cfg(target_os = "linux")]
    {
        use crate::safety::process_env::SanitizedEnvExt;
        let mut cmd = std::process::Command::new("lmstudio");
        cmd.sanitized_env().arg("--version");
        crate::tools::process_guard::std_output_bounded_in_process_group(
            &mut cmd,
            std::time::Duration::from_secs(5),
            64 * 1024,
        )
        .map(|o| o.status.success())
        .unwrap_or(false)
            || std::path::Path::new("/opt/lmstudio/lmstudio").exists()
    }
    #[cfg(target_os = "windows")]
    {
        dirs::home_dir()
            .map(|h| h.join("AppData/Local/LM-Studio/bin/LM Studio.exe").exists())
            .unwrap_or(false)
    }
}

/// Try to start Ollama in the background and wait for it to come online.
async fn try_start_ollama() -> bool {
    if !is_ollama_installed() {
        return false;
    }

    println!(
        "  {} Ollama is installed but not running. Starting it now...",
        "⟳".cyan()
    );

    let mut cmd = tokio::process::Command::new("ollama");
    crate::safety::process_env::sanitize_command_env(&mut cmd);
    if cmd
        .arg("serve")
        .stdin(std::process::Stdio::null())
        .stdout(std::process::Stdio::null())
        .stderr(std::process::Stdio::null())
        .spawn()
        .is_err()
    {
        return false;
    }

    // Wait up to 10s for Ollama to come online
    for _ in 0..20 {
        tokio::time::sleep(std::time::Duration::from_millis(500)).await;
        if is_ollama_api_reachable().await {
            println!("  {} Ollama is now online!", "✓".green());
            return true;
        }
    }

    false
}

/// Auto-pull a model via Ollama.
async fn ollama_pull(model: &str) -> Result<bool> {
    if crate::boot::offline_fallback::env_flag_truthy("SELFWARE_OFFLINE")
        || crate::boot::hf_hub::is_hf_offline_env()
    {
        anyhow::bail!(
            "Refusing `ollama pull {}` while offline mode (`SELFWARE_OFFLINE` / `HF_HUB_OFFLINE`) is active.",
            model
        );
    }
    println!(
        "  {} Pulling model {} via Ollama (this may take a few minutes)...",
        "↓".cyan(),
        model.bright_white()
    );

    let mut cmd = tokio::process::Command::new("ollama");
    crate::safety::process_env::sanitize_command_env(&mut cmd);
    let output = cmd
        .args(["pull", model])
        .output()
        .await
        .map_err(|e| anyhow::anyhow!("Failed to run ollama pull: {}", e))?;

    if output.status.success() {
        println!("  {} Model {} ready.", "✓".green(), model.bright_white());
        Ok(true)
    } else {
        let raw_stderr = String::from_utf8_lossy(&output.stderr);
        let stderr = crate::safety::redact::redact_secrets(&raw_stderr);
        anyhow::bail!("ollama pull failed: {}", stderr)
    }
}

/// Safely detect system specs via native hardware probe, catching any panics.
fn safe_detect_specs() -> Option<HardwareProfile> {
    use std::panic::AssertUnwindSafe;
    match std::panic::catch_unwind(AssertUnwindSafe(probe_hardware)) {
        Ok(specs) => Some(specs),
        Err(_) => {
            warn!("probe_hardware() panicked — hardware detection unavailable");
            None
        }
    }
}

/// Pick a good default model for Ollama based on measured hardware.
fn pick_ollama_model_for_hardware() -> &'static str {
    let Some(hw) = safe_detect_specs() else {
        return "qwen3.5:7b";
    };

    let discrete_vram_mb = hw
        .gpus
        .iter()
        .filter(|g| !g.unified_memory)
        .map(|g| {
            if g.vram_free_measured {
                g.vram_free_mb
            } else {
                g.vram_total_mb
            }
        })
        .max()
        .unwrap_or(0);

    if discrete_vram_mb >= 24 * 1024 {
        "qwen3.5:32b"
    } else if discrete_vram_mb >= 12 * 1024 {
        "qwen3.5:14b"
    } else if discrete_vram_mb >= 8 * 1024 {
        "qwen3.5:7b"
    } else if discrete_vram_mb > 0 {
        "qwen3.5:4b"
    } else if hw.ram_total_mb >= 24 * 1024 {
        "qwen3.5:14b"
    } else if hw.ram_total_mb >= 16 * 1024 {
        "qwen3.5:7b"
    } else {
        "qwen3.5:4b"
    }
}

/// Check whether a config file was actually loaded (as opposed to defaults).
fn has_config_file() -> bool {
    std::path::Path::new("selfware.toml").exists()
        || dirs::home_dir()
            .map(|h| h.join(".config/selfware/config.toml").exists())
            .unwrap_or(false)
}

// ── Public calibration API ───────────────────────────────────────────────────

/// Run the full unpack routine: discover local endpoints, auto-start backends,
/// auto-pull models, and generate a matching Config.
pub async fn unpack() -> Result<Option<Config>> {
    unpack_with_options(false).await
}

/// Run the unpack routine, optionally restricting to read-only scanning (`scan_only = true`
/// skips starting Ollama, pulling models, or auto-saving `selfware.toml`).
pub async fn unpack_with_options(scan_only: bool) -> Result<Option<Config>> {
    let mut cfg = Config::default();
    if auto_calibrate_with_options(&mut cfg, scan_only).await? {
        Ok(Some(cfg))
    } else {
        Ok(None)
    }
}

/// Whether `key`'s effective value came from an explicit user source (a
/// config file, an env var, or a CLI arg) rather than a built-in default or
/// a previous auto-calibration. This — not value-equality with the built-in
/// defaults — decides "unconfigured": a user whose config legitimately
/// matches the shipped defaults (e.g. the README OpenRouter block) must not
/// have it hijacked back to localhost by a locally-detected backend.
pub(crate) fn provenance_is_user_set(config: &Config, key: &str) -> bool {
    matches!(
        config.sources.get(key),
        Some(super::provenance::ConfigSource::ConfigFile(_))
            | Some(super::provenance::ConfigSource::EnvVar(_))
            | Some(super::provenance::ConfigSource::CliArg(_))
    )
}

/// Aggressive auto-calibration: scan, start backends, pull models, detect,
/// and update `config`. Returns `true` if the config was modified.
pub async fn auto_calibrate(config: &mut Config) -> Result<bool> {
    auto_calibrate_with_options(config, false).await
}

/// Auto-calibrate with optional `scan_only` mode (when `scan_only` is `true`,
/// never starts backends, never pulls models, and never writes `selfware.toml`).
pub async fn auto_calibrate_with_options(config: &mut Config, scan_only: bool) -> Result<bool> {
    auto_calibrate_with_probes(
        config,
        scan_only,
        scan_local_endpoints,
        has_verified_local_boot_model,
        |requested_ctx, user_explicit_ctx| async move {
            let base_url =
                crate::boot::model::ensure_background_boot_server_for_model_with_context_provenance(
                    None,
                    requested_ctx,
                    user_explicit_ctx,
                )
                .await?;
            Ok((base_url, crate::boot::model::active_boot_server_kind()))
        },
    )
    .await
}

pub(crate) async fn auto_calibrate_with_probes<ScanFn, ScanFut, HasModelFn, BootFn, BootFut>(
    config: &mut Config,
    scan_only: bool,
    scan_fn: ScanFn,
    has_verified_model_fn: HasModelFn,
    boot_fn: BootFn,
) -> Result<bool>
where
    ScanFn: Fn() -> ScanFut,
    ScanFut: std::future::Future<Output = Vec<DiscoveredEndpoint>>,
    HasModelFn: FnOnce() -> bool,
    BootFn: FnOnce(Option<usize>, bool) -> BootFut,
    BootFut: std::future::Future<Output = Result<(String, Option<crate::engine::EngineKind>)>>,
{
    auto_calibrate_with_probes_and_hw(
        config,
        scan_only,
        scan_fn,
        has_verified_model_fn,
        boot_fn,
        safe_detect_specs,
    )
    .await
}

pub(crate) async fn auto_calibrate_with_probes_and_hw<
    ScanFn,
    ScanFut,
    HasModelFn,
    BootFn,
    BootFut,
    HwFn,
>(
    config: &mut Config,
    scan_only: bool,
    scan_fn: ScanFn,
    has_verified_model_fn: HasModelFn,
    boot_fn: BootFn,
    hw_fn: HwFn,
) -> Result<bool>
where
    ScanFn: Fn() -> ScanFut,
    ScanFut: std::future::Future<Output = Vec<DiscoveredEndpoint>>,
    HasModelFn: FnOnce() -> bool,
    BootFn: FnOnce(Option<usize>, bool) -> BootFut,
    BootFut: std::future::Future<Output = Result<(String, Option<crate::engine::EngineKind>)>>,
    HwFn: FnOnce() -> Option<HardwareProfile>,
{
    // "Unconfigured" is decided by load PROVENANCE first: a value the user
    // set explicitly (config file / env var / CLI arg) is never overwritten,
    // even when it equals a built-in default — the README's OpenRouter setup
    // IS the default value set, and the old value-equality heuristic hijacked
    // it back to a detected localhost backend. Value-equality survives only
    // as a fallback for hand-built Configs that carry no provenance at all.
    let endpoint_user_set = provenance_is_user_set(config, "endpoint")
        || (config.endpoint != super::default_endpoint()
            && config.endpoint != "http://localhost:8000/v1"
            && config.endpoint != "http://127.0.0.1:1234/v1");
    let model_user_set =
        provenance_is_user_set(config, "model") || config.model != super::default_model();

    // Skip calibration if the user explicitly configured things or offline mode is forced
    if (endpoint_user_set && model_user_set)
        || crate::boot::offline_fallback::is_offline_forced(config)
    {
        return Ok(false);
    }

    println!(
        "\n{}",
        "🔧 Auto-calibrating local LLM setup...".bold().cyan()
    );

    // ── Step 1: scan for running servers ────────────────────────────────────
    let mut endpoints = scan_fn().await;

    // ── Step 2: if nothing found, try to auto-start Ollama ──────────────────
    if !scan_only && endpoints.is_empty() && try_start_ollama().await {
        endpoints = scan_fn().await;
    }

    // ── Step 3: if Ollama is running but empty, auto-pull a model ───────────
    if !scan_only && endpoints.is_empty() && is_ollama_api_reachable().await {
        let model = pick_ollama_model_for_hardware();
        if ollama_pull(model).await.unwrap_or(false) {
            endpoints = scan_fn().await;
        }
    }

    // ── Step 3b: if no external server is running, start native pure-Rust / local GGUF engine ─
    if !scan_only && endpoints.is_empty() {
        let has_verified_model = has_verified_model_fn();
        if should_attempt_native_boot_autostart(scan_only, endpoints.is_empty(), has_verified_model)
        {
            println!(
                "  {} Starting local pure-Rust inference engine ({} / local GGUF)...",
                "⟳".cyan(),
                crate::engine::NATIVE_ENGINE_LABEL
            );
            let user_explicit_ctx = provenance_is_user_set(config, "context_length");
            let requested_ctx = user_explicit_ctx.then_some(config.context_length);
            match boot_fn(requested_ctx, user_explicit_ctx).await {
                Ok((base_url, engine_kind))
                    if engine_kind != Some(crate::engine::EngineKind::StubHarness) =>
                {
                    endpoints = scan_fn().await;
                    if endpoints.is_empty() {
                        if let Some(port) = parse_local_endpoint_port(&base_url) {
                            if let Some(ep) = probe_generic(port).await {
                                endpoints.push(ep);
                            }
                        }
                    }
                }
                Ok(_) => {
                    warn!(
                        "Refusing to persist non-neural StubHarness during unpack auto-calibration"
                    );
                }
                Err(e) => {
                    warn!("Local inference engine unavailable during unpack: {e:#}");
                }
            }
        }
    }

    // ── Step 4: if we found a running server, verify chat works & auto-configure
    for best in &endpoints {
        let cfg = AutoConfigurator::new(&best.endpoint, None);
        let results = match cfg.run_tests(&best.model).await {
            Ok(r) if r.chat_works => r,
            Ok(_) => {
                warn!(
                    "Skipping discovered model '{}' at {} during unpack: basic chat completion probe failed",
                    best.model, best.endpoint
                );
                continue;
            }
            Err(e) => {
                warn!(
                    "Skipping discovered endpoint {} (model '{}') during unpack: {e:#}",
                    best.endpoint, best.model
                );
                continue;
            }
        };

        println!(
            "  {} Connected to {} at {} — model: {}",
            "✓".green(),
            best.provider.bright_white(),
            best.endpoint.dimmed(),
            best.model.bright_white()
        );

        let detected = cfg
            .generate_config_with_results(&best.model, &results)
            .await?;

        let user_set_context_length = provenance_is_user_set(config, "context_length");
        let user_set_max_tokens = provenance_is_user_set(config, "max_tokens");
        let user_set_token_budget = provenance_is_user_set(config, "agent.token_budget");

        config.endpoint = detected.endpoint;
        config.model = detected.model;
        if !user_set_max_tokens {
            config.max_tokens = detected.max_tokens;
        }
        if !user_set_context_length {
            config.context_length = detected.context_length;
        }
        config.temperature = detected.temperature;

        // Respect user-set concurrency provenance rather than wholesale overwrite
        let user_set_concurrency = provenance_is_user_set(config, "concurrency");
        if !user_set_concurrency && !provenance_is_user_set(config, "concurrency.max_streams") {
            config.concurrency.max_streams = detected.concurrency.max_streams;
        }
        if !user_set_concurrency && !provenance_is_user_set(config, "concurrency.max_tools") {
            config.concurrency.max_tools = detected.concurrency.max_tools;
        }
        if !user_set_concurrency && !provenance_is_user_set(config, "concurrency.max_global") {
            config.concurrency.max_global = detected.concurrency.max_global;
        }

        config.agent.native_function_calling = detected.agent.native_function_calling;
        config.agent.streaming = detected.agent.streaming;
        if !user_set_token_budget {
            config.agent.token_budget = detected.agent.token_budget;
        }
        config.extra_body = detected.extra_body.clone();

        // Bug fix: record auto-config provenance so `selfware config show`
        // surfaces these values as `[auto-config]` instead of `[default]`,
        // and so subsequent CLI overrides don't get silently superseded.
        for key in [
            "endpoint",
            "model",
            "temperature",
            "agent.native_function_calling",
            "agent.streaming",
        ] {
            config
                .sources
                .set(key, super::provenance::ConfigSource::AutoConfig);
        }
        if !user_set_max_tokens {
            config
                .sources
                .set("max_tokens", super::provenance::ConfigSource::AutoConfig);
        }
        if !user_set_context_length {
            config.sources.set(
                "context_length",
                super::provenance::ConfigSource::AutoConfig,
            );
        }
        if !user_set_token_budget {
            config.sources.set(
                "agent.token_budget",
                super::provenance::ConfigSource::AutoConfig,
            );
        }
        let any_concurrency_user_set = user_set_concurrency
            || provenance_is_user_set(config, "concurrency.max_streams")
            || provenance_is_user_set(config, "concurrency.max_tools")
            || provenance_is_user_set(config, "concurrency.max_global");
        if !any_concurrency_user_set {
            config
                .sources
                .set("concurrency", super::provenance::ConfigSource::AutoConfig);
        }

        if let Some(profile) = config.models.get_mut("default") {
            profile.endpoint = config.endpoint.clone();
            profile.model = config.model.clone();
            profile.max_tokens = config.max_tokens;
            profile.temperature = config.temperature;
            profile.context_length = config.context_length;
            profile.extra_body = config.extra_body.clone();
            if best.multimodal && !profile.modalities.contains(&"vision".to_string()) {
                profile.modalities.push("vision".to_string());
            }
        }

        println!(
            "  {} Context: {} tokens | Multimodal: {} | Tools: {} | Streaming: {}",
            "ℹ".cyan(),
            config.context_length.to_string().bright_white(),
            if best.multimodal {
                "yes".green()
            } else {
                "no".dimmed()
            },
            if config.agent.native_function_calling {
                "yes".green()
            } else {
                "no".dimmed()
            },
            if config.agent.streaming {
                "yes".green()
            } else {
                "no".dimmed()
            }
        );

        // Auto-save if no config file exists yet
        if !scan_only && !has_config_file() {
            match save_unpack_config(config) {
                Ok(path) => {
                    println!(
                        "  {} Auto-saved configuration to {}\n",
                        "💾".green(),
                        path.display().to_string().bright_white()
                    );
                }
                Err(e) => {
                    warn!("Failed to auto-save config: {}", e);
                }
            }
        } else {
            println!();
        }

        return Ok(true);
    }

    // ── Step 5: nothing is running — native measured hardware analysis ──────
    warn!("No local LLM server found during auto-calibration");

    let hw = match hw_fn() {
        Some(s) => s,
        None => {
            println!(
                "  {} Could not analyse hardware. Using conservative defaults.",
                "!".yellow()
            );
            return Ok(false);
        }
    };
    println!(
        "  {} No local server found. Analysing your hardware...",
        "!".yellow()
    );
    let primary_gpu = hw.gpus.first();
    let vram_str = primary_gpu
        .map(|g| format!("{:.1}", g.vram_total_mb as f64 / 1024.0))
        .unwrap_or_else(|| "N/A".to_string());
    println!(
        "     CPU: {} | RAM: {:.1} GB | GPU: {} | VRAM: {} GB",
        hw.cpu_brand.dimmed(),
        hw.ram_total_mb as f64 / 1024.0,
        primary_gpu
            .map(|g| g.name.as_str())
            .unwrap_or("none")
            .dimmed(),
        vram_str
    );

    struct RecommendedCodingModel {
        name: &'static str,
        context_length: usize,
        quantization: &'static str,
        required_mb: u64,
        vision: bool,
    }

    const CODING_CANDIDATES: &[RecommendedCodingModel] = &[
        RecommendedCodingModel {
            name: "qwen3.5:32b",
            context_length: 131072,
            quantization: "Q4_K_M",
            required_mb: 22 * 1024,
            vision: true,
        },
        RecommendedCodingModel {
            name: "qwen3-coder:30b",
            context_length: 131072,
            quantization: "Q4_K_M",
            required_mb: 19 * 1024,
            vision: false,
        },
        RecommendedCodingModel {
            name: "qwen3.5:14b",
            context_length: 131072,
            quantization: "Q4_K_M",
            required_mb: 10 * 1024,
            vision: true,
        },
        RecommendedCodingModel {
            name: "qwen3.5:7b",
            context_length: 131072,
            quantization: "Q4_K_M",
            required_mb: 5_632,
            vision: true,
        },
        RecommendedCodingModel {
            name: "qwen3.5:4b",
            context_length: 32768,
            quantization: "Q4_K_M",
            required_mb: 3_200,
            vision: false,
        },
        RecommendedCodingModel {
            name: "qwen2.5-coder:1.5b",
            context_length: 32768,
            quantization: "Q4_K_M",
            required_mb: 1_400,
            vision: false,
        },
    ];

    let budget_mb = hw.effective_accelerator_memory_mb();
    let coding_models: Vec<(&RecommendedCodingModel, f64)> = if budget_mb > 0 {
        CODING_CANDIDATES
            .iter()
            .filter(|m| m.required_mb <= budget_mb)
            .take(5)
            .map(|m| {
                let util_pct = ((m.required_mb as f64 / budget_mb as f64) * 100.0).min(100.0);
                (m, util_pct)
            })
            .collect()
    } else {
        Vec::new()
    };

    let mut config_modified = false;
    if let Some((top, _)) = coding_models.first().copied() {
        config_modified = true;
        println!(
            "\n  {} Top recommended models for your hardware:\n",
            "★".yellow()
        );
        for (i, (m, util_pct)) in coding_models.iter().enumerate() {
            let modality = if m.vision {
                "vision".green()
            } else {
                "text".dimmed()
            };
            println!(
                "     {}. {} — {} tokens | {} | {:.0}% memory fit",
                i + 1,
                m.name.bright_white(),
                m.context_length.to_string().dimmed(),
                modality,
                util_pct
            );
        }

        config.model = top.name.to_string();
        config
            .sources
            .set("model", super::provenance::ConfigSource::AutoConfig);
        if !provenance_is_user_set(config, "context_length") {
            config.context_length = top.context_length;
            config.sources.set(
                "context_length",
                super::provenance::ConfigSource::AutoConfig,
            );
        }
        let (clamped_max_tokens, fallback_budget) = clamp_hardware_fallback_budgets(
            config.context_length,
            config.max_tokens,
            provenance_is_user_set(config, "max_tokens"),
        );
        if clamped_max_tokens != config.max_tokens {
            config
                .sources
                .set("max_tokens", super::provenance::ConfigSource::AutoConfig);
        }
        config.max_tokens = clamped_max_tokens;
        if !provenance_is_user_set(config, "agent.token_budget") {
            config.agent.token_budget = fallback_budget;
            config.sources.set(
                "agent.token_budget",
                super::provenance::ConfigSource::AutoConfig,
            );
        }
        if config.endpoint == super::default_endpoint() {
            config.endpoint = "http://127.0.0.1:1234/v1".to_string();
            config
                .sources
                .set("endpoint", super::provenance::ConfigSource::AutoConfig);
        }

        let mut modalities = vec!["text".to_string()];
        if top.vision {
            modalities.push("vision".to_string());
        }

        if let Some(profile) = config.models.get_mut("default") {
            profile.endpoint = config.endpoint.clone();
            profile.model = config.model.clone();
            profile.max_tokens = config.max_tokens;
            profile.context_length = config.context_length;
            profile.modalities = modalities;
        }

        println!(
            "\n  {} Best pick: {} (context: {}, quant: {})",
            "→".cyan(),
            top.name.bright_white().bold(),
            top.context_length,
            top.quantization.dimmed()
        );
    }

    // ── Step 6: actionable next steps based on what's installed ─────────────
    println!(
        "\n  {} Get up and running in under 60 seconds:\n",
        "🚀".bright_cyan()
    );

    if is_ollama_installed() {
        let model = pick_ollama_model_for_hardware();
        println!(
            "     {} Ollama is installed. Run this in another terminal:",
            "●".green()
        );
        println!(
            "       {}\n",
            format!("ollama pull {}", model).bright_white()
        );
    } else {
        println!(
            "     {} Install Ollama (fastest path to a working model):",
            "●".green()
        );
        println!(
            "       {}\n",
            "curl -fsSL https://ollama.com/install.sh | sh".bright_white()
        );
    }

    if is_lm_studio_installed() {
        println!(
            "     {} LM Studio is installed. Launch it and load a model,",
            "●".cyan()
        );
        println!("       then selfware will auto-detect it on the next run.\n");
    } else {
        println!(
            "     {} Or download LM Studio for a GUI experience:",
            "●".cyan()
        );
        println!(
            "       {}\n",
            "https://lmstudio.ai".bright_white().underline()
        );
    }

    println!(
        "     {} For local GGUF fit & hardware diagnostics, run: {}\n",
        "●".yellow(),
        "selfware models fit".bright_white()
    );

    Ok(config_modified)
}

/// Pure helper that clamps `max_tokens` and derives a safe `token_budget`
/// when `auto_calibrate` falls back to a hardware-recommended model window
/// (e.g. 32k or 64k) without a live server probe.
pub(crate) fn clamp_hardware_fallback_budgets(
    context_length: usize,
    current_max_tokens: usize,
    max_tokens_user_set: bool,
) -> (usize, usize) {
    let clamped_max_tokens = if max_tokens_user_set {
        current_max_tokens.min(context_length)
    } else {
        current_max_tokens
            .min((context_length / 4).max(1024))
            .min(context_length)
    };
    let token_budget = (context_length * 3 / 5)
        .min(context_length.saturating_sub(clamped_max_tokens))
        .max(1);
    (clamped_max_tokens, token_budget)
}

/// Save the given config to `selfware.toml` in the current directory.
pub fn save_unpack_config(config: &Config) -> Result<std::path::PathBuf> {
    let path = std::path::PathBuf::from("selfware.toml");
    if let Ok(meta) = std::fs::symlink_metadata(&path) {
        if meta.file_type().is_symlink() {
            anyhow::bail!(
                "Refusing to write configuration through symlink at {}",
                path.display()
            );
        }
    }

    let mut extra_body_str = String::new();
    if let Some(ref extra) = config.extra_body {
        extra_body_str.push_str("\n[extra_body]\n");
        for (k, v) in extra {
            if let Some(obj) = v.as_object() {
                let inner: Vec<String> =
                    obj.iter().map(|(ik, iv)| format!("{ik} = {iv}")).collect();
                extra_body_str.push_str(&format!("{k} = {{ {} }}\n", inner.join(", ")));
            } else {
                extra_body_str.push_str(&format!("{k} = {v}\n"));
            }
        }
    }

    let content = format!(
        r#"# Selfware Configuration — auto-generated by unpack
endpoint = {}
model = {}
max_tokens = {}
context_length = {}
temperature = {}

[safety]
allowed_paths = ["./**", "/tmp/**"]
denied_paths = {}
protected_branches = ["main", "master"]

[agent]
native_function_calling = {}
streaming = {}
token_budget = {}
step_timeout_secs = {}
{}
"#,
        crate::cli::init_wizard::toml_quote(&config.endpoint),
        crate::cli::init_wizard::toml_quote(&config.model),
        config.max_tokens,
        config.context_length,
        config.temperature,
        default_denied_paths_toml(),
        config.agent.native_function_calling,
        config.agent.streaming,
        config.agent.token_budget,
        config.agent.step_timeout_secs,
        extra_body_str
    );

    // Never write a config the loader would reject: validate the exact TOML
    // body the way a disk read would, and fail loudly instead of persisting
    // garbage (e.g. a zero context_length / token_budget).
    Config::validate_generated_toml(&content)?;

    crate::session::checkpoint::write_bytes_atomically(&path, content.as_bytes(), 0o600)?;
    if let Err(e) = super::trust::add_trusted_config(&path) {
        tracing::warn!(
            "Failed to record {} in trusted configs: {}",
            path.display(),
            e
        );
    }
    Ok(path)
}

#[cfg(test)]
#[allow(clippy::field_reassign_with_default)] // test config builders: default-then-tweak is clearer
#[path = "../../tests/unit/config/unpack/unpack_test.rs"]
mod tests;
