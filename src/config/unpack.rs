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

/// Canonical loopback ports probed by first-run option `[1] Use existing local server` (`P0.1`).
pub const PROVISIONING_LOOPBACK_PORTS: &[u16] = &[11434, 8000, 8080, 8787];

/// Read-only loopback discovery for first-run provisioning (`P0.1` option `[1]`):
/// probes `127.0.0.1:11434`, `8000`, `8080`, `8787` with a short timeout,
/// strictly rejecting `EngineKind::StubHarness` and embedding/reranker models,
/// performing `0` process spawns, `0` model pulls, and `0` config writes.
pub async fn probe_existing_local_loopback_servers() -> Vec<DiscoveredEndpoint> {
    let mut results = Vec::new();
    for &port in PROVISIONING_LOOPBACK_PORTS {
        if let Some(ep) = probe_loopback_port_endpoint(port).await {
            results.push(ep);
        }
    }
    results
}

/// Probe a single `127.0.0.1:{port}` loopback server without spawning any daemon
/// and strictly rejecting `StubHarness`.
pub async fn probe_loopback_port_endpoint(port: u16) -> Option<DiscoveredEndpoint> {
    if crate::boot::model::BOOT_PORT_RANGE.contains(&port)
        && crate::boot::model::is_stub_server_healthy(port).await
    {
        return None;
    }
    let client = reqwest::Client::builder()
        .no_proxy()
        .timeout(std::time::Duration::from_millis(800))
        .build()
        .ok()?;

    if port == 11434 {
        if let Ok(resp) = client.get("http://127.0.0.1:11434/api/tags").send().await {
            if resp.status().is_success() {
                if let Ok(body) = resp.json::<serde_json::Value>().await {
                    if !crate::boot::model::is_stub_json_value(&body) {
                        if let Some(model) = select_ollama_chat_model_from_tags(&body) {
                            let context_length = infer_context_length(&model) as usize;
                            let multimodal = is_multimodal_by_name(&model);
                            return Some(DiscoveredEndpoint {
                                provider: "Ollama (127.0.0.1:11434)".to_string(),
                                endpoint: "http://127.0.0.1:11434/v1".to_string(),
                                model,
                                context_length,
                                multimodal,
                            });
                        }
                    }
                }
            }
        }
    }

    let endpoint = format!("http://127.0.0.1:{port}/v1");
    let resp = client.get(format!("{endpoint}/models")).send().await.ok()?;
    if !resp.status().is_success() {
        return None;
    }
    let body = resp.json::<serde_json::Value>().await.ok()?;
    if crate::boot::model::is_stub_json_value(&body) {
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

    let endpoint = if crate::boot::offline_fallback::is_process_offline_mode() {
        "http://127.0.0.1:11434/v1".to_string()
    } else {
        "http://localhost:11434/v1".to_string()
    };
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
    let client = reqwest::Client::builder()
        .no_proxy()
        .timeout(std::time::Duration::from_secs(3))
        .build()
        .ok()?;

    let candidates: Vec<String> = if crate::boot::offline_fallback::is_process_offline_mode() {
        vec![format!("http://127.0.0.1:{port}/v1")]
    } else {
        vec![
            format!("http://localhost:{port}/v1"),
            format!("http://127.0.0.1:{port}/v1"),
        ]
    };
    let mut found = None;
    for candidate in candidates {
        if let Ok(r) = client.get(format!("{candidate}/models")).send().await {
            if r.status().is_success() {
                found = Some((candidate, r));
                break;
            }
        }
    }
    let (endpoint, resp) = found?;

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

// ── Consent, `--yes` latch, & JSON purity helpers (`A-P2-11` / `A-P2-12`) ───

/// Remote registry contacted by `ollama pull` during `selfware unpack`.
pub const OLLAMA_REGISTRY_HOST: &str = "registry.ollama.ai";

/// Default local OpenAI-compatible endpoint served by Ollama.
pub const OLLAMA_DEFAULT_LOCAL_ENDPOINT: &str = "http://127.0.0.1:11434/v1";

/// Default config file destination written by `selfware unpack`.
pub const UNPACK_DEFAULT_CONFIG_DEST: &str = "./selfware.toml";

static CLI_UNPACK_YES_APPROVED: std::sync::atomic::AtomicBool =
    std::sync::atomic::AtomicBool::new(false);
static CLI_UNPACK_SAVE_REQUESTED: std::sync::atomic::AtomicBool =
    std::sync::atomic::AtomicBool::new(false);
static CLI_UNPACK_UNATTENDED: std::sync::atomic::AtomicBool =
    std::sync::atomic::AtomicBool::new(false);
static CLI_UNPACK_ACTIVE: std::sync::atomic::AtomicBool = std::sync::atomic::AtomicBool::new(false);

#[cfg(test)]
#[derive(Clone, Copy, Default)]
struct ThreadCliUnpackLatch {
    active: bool,
    yes: bool,
    save: bool,
    unattended: bool,
}

#[cfg(test)]
std::thread_local! {
    static TEST_THREAD_UNPACK_YES: std::cell::Cell<Option<bool>> = const { std::cell::Cell::new(None) };
    static TEST_THREAD_UNPACK_LATCH: std::cell::Cell<Option<ThreadCliUnpackLatch>> = const { std::cell::Cell::new(None) };
}

/// Record CLI flags parsed for `selfware unpack` (`--yes`, `--save`, `--no-input`).
pub(crate) fn latch_cli_unpack_flags(active: bool, yes: bool, save: bool, unattended: bool) {
    #[cfg(test)]
    {
        TEST_THREAD_UNPACK_LATCH.with(|c| {
            c.set(Some(ThreadCliUnpackLatch {
                active,
                yes: active && yes,
                save: active && save,
                unattended: active && unattended,
            }));
        });
    }
    #[cfg(not(test))]
    {
        CLI_UNPACK_ACTIVE.store(active, std::sync::atomic::Ordering::SeqCst);
        CLI_UNPACK_YES_APPROVED.store(active && yes, std::sync::atomic::Ordering::SeqCst);
        CLI_UNPACK_SAVE_REQUESTED.store(active && save, std::sync::atomic::Ordering::SeqCst);
        CLI_UNPACK_UNATTENDED.store(active && unattended, std::sync::atomic::Ordering::SeqCst);
    }
}

/// Returns `true` when `--yes` was explicitly supplied to `selfware unpack`.
pub fn is_unpack_yes_approved() -> bool {
    #[cfg(test)]
    {
        if let Some(override_yes) = TEST_THREAD_UNPACK_YES.with(|c| c.get()) {
            return override_yes;
        }
        if let Some(latched) = TEST_THREAD_UNPACK_LATCH.with(|c| c.get()) {
            return latched.yes;
        }
    }
    CLI_UNPACK_YES_APPROVED.load(std::sync::atomic::Ordering::Acquire)
}

fn is_cli_unpack_active() -> bool {
    #[cfg(test)]
    if let Some(latched) = TEST_THREAD_UNPACK_LATCH.with(|c| c.get()) {
        return latched.active;
    }
    CLI_UNPACK_ACTIVE.load(std::sync::atomic::Ordering::Acquire)
}

fn is_cli_unpack_save_requested() -> bool {
    #[cfg(test)]
    if let Some(latched) = TEST_THREAD_UNPACK_LATCH.with(|c| c.get()) {
        return latched.save;
    }
    CLI_UNPACK_SAVE_REQUESTED.load(std::sync::atomic::Ordering::Acquire)
}

fn is_cli_unpack_unattended() -> bool {
    #[cfg(test)]
    if let Some(latched) = TEST_THREAD_UNPACK_LATCH.with(|c| c.get()) {
        return latched.unattended;
    }
    CLI_UNPACK_UNATTENDED.load(std::sync::atomic::Ordering::Acquire)
}

/// Consent policy governing side effects (`ollama serve`, `ollama pull`, `selfware.toml` write).
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum UnpackConsentMode {
    /// Read-only `--scan` / `--dry-run` mode: zero daemon starts, model pulls, or file writes.
    ScanOnly,
    /// Explicit `--yes` approval: side effects permitted without interactive prompt.
    ApprovedYes,
    /// Default mode: prompt interactively on a real TTY, or fail closed with exit `6` on non-TTY.
    InteractiveOrFailClosed,
}

/// Side-effect disclosure presented to the operator before `selfware unpack`
/// starts Ollama, pulls a model from `registry.ollama.ai`, or writes `selfware.toml`.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct UnpackConsentPlan {
    pub action: &'static str,
    pub endpoint: String,
    pub registry: Option<String>,
    pub model: String,
    pub approximate_size: String,
    pub config_destination: String,
}

/// Approximate compressed download size for hardware-selected Ollama models.
pub fn approximate_ollama_model_size_label(model: &str) -> &'static str {
    match model.trim() {
        "qwen3.5:32b" => "~20.0 GiB",
        "qwen3-coder:30b" => "~18.5 GiB",
        "qwen3.5:14b" => "~9.0 GiB",
        "qwen3.5:7b" => "~4.7 GiB",
        "qwen3.5:4b" => "~2.6 GiB",
        "qwen2.5-coder:1.5b" => "~1.0 GiB",
        _ => "~4.0-20.0 GiB",
    }
}

/// Render the human-readable confirmation disclosure naming target endpoint,
/// remote registry (`registry.ollama.ai` when pulling), model name, approximate
/// download size, and config destination (`./selfware.toml`).
pub fn format_unpack_consent_prompt(plan: &UnpackConsentPlan) -> String {
    let registry_line = match plan.registry.as_deref() {
        Some(reg) => format!("    Remote registry   : {reg} (https://{reg})\n"),
        None => String::new(),
    };
    format!(
        "  Confirmation required for `selfware unpack` ({action}):\n\
         \x20   Target endpoint   : {endpoint}\n\
         {registry_line}\
         \x20   Model             : {model}\n\
         \x20   Approximate size  : {size}\n\
         \x20   Config destination: {dest}\n\
         \x20 Proceed? [y/N]: ",
        action = plan.action,
        endpoint = crate::config::redact_endpoint(&plan.endpoint),
        model = plan.model,
        size = plan.approximate_size,
        dest = plan.config_destination,
    )
}

/// Verify consent for an `unpack` side effect using injectable TTY metadata and reader/writer,
/// returning typed [`crate::errors::AgentError::ConfirmationRequired`] (`exit 6`) whenever
/// non-TTY / `--no-input` / `--json` lacks `--yes`, or when the operator declines.
pub fn verify_unpack_consent_with_io<R, W>(
    mode: UnpackConsentMode,
    plan: &UnpackConsentPlan,
    unattended: bool,
    json_mode: bool,
    stdin_is_tty: bool,
    stderr_is_tty: bool,
    reader: &mut R,
    err_writer: &mut W,
) -> Result<()>
where
    R: std::io::BufRead,
    W: std::io::Write,
{
    match mode {
        UnpackConsentMode::ApprovedYes => return Ok(()),
        UnpackConsentMode::ScanOnly => {
            return Err(crate::errors::confirmation_required_with_context(
                "unpack",
                format!(
                    "Refusing `{}` side effect during read-only `--scan` / `--dry-run` unpack.",
                    plan.action
                ),
            ));
        }
        UnpackConsentMode::InteractiveOrFailClosed => {}
    }

    let reg_note = plan
        .registry
        .as_deref()
        .map(|r| format!(", registry `{r}`"))
        .unwrap_or_default();
    if unattended || json_mode || !stdin_is_tty || !stderr_is_tty {
        return Err(crate::errors::confirmation_required_with_context(
            "unpack",
            format!(
                "Refusing unattended `selfware unpack` ({action}: endpoint `{endpoint}`{reg_note}, model `{model}`, size {size}, destination `{dest}`) without explicit confirmation. Pass `selfware unpack --yes` to approve or `selfware unpack --dry-run` to preview.",
                action = plan.action,
                endpoint = crate::config::redact_endpoint(&plan.endpoint),
                model = plan.model,
                size = plan.approximate_size,
                dest = plan.config_destination,
            ),
        ));
    }

    let prompt = format_unpack_consent_prompt(plan);
    err_writer.write_all(prompt.as_bytes())?;
    err_writer.flush()?;

    let mut answer = String::new();
    reader.read_line(&mut answer)?;
    let normalized = answer.trim().to_ascii_lowercase();
    if matches!(normalized.as_str(), "y" | "yes") {
        Ok(())
    } else {
        Err(crate::errors::confirmation_required_with_context(
            "unpack",
            format!(
                "Aborted `selfware unpack` ({action} for model `{model}` -> `{dest}`): confirmation declined. Re-run with `--yes` or `--dry-run`.",
                action = plan.action,
                model = plan.model,
                dest = plan.config_destination,
            ),
        ))
    }
}

fn verify_host_unpack_consent(mode: UnpackConsentMode, plan: &UnpackConsentPlan) -> Result<()> {
    let stdin = std::io::stdin();
    let stderr = std::io::stderr();
    let stdin_is_tty = std::io::IsTerminal::is_terminal(&stdin);
    let stderr_is_tty = std::io::IsTerminal::is_terminal(&stderr);
    let unattended = is_cli_unpack_unattended();
    let json_mode = crate::output::is_json_mode();
    let mut stdin_lock = stdin.lock();
    let mut stderr_lock = stderr.lock();
    verify_unpack_consent_with_io(
        mode,
        plan,
        unattended,
        json_mode,
        stdin_is_tty,
        stderr_is_tty,
        &mut stdin_lock,
        &mut stderr_lock,
    )
}

/// Build the pure JSON payload for `selfware unpack --json` and return a typed
/// non-zero error whenever `ok` is `false` (`A-P2-12` / `AGENTS.md` Rule 3).
pub fn build_unpack_json_payload_checked(
    detected: Option<&Config>,
    scan_only: bool,
    dry_run: bool,
    saved_path: Option<&std::path::Path>,
) -> (serde_json::Value, Result<()>) {
    match detected {
        Some(cfg) => {
            let payload = serde_json::json!({
                "ok": true,
                "configured": true,
                "endpoint": crate::config::redact_endpoint(&cfg.endpoint),
                "model": cfg.model,
                "context_length": cfg.context_length,
                "max_tokens": cfg.max_tokens,
                "native_function_calling": cfg.agent.native_function_calling,
                "streaming": cfg.agent.streaming,
                "scan_only": scan_only,
                "dry_run": dry_run,
                "saved": saved_path.is_some(),
                "saved_path": saved_path.map(|p| p.display().to_string()),
            });
            (payload, Ok(()))
        }
        None => {
            let detail = "Could not auto-configure. No local LLM backend detected.";
            let payload = serde_json::json!({
                "ok": false,
                "configured": false,
                "scan_only": scan_only,
                "dry_run": dry_run,
                "saved": false,
                "detail": detail,
            });
            let err = anyhow::Error::new(crate::errors::SetupReadinessError {
                readiness_level: "unconfigured".to_string(),
                shadowed: false,
                live_endpoint_failure: false,
                detail: detail.to_string(),
            });
            (payload, Err(err))
        }
    }
}

fn emit_unpack_stderr_line(msg: std::fmt::Arguments<'_>) {
    if !crate::output::is_quiet() {
        eprintln!("{msg}");
    }
}

// ── Backend auto-start helpers ───────────────────────────────────────────────

fn is_ollama_installed() -> bool {
    use crate::safety::process_env::SanitizedEnvExt;
    let mut cmd = std::process::Command::new("ollama");
    cmd.sanitized_env();
    crate::tools::apply_offline_child_env_std(&mut cmd);
    cmd.arg("--version");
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
        cmd.sanitized_env();
        crate::tools::apply_offline_child_env_std(&mut cmd);
        cmd.arg("--version");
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
/// All human progress lines route strictly to `stderr` so `--json` `stdout` remains pure JSON.
async fn try_start_ollama() -> bool {
    if !is_ollama_installed() {
        return false;
    }

    emit_unpack_stderr_line(format_args!(
        "  {} Ollama is installed but not running. Starting it now...",
        "⟳".cyan()
    ));

    let mut cmd = tokio::process::Command::new("ollama");
    crate::safety::process_env::sanitize_command_env(&mut cmd);
    crate::tools::apply_offline_child_env(&mut cmd);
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
            emit_unpack_stderr_line(format_args!("  {} Ollama is now online!", "✓".green()));
            return true;
        }
    }

    false
}

/// Auto-pull a model via Ollama (`registry.ollama.ai`), routing all progress to `stderr`
/// and capturing child streams so `--json` `stdout` remains 100% pure JSON.
async fn ollama_pull(model: &str) -> Result<bool> {
    if crate::boot::offline_fallback::is_process_offline_mode()
        || crate::boot::offline_fallback::env_flag_truthy("SELFWARE_OFFLINE")
        || crate::boot::hf_hub::is_hf_offline_env()
    {
        return Err(crate::boot::offline_fallback::offline_egress_blocked_error(
            "ollama_pull",
            format!("https://{OLLAMA_REGISTRY_HOST}"),
            format!(
                "Refusing `ollama pull {model}` while offline mode (`--offline` / `SELFWARE_OFFLINE` / `HF_HUB_OFFLINE`) is active"
            ),
        ));
    }
    emit_unpack_stderr_line(format_args!(
        "  {} Pulling model {} from {} via Ollama ({}; this may take a few minutes)...",
        "↓".cyan(),
        model.bright_white(),
        OLLAMA_REGISTRY_HOST,
        approximate_ollama_model_size_label(model)
    ));

    let mut cmd = tokio::process::Command::new("ollama");
    crate::safety::process_env::sanitize_command_env(&mut cmd);
    crate::tools::apply_offline_child_env(&mut cmd);
    let output = cmd
        .args(["pull", model])
        .stdin(std::process::Stdio::null())
        .stdout(std::process::Stdio::piped())
        .stderr(std::process::Stdio::piped())
        .output()
        .await
        .map_err(|e| anyhow::anyhow!("Failed to run ollama pull: {}", e))?;

    if output.status.success() {
        emit_unpack_stderr_line(format_args!(
            "  {} Model {} ready.",
            "✓".green(),
            model.bright_white()
        ));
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
    let home = std::env::var_os("HOME")
        .filter(|v| !v.is_empty())
        .map(std::path::PathBuf::from)
        .or_else(dirs::home_dir);
    std::path::Path::new("selfware.toml").exists()
        || home
            .map(|h| h.join(".config/selfware/config.toml").exists())
            .unwrap_or(false)
}

// ── Public calibration API ───────────────────────────────────────────────────

/// Run the full unpack routine: discover local endpoints, auto-start backends,
/// auto-pull models, and generate a matching Config (requiring interactive consent
/// or `--yes` before starting Ollama, pulling a model, or writing `selfware.toml`).
pub async fn unpack() -> Result<Option<Config>> {
    unpack_with_options(false).await
}

/// Run the unpack routine, optionally restricting to read-only scanning (`scan_only = true`
/// skips starting Ollama, pulling models, or auto-saving `selfware.toml`), and honoring
/// explicit `--yes` consent when `scan_only` is `false`.
pub async fn unpack_with_options(scan_only: bool) -> Result<Option<Config>> {
    unpack_with_consent(scan_only, is_unpack_yes_approved()).await
}

/// Run the unpack routine with explicit `scan_only` and `yes` confirmation flags.
///
/// - On non-TTY without `yes = true` (when `scan_only = false`), fails closed with
///   [`crate::errors::AgentError::ConfirmationRequired`] (`exit 6`) before starting
///   Ollama, pulling any model from `registry.ollama.ai`, or writing `selfware.toml`.
/// - When structured `--json` output mode (`crate::output::is_json_mode()`) is active
///   and no local LLM backend can be configured (`ok == false`), returns a non-zero
///   typed [`crate::errors::SetupReadinessError`] while keeping `stdout` pure JSON.
pub async fn unpack_with_consent(scan_only: bool, yes: bool) -> Result<Option<Config>> {
    let consent_mode = if scan_only {
        UnpackConsentMode::ScanOnly
    } else if yes {
        UnpackConsentMode::ApprovedYes
    } else {
        UnpackConsentMode::InteractiveOrFailClosed
    };

    if !cfg!(test) && !scan_only && !yes && is_cli_unpack_active() {
        let planned_model = pick_ollama_model_for_hardware();
        let dest = if !has_config_file() || is_cli_unpack_save_requested() {
            UNPACK_DEFAULT_CONFIG_DEST.to_string()
        } else {
            "(existing config preserved unless --save is passed)".to_string()
        };
        let preflight_plan = UnpackConsentPlan {
            action: "start/pull local model or write selfware.toml",
            endpoint: OLLAMA_DEFAULT_LOCAL_ENDPOINT.to_string(),
            registry: Some(OLLAMA_REGISTRY_HOST.to_string()),
            model: planned_model.to_string(),
            approximate_size: approximate_ollama_model_size_label(planned_model).to_string(),
            config_destination: dest,
        };
        let stdin_tty = std::io::IsTerminal::is_terminal(&std::io::stdin());
        let stderr_tty = std::io::IsTerminal::is_terminal(&std::io::stderr());
        let unattended = is_cli_unpack_unattended();
        if unattended || crate::output::is_json_mode() || !stdin_tty || !stderr_tty {
            let mut empty_in = std::io::Cursor::new(Vec::<u8>::new());
            let mut sink_err = Vec::<u8>::new();
            verify_unpack_consent_with_io(
                consent_mode,
                &preflight_plan,
                unattended,
                crate::output::is_json_mode(),
                stdin_tty,
                stderr_tty,
                &mut empty_in,
                &mut sink_err,
            )?;
        }
    }

    let mut cfg = Config::default();
    let modified = auto_calibrate_with_consent(&mut cfg, scan_only, consent_mode).await?;
    if modified {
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
    let consent_mode = if scan_only {
        UnpackConsentMode::ScanOnly
    } else if is_unpack_yes_approved() {
        UnpackConsentMode::ApprovedYes
    } else {
        UnpackConsentMode::InteractiveOrFailClosed
    };
    auto_calibrate_with_consent(config, scan_only, consent_mode).await
}

/// Auto-calibrate honoring an explicit [`UnpackConsentMode`] before starting Ollama,
/// pulling a model from `registry.ollama.ai`, or writing `selfware.toml`.
pub async fn auto_calibrate_with_consent(
    config: &mut Config,
    scan_only: bool,
    consent_mode: UnpackConsentMode,
) -> Result<bool> {
    auto_calibrate_with_probes_hw_and_consent(
        config,
        scan_only,
        consent_mode,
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
        safe_detect_specs,
        verify_host_unpack_consent,
    )
    .await
}

#[cfg(test)]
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

#[cfg(test)]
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
    let consent_mode = if scan_only {
        UnpackConsentMode::ScanOnly
    } else {
        UnpackConsentMode::ApprovedYes
    };
    auto_calibrate_with_probes_hw_and_consent(
        config,
        scan_only,
        consent_mode,
        scan_fn,
        has_verified_model_fn,
        boot_fn,
        hw_fn,
        |_mode, _plan| Ok(()),
    )
    .await
}

#[allow(clippy::too_many_arguments)]
pub(crate) async fn auto_calibrate_with_probes_hw_and_consent<
    ScanFn,
    ScanFut,
    HasModelFn,
    BootFn,
    BootFut,
    HwFn,
    ConsentFn,
>(
    config: &mut Config,
    scan_only: bool,
    consent_mode: UnpackConsentMode,
    scan_fn: ScanFn,
    has_verified_model_fn: HasModelFn,
    boot_fn: BootFn,
    hw_fn: HwFn,
    mut consent_fn: ConsentFn,
) -> Result<bool>
where
    ScanFn: Fn() -> ScanFut,
    ScanFut: std::future::Future<Output = Vec<DiscoveredEndpoint>>,
    HasModelFn: FnOnce() -> bool,
    BootFn: FnOnce(Option<usize>, bool) -> BootFut,
    BootFut: std::future::Future<Output = Result<(String, Option<crate::engine::EngineKind>)>>,
    HwFn: FnOnce() -> Option<HardwareProfile>,
    ConsentFn: FnMut(UnpackConsentMode, &UnpackConsentPlan) -> Result<()>,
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

    // Skip calibration if the user explicitly configured things, or if offline mode
    // is forced for a mutating/autostart run (`scan_only` loopback discovery performs
    // zero remote egress, zero process spawns, and zero file writes).
    if (endpoint_user_set && model_user_set)
        || (!scan_only && crate::boot::offline_fallback::is_offline_forced(config))
    {
        return Ok(false);
    }

    macro_rules! unpack_progress {
        () => {
            if !crate::output::is_quiet() && !crate::output::is_json_mode() {
                eprintln!();
            }
        };
        ($($arg:tt)*) => {
            if !crate::output::is_quiet() && !crate::output::is_json_mode() {
                eprintln!($($arg)*);
            }
        };
    }

    unpack_progress!(
        "\n{}",
        "🔧 Auto-calibrating local LLM setup...".bold().cyan()
    );

    // ── Step 1: scan for running servers ────────────────────────────────────
    let mut endpoints = scan_fn().await;
    let mut user_confirmed_side_effects = consent_mode == UnpackConsentMode::ApprovedYes;
    let will_write_config = !scan_only && (!has_config_file() || is_cli_unpack_save_requested());
    let config_dest_label = if will_write_config {
        UNPACK_DEFAULT_CONFIG_DEST.to_string()
    } else {
        "(in-memory only; existing config preserved)".to_string()
    };

    // ── Step 2: if nothing found, try to auto-start Ollama (with explicit consent) ─
    if !scan_only && endpoints.is_empty() && is_ollama_installed() {
        let planned_model = pick_ollama_model_for_hardware();
        if !user_confirmed_side_effects {
            let plan = UnpackConsentPlan {
                action: "start_ollama_and_pull",
                endpoint: OLLAMA_DEFAULT_LOCAL_ENDPOINT.to_string(),
                registry: Some(OLLAMA_REGISTRY_HOST.to_string()),
                model: planned_model.to_string(),
                approximate_size: approximate_ollama_model_size_label(planned_model).to_string(),
                config_destination: config_dest_label.clone(),
            };
            consent_fn(consent_mode, &plan)?;
            user_confirmed_side_effects = true;
        }
        if try_start_ollama().await {
            endpoints = scan_fn().await;
        }
    }

    // ── Step 3: if Ollama is running but empty, auto-pull a model (with explicit consent) ─
    if !scan_only && endpoints.is_empty() && is_ollama_api_reachable().await {
        let model = pick_ollama_model_for_hardware();
        if !user_confirmed_side_effects {
            let plan = UnpackConsentPlan {
                action: "ollama_pull",
                endpoint: OLLAMA_DEFAULT_LOCAL_ENDPOINT.to_string(),
                registry: Some(OLLAMA_REGISTRY_HOST.to_string()),
                model: model.to_string(),
                approximate_size: approximate_ollama_model_size_label(model).to_string(),
                config_destination: config_dest_label.clone(),
            };
            consent_fn(consent_mode, &plan)?;
            user_confirmed_side_effects = true;
        }
        if ollama_pull(model).await? {
            endpoints = scan_fn().await;
        }
    }

    // ── Step 3b: if no external server is running, start native pure-Rust / local GGUF engine ─
    if !scan_only && endpoints.is_empty() {
        let has_verified_model = has_verified_model_fn();
        if should_attempt_native_boot_autostart(scan_only, endpoints.is_empty(), has_verified_model)
        {
            unpack_progress!(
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
        // `MD #7`: strictly resolve only local-origin credentials (e.g. `SELFWARE_LOCAL_API_KEY`),
        // never forwarding a global or remote `config.api_key` to a port-scanned local server!
        let local_only_key =
            crate::boot::endpoint_scout::fallback_env_api_key_for_endpoint(&best.endpoint);
        let cfg = AutoConfigurator::try_new(
            &best.endpoint,
            local_only_key.as_deref().map(String::as_str),
        )?;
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

        unpack_progress!(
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

        unpack_progress!(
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

        // Require explicit consent before persisting `selfware.toml` (auto-save or `--save`)
        if !scan_only
            && (!has_config_file() || is_cli_unpack_save_requested())
            && !user_confirmed_side_effects
        {
            let plan = UnpackConsentPlan {
                action: "write_config",
                endpoint: config.endpoint.clone(),
                registry: None,
                model: config.model.clone(),
                approximate_size: "already available locally (0 B download)".to_string(),
                config_destination: UNPACK_DEFAULT_CONFIG_DEST.to_string(),
            };
            consent_fn(consent_mode, &plan)?;
        }

        // Auto-save if no config file exists yet
        if !scan_only && !has_config_file() {
            match save_unpack_config(config) {
                Ok(path) => {
                    unpack_progress!(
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
            unpack_progress!();
        }

        return Ok(true);
    }

    // ── Step 5: nothing is running — native measured hardware analysis ──────
    warn!("No local LLM server found during auto-calibration");

    let hw = match hw_fn() {
        Some(s) => s,
        None => {
            unpack_progress!(
                "  {} Could not analyse hardware. Using conservative defaults.",
                "!".yellow()
            );
            return Ok(false);
        }
    };
    unpack_progress!(
        "  {} No local server found. Analysing your hardware...",
        "!".yellow()
    );
    let primary_gpu = hw.gpus.first();
    let vram_str = primary_gpu
        .map(|g| format!("{:.1}", g.vram_total_mb as f64 / 1024.0))
        .unwrap_or_else(|| "N/A".to_string());
    unpack_progress!(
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
        unpack_progress!(
            "\n  {} Top recommended models for your hardware:\n",
            "★".yellow()
        );
        for (i, (m, util_pct)) in coding_models.iter().enumerate() {
            let modality = if m.vision {
                "vision".green()
            } else {
                "text".dimmed()
            };
            unpack_progress!(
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

        unpack_progress!(
            "\n  {} Best pick: {} (context: {}, quant: {})",
            "→".cyan(),
            top.name.bright_white().bold(),
            top.context_length,
            top.quantization.dimmed()
        );
    }

    // ── Step 6: actionable next steps based on what's installed ─────────────
    unpack_progress!(
        "\n  {} Get up and running in under 60 seconds:\n",
        "🚀".bright_cyan()
    );

    if is_ollama_installed() {
        let model = pick_ollama_model_for_hardware();
        unpack_progress!(
            "     {} Ollama is installed. Run this in another terminal:",
            "●".green()
        );
        unpack_progress!(
            "       {}\n",
            format!("ollama pull {}", model).bright_white()
        );
    } else {
        unpack_progress!(
            "     {} Install Ollama (fastest path to a working model):",
            "●".green()
        );
        unpack_progress!(
            "       {}\n",
            "curl -fsSL https://ollama.com/install.sh | sh".bright_white()
        );
    }

    if is_lm_studio_installed() {
        unpack_progress!(
            "     {} LM Studio is installed. Launch it and load a model,",
            "●".cyan()
        );
        unpack_progress!("       then selfware will auto-detect it on the next run.\n");
    } else {
        unpack_progress!(
            "     {} Or download LM Studio for a GUI experience:",
            "●".cyan()
        );
        unpack_progress!(
            "       {}\n",
            "https://lmstudio.ai".bright_white().underline()
        );
    }

    unpack_progress!(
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

    // Never write a config the loader would reject, and never silently discard
    // trust registration failure: validate, write atomically, register trust,
    // and roll back `path` (and `.prev.bak`) if trust registration fails.
    crate::boot::wizard::write_validated_config_atomically_with_trust(
        &path, &content, false, true,
    )?;
    Ok(path)
}

#[cfg(test)]
#[allow(clippy::field_reassign_with_default)] // test config builders: default-then-tweak is clearer
#[path = "../../tests/unit/config/unpack/unpack_test.rs"]
mod tests;

#[cfg(test)]
mod consent_and_json_purity_tests {
    use super::*;
    use std::io::Cursor;

    struct ScopedUnpackYesGuard {
        prev: Option<bool>,
    }

    impl ScopedUnpackYesGuard {
        fn enter(val: Option<bool>) -> Self {
            let prev = TEST_THREAD_UNPACK_YES.with(|c| c.replace(val));
            Self { prev }
        }
    }

    impl Drop for ScopedUnpackYesGuard {
        fn drop(&mut self) {
            let prev = self.prev;
            TEST_THREAD_UNPACK_YES.with(|c| c.set(prev));
        }
    }

    #[test]
    fn consent_prompt_discloses_registry_model_size_and_destination_and_non_tty_exits_6() {
        let plan = UnpackConsentPlan {
            action: "ollama_pull",
            endpoint: OLLAMA_DEFAULT_LOCAL_ENDPOINT.to_string(),
            registry: Some(OLLAMA_REGISTRY_HOST.to_string()),
            model: "qwen3.5:7b".to_string(),
            approximate_size: approximate_ollama_model_size_label("qwen3.5:7b").to_string(),
            config_destination: UNPACK_DEFAULT_CONFIG_DEST.to_string(),
        };

        let prompt = format_unpack_consent_prompt(&plan);
        assert!(prompt.contains("registry.ollama.ai"), "prompt={prompt}");
        assert!(
            prompt.contains("http://127.0.0.1:11434/v1"),
            "prompt={prompt}"
        );
        assert!(prompt.contains("qwen3.5:7b"), "prompt={prompt}");
        assert!(prompt.contains("~4.7 GiB"), "prompt={prompt}");
        assert!(prompt.contains("./selfware.toml"), "prompt={prompt}");

        // 1. Non-TTY without `--yes` fails closed with typed ConfirmationRequired (`exit 6`)
        //    and emits zero bytes to the prompt writer.
        let mut empty_in = Cursor::new(b"y\n".to_vec());
        let mut err_buf = Vec::new();
        let non_tty_err = verify_unpack_consent_with_io(
            UnpackConsentMode::InteractiveOrFailClosed,
            &plan,
            false,
            false,
            false, // stdin not a TTY
            true,
            &mut empty_in,
            &mut err_buf,
        )
        .expect_err("non-TTY unpack without --yes must fail closed");
        assert!(crate::errors::is_confirmation_error(&non_tty_err));
        assert_eq!(
            crate::errors::get_exit_code(&non_tty_err),
            crate::errors::EXIT_CONFIRMATION_REQUIRED
        );
        assert_eq!(crate::errors::get_exit_code(&non_tty_err), 6);
        assert!(err_buf.is_empty(), "non-TTY must not prompt interactively");
        let full = format!("{non_tty_err:#}");
        assert!(full.contains("registry.ollama.ai"), "{full}");
        assert!(full.contains("qwen3.5:7b"), "{full}");
        assert!(full.contains("--yes"), "{full}");

        // 2. `--json` without `--yes` even on TTY also fails closed with exit 6 (never corrupting JSON).
        let mut tty_in = Cursor::new(b"y\n".to_vec());
        let mut json_err_buf = Vec::new();
        let json_no_yes_err = verify_unpack_consent_with_io(
            UnpackConsentMode::InteractiveOrFailClosed,
            &plan,
            false,
            true, // json_mode
            true,
            true,
            &mut tty_in,
            &mut json_err_buf,
        )
        .expect_err("json unpack without --yes must fail closed");
        assert_eq!(crate::errors::get_exit_code(&json_no_yes_err), 6);
        assert!(json_err_buf.is_empty());

        // 3. Interactive TTY decline (`n`) fails closed with exit 6 after writing prompt to stderr writer.
        let mut decline_in = Cursor::new(b"n\n".to_vec());
        let mut decline_out = Vec::new();
        let declined = verify_unpack_consent_with_io(
            UnpackConsentMode::InteractiveOrFailClosed,
            &plan,
            false,
            false,
            true,
            true,
            &mut decline_in,
            &mut decline_out,
        )
        .expect_err("declined confirmation must abort");
        assert_eq!(crate::errors::get_exit_code(&declined), 6);
        let prompt_written = String::from_utf8(decline_out).unwrap();
        assert!(prompt_written.contains("registry.ollama.ai"));

        // 4. Interactive TTY approval (`yes`) and `--yes` (`ApprovedYes`) succeed.
        let mut approve_in = Cursor::new(b"yes\n".to_vec());
        let mut approve_out = Vec::new();
        verify_unpack_consent_with_io(
            UnpackConsentMode::InteractiveOrFailClosed,
            &plan,
            false,
            false,
            true,
            true,
            &mut approve_in,
            &mut approve_out,
        )
        .expect("interactive yes should succeed");

        let mut unused_in = Cursor::new(Vec::<u8>::new());
        let mut unused_out = Vec::new();
        verify_unpack_consent_with_io(
            UnpackConsentMode::ApprovedYes,
            &plan,
            true,
            true,
            false,
            false,
            &mut unused_in,
            &mut unused_out,
        )
        .expect("--yes must succeed in headless/JSON mode");
        assert!(unused_out.is_empty());
    }

    #[tokio::test]
    async fn auto_calibrate_blocks_config_write_without_yes_on_non_tty_and_writes_with_yes() {
        let tmp = tempfile::tempdir().unwrap();
        let _clear_env = crate::test_support::EnvGuard::clear_selfware_env();
        let home_guard =
            crate::test_support::EnvGuard::capture(&["HOME", "USERPROFILE", "XDG_CONFIG_HOME"]);
        home_guard.set("HOME", tmp.path());
        home_guard.set("USERPROFILE", tmp.path());
        home_guard.set("XDG_CONFIG_HOME", tmp.path().join(".config"));
        let _cwd = crate::test_support::CwdGuard::enter(tmp.path());
        let _yes_guard = ScopedUnpackYesGuard::enter(Some(false));
        latch_cli_unpack_flags(false, false, false, false);

        // Spin up a minimal local OpenAI-compatible mock server for Step 4 discovery.
        let listener = std::net::TcpListener::bind("127.0.0.1:0").unwrap();
        let port = listener.local_addr().unwrap().port();
        listener.set_nonblocking(true).unwrap();
        let stop = std::sync::Arc::new(std::sync::atomic::AtomicBool::new(false));
        let stop_bg = std::sync::Arc::clone(&stop);
        let srv_thread = std::thread::spawn(move || {
            use std::io::{BufRead, BufReader, Read, Write};
            while !stop_bg.load(std::sync::atomic::Ordering::Relaxed) {
                match listener.accept() {
                    Ok((stream, _)) => {
                        let _ = stream.set_nonblocking(false);
                        let mut reader = BufReader::new(stream);
                        let mut req_line = String::new();
                        if reader.read_line(&mut req_line).unwrap_or(0) == 0 {
                            continue;
                        }
                        let mut content_len = 0usize;
                        loop {
                            let mut line = String::new();
                            if reader.read_line(&mut line).unwrap_or(0) == 0 || line == "\r\n" {
                                break;
                            }
                            if let Some((k, v)) = line.split_once(':') {
                                if k.eq_ignore_ascii_case("content-length") {
                                    content_len = v.trim().parse().unwrap_or(0);
                                }
                            }
                        }
                        if content_len > 0 {
                            let mut body = vec![0u8; content_len];
                            let _ = reader.read_exact(&mut body);
                        }
                        let body = if req_line.contains("/models") {
                            r#"{"object":"list","data":[{"id":"local-fg","owned_by":"selfware-rust-native","max_model_len":32768}]}"#.to_string()
                        } else {
                            r#"{"id":"cmpl-1","object":"chat.completion","choices":[{"index":0,"message":{"role":"assistant","content":"HELLO_SELFWARE"},"finish_reason":"stop"}]}"#.to_string()
                        };
                        let resp = format!(
                            "HTTP/1.1 200 OK\r\ncontent-type: application/json\r\ncontent-length: {}\r\nconnection: close\r\n\r\n{}",
                            body.len(),
                            body
                        );
                        let mut s = reader.into_inner();
                        let _ = s.write_all(resp.as_bytes());
                    }
                    Err(e) if e.kind() == std::io::ErrorKind::WouldBlock => {
                        std::thread::sleep(std::time::Duration::from_millis(5));
                    }
                    Err(_) => break,
                }
            }
        });

        let ep = DiscoveredEndpoint {
            provider: "Selfware Native".to_string(),
            endpoint: format!("http://127.0.0.1:{port}/v1"),
            model: "local-fg".to_string(),
            context_length: 32768,
            multimodal: false,
        };

        // Without `--yes` on non-TTY: must return ConfirmationRequired (exit 6) BEFORE writing selfware.toml.
        let mut cfg_blocked = Config::default();
        let ep_for_blocked = ep.clone();
        let err = auto_calibrate_with_probes_hw_and_consent(
            &mut cfg_blocked,
            false,
            UnpackConsentMode::InteractiveOrFailClosed,
            move || {
                let v = vec![ep_for_blocked.clone()];
                async move { v }
            },
            || false,
            |_req, _exp| async { anyhow::bail!("unused") },
            || None,
            |mode, plan| {
                let mut empty_in = Cursor::new(Vec::<u8>::new());
                let mut err_sink = Vec::new();
                verify_unpack_consent_with_io(
                    mode,
                    plan,
                    false,
                    false,
                    false, // non-TTY
                    false,
                    &mut empty_in,
                    &mut err_sink,
                )
            },
        )
        .await
        .expect_err("non-TTY write_config without --yes must fail closed");
        assert_eq!(crate::errors::get_exit_code(&err), 6);
        assert!(
            !tmp.path().join("selfware.toml").exists(),
            "selfware.toml must NOT be written when confirmation is missing"
        );

        // With `--yes` (`ApprovedYes`): writes selfware.toml cleanly.
        let mut cfg_ok = Config::default();
        let calibrated = auto_calibrate_with_probes_hw_and_consent(
            &mut cfg_ok,
            false,
            UnpackConsentMode::ApprovedYes,
            move || {
                let v = vec![ep.clone()];
                async move { v }
            },
            || false,
            |_req, _exp| async { anyhow::bail!("unused") },
            || None,
            |mode, plan| {
                let mut empty_in = Cursor::new(Vec::<u8>::new());
                let mut err_sink = Vec::new();
                verify_unpack_consent_with_io(
                    mode,
                    plan,
                    true,
                    true,
                    false,
                    false,
                    &mut empty_in,
                    &mut err_sink,
                )
            },
        )
        .await
        .expect("ApprovedYes should persist selfware.toml");
        assert!(calibrated);
        assert!(tmp.path().join("selfware.toml").exists());

        stop.store(true, std::sync::atomic::Ordering::Relaxed);
        let _ = srv_thread.join();
    }

    #[tokio::test]
    async fn unpack_json_payload_is_pure_parseable_json_and_errors_nonzero_when_ok_is_false() {
        let (fail_json, fail_res) = build_unpack_json_payload_checked(None, true, true, None);
        let serialized_fail = serde_json::to_string(&fail_json).expect("serialize fail json");
        let parsed_fail: serde_json::Value =
            serde_json::from_str(&serialized_fail).expect("pure JSON parse");
        assert_eq!(parsed_fail["ok"], false);
        assert_eq!(parsed_fail["configured"], false);
        let err = fail_res.expect_err("ok=false must return non-zero error");
        assert_ne!(crate::errors::get_exit_code(&err), 0);
        assert_eq!(
            crate::errors::get_exit_code(&err),
            crate::errors::EXIT_CONFIG_ERROR
        );

        let cfg = Config {
            endpoint: "http://127.0.0.1:8787/v1".to_string(),
            model: "boot-assistant".to_string(),
            ..Config::default()
        };
        let (ok_json, ok_res) = build_unpack_json_payload_checked(
            Some(&cfg),
            false,
            false,
            Some(std::path::Path::new("selfware.toml")),
        );
        ok_res.expect("ok=true should succeed");
        let serialized_ok = serde_json::to_string(&ok_json).expect("serialize ok json");
        let parsed_ok: serde_json::Value =
            serde_json::from_str(&serialized_ok).expect("pure JSON parse");
        assert_eq!(parsed_ok["ok"], true);
        assert_eq!(parsed_ok["saved"], true);

        // Also verify `ollama_pull` refuses process-wide `--offline` latch with `offline_egress_blocked`.
        let _offline = crate::boot::offline_fallback::ScopedProcessOfflineMode::enter(true);
        let pull_err = ollama_pull("qwen3.5:7b")
            .await
            .expect_err("ollama_pull must refuse process offline mode");
        assert!(
            pull_err.to_string().contains("offline_egress_blocked"),
            "unexpected ollama_pull offline error: {pull_err}"
        );
    }

    #[test]
    fn save_unpack_config_rolls_back_on_trust_registration_failure() {
        let tmp = tempfile::tempdir().unwrap();
        let home_guard = crate::test_support::EnvGuard::capture(&["HOME", "USERPROFILE"]);
        let work_dir = tmp.path().join("work");
        std::fs::create_dir_all(&work_dir).unwrap();
        let _cwd = crate::test_support::CwdGuard::enter(&work_dir);

        // Make `~/.selfware/trusted_repos` a directory so trust registration fails deterministically.
        let broken_home = tmp.path().join("broken_home");
        std::fs::create_dir_all(broken_home.join(".selfware").join("trusted_repos")).unwrap();
        home_guard.set("HOME", &broken_home);
        home_guard.set("USERPROFILE", &broken_home);

        let cfg = Config::default();
        save_unpack_config(&cfg)
            .expect_err("save_unpack_config must fail closed when trust registration fails");
        assert!(
            !work_dir.join("selfware.toml").exists(),
            "failed trust registration must remove newly written selfware.toml"
        );

        let orig = b"# Pre-existing config\nmodel = \"preserve-me\"\n";
        std::fs::write(work_dir.join("selfware.toml"), orig).unwrap();
        save_unpack_config(&cfg)
            .expect_err("save_unpack_config must fail closed and roll back pre-existing config");
        assert_eq!(
            std::fs::read(work_dir.join("selfware.toml")).unwrap(),
            orig,
            "failed trust registration must restore pre-existing selfware.toml byte-for-byte"
        );
        assert!(
            !work_dir.join("selfware.toml.prev.bak").exists(),
            "failed trust registration must remove newly created .prev.bak"
        );
    }

    #[tokio::test]
    async fn offline_mode_permits_scan_only_loopback_discovery_and_skips_mutating_calibration() {
        let _offline = crate::boot::offline_fallback::ScopedProcessOfflineMode::enter(true);

        let listener = std::net::TcpListener::bind("127.0.0.1:0").unwrap();
        let port = listener.local_addr().unwrap().port();
        listener.set_nonblocking(true).unwrap();
        let stop = std::sync::Arc::new(std::sync::atomic::AtomicBool::new(false));
        let stop_bg = std::sync::Arc::clone(&stop);
        let srv_thread = std::thread::spawn(move || {
            use std::io::{BufRead, BufReader, Read, Write};
            while !stop_bg.load(std::sync::atomic::Ordering::Relaxed) {
                match listener.accept() {
                    Ok((stream, _)) => {
                        let _ = stream.set_nonblocking(false);
                        let mut reader = BufReader::new(stream);
                        let mut req_line = String::new();
                        if reader.read_line(&mut req_line).unwrap_or(0) == 0 {
                            continue;
                        }
                        let mut content_len = 0usize;
                        loop {
                            let mut line = String::new();
                            if reader.read_line(&mut line).unwrap_or(0) == 0 || line == "\r\n" {
                                break;
                            }
                            if let Some((k, v)) = line.split_once(':') {
                                if k.eq_ignore_ascii_case("content-length") {
                                    content_len = v.trim().parse().unwrap_or(0);
                                }
                            }
                        }
                        if content_len > 0 {
                            let mut body = vec![0u8; content_len];
                            let _ = reader.read_exact(&mut body);
                        }
                        let body = if req_line.contains("/models") {
                            r#"{"object":"list","data":[{"id":"local-fg","owned_by":"selfware-rust-native","max_model_len":16384}]}"#.to_string()
                        } else {
                            r#"{"id":"cmpl-1","object":"chat.completion","choices":[{"index":0,"message":{"role":"assistant","content":"HELLO_SELFWARE"},"finish_reason":"stop"}]}"#.to_string()
                        };
                        let resp = format!(
                            "HTTP/1.1 200 OK\r\ncontent-type: application/json\r\ncontent-length: {}\r\nconnection: close\r\n\r\n{}",
                            body.len(),
                            body
                        );
                        let mut s = reader.into_inner();
                        let _ = s.write_all(resp.as_bytes());
                    }
                    Err(e) if e.kind() == std::io::ErrorKind::WouldBlock => {
                        std::thread::sleep(std::time::Duration::from_millis(5));
                    }
                    Err(_) => break,
                }
            }
        });

        let discovered = probe_generic(port)
            .await
            .expect("probe_generic must discover 127.0.0.1 loopback server under --offline");
        assert_eq!(discovered.endpoint, format!("http://127.0.0.1:{port}/v1"));

        // 1. Mutating `scan_only == false` still skips immediately under `--offline`.
        let mut cfg_mut = Config::default();
        let ep_mut = discovered.clone();
        let did_mut = auto_calibrate_with_probes(
            &mut cfg_mut,
            false,
            move || {
                let v = vec![ep_mut.clone()];
                async move { v }
            },
            || false,
            |_req, _exp| async { anyhow::bail!("unused") },
        )
        .await
        .unwrap();
        assert!(
            !did_mut,
            "mutating auto_calibrate must skip under --offline"
        );

        // 2. Read-only `scan_only == true` (`--offline unpack --dry-run` / `--scan`) discovers loopback server.
        let mut cfg_scan = Config::default();
        let did_scan = auto_calibrate_with_probes(
            &mut cfg_scan,
            true,
            move || {
                let v = vec![discovered.clone()];
                async move { v }
            },
            || false,
            |_req, _exp| async { anyhow::bail!("unused") },
        )
        .await
        .unwrap();
        assert!(
            did_scan,
            "scan_only unpack must discover loopback server under --offline"
        );
        assert_eq!(cfg_scan.endpoint, format!("http://127.0.0.1:{port}/v1"));

        stop.store(true, std::sync::atomic::Ordering::Relaxed);
        let _ = srv_thread.join();
    }
}
