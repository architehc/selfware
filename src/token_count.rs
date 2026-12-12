//! Shared token counting utilities.
//!
//! Tries to load a Hugging Face tokenizer matching the configured model
//! family, falls back to `tiktoken-rs` cl100k_base as a generic approximation,
//! and finally to a conservative heuristic if tokenizer initialization fails.
//!
//! A per-content hash cache avoids redundant tokenization for repeated strings.
//! The cache is capped at a fixed size and cleared entirely when full
//! (simple eviction that avoids the overhead of an LRU bookkeeping structure).

use std::collections::HashMap;
use std::hash::{Hash, Hasher};
use std::path::{Path, PathBuf};
use std::sync::{Mutex, OnceLock, RwLock};
use tiktoken_rs::{cl100k_base, CoreBPE};
use tokenizers::Tokenizer;
use tracing::{debug, warn};

/// Maximum number of cached token counts before the cache is cleared.
/// Sized to hold a full repository graph scan (files + inline test spans +
/// symbol spans + Compact/Lite tier projections) without mid-scan eviction.
const MAX_CACHE_ENTRIES: usize = 16_384;

/// Measured multiplier applied to tokenizer counts on CODE-SHAPED content.
///
/// The generic tokenizers (cl100k, and the HF fallbacks) systematically
/// UNDER-COUNT code. Measured 2026-09-21 on the production context path:
/// the 350k context cap admitted ~385k actual server tokens (prefill
/// measured at 7.6k tok/s → ~51s against the 60s cliff) — i.e. the
/// estimator ran ~9-10% low and the prefill nearly blew the cap. AGENTS.md
/// rule 4 says measured, not estimated: the factor below is the measured
/// ratio (385/350 ≈ 1.10) applied only where the content demonstrably
/// carries code shape, never to prose. Rounding is upward, so the estimate
/// lands at or above the measured actuals.
const CODE_CALIBRATION_FACTOR: f32 = 1.10;

/// Only meaningful-sized blocks are calibrated: a tiny snippet's relative
/// padding would be noise, and short strings elsewhere in the harness
/// (log lines, tool arguments) should not carry the code inflator.
const CODE_SHAPE_MIN_TOKENS: usize = 64;

/// True when `content` carries code shape rather than prose: a mix of
/// braces/semicolons or a language keyword. The classifier is deliberately
/// permissive in the safe direction — over-inflating prose costs budget
/// headroom, under-inflating code re-opens the measured prefill cliff.
fn is_code_shaped(content: &str) -> bool {
    let punctuation = content
        .chars()
        .filter(|c| matches!(c, '{' | '}' | ';'))
        .count();
    if punctuation >= 16 {
        return true;
    }
    const LANGUAGE_KEYWORDS: &[&str] = &[
        "fn ",
        "def ",
        "impl ",
        "struct ",
        "enum ",
        "class ",
        "interface ",
        "func ",
        "function ",
        "const ",
        "let ",
        "return ",
        "import ",
        "use ",
        "pub ",
        "elif ",
        "=>",
    ];
    LANGUAGE_KEYWORDS.iter().any(|kw| content.contains(kw))
}

/// Apply the measured code-calibration margin to a raw tokenizer count.
/// Prose (and tiny snippets) pass through untouched.
fn apply_code_calibration(count: usize, content: &str) -> usize {
    if count < CODE_SHAPE_MIN_TOKENS || !is_code_shaped(content) {
        return count;
    }
    let calibrated = (count as f32 * CODE_CALIBRATION_FACTOR).ceil() as usize;
    calibrated.max(count)
}

/// Model name registered by the CLI entry point once it has loaded the
/// effective [`Config`](crate::config::Config) (see `set_configured_model`).
/// The tokenizer must never reload the config file itself: a mid-session
/// `Config::load(None)` ignored `--config`/`-c` and printed a spurious
/// `config: <path>` line into the session output (P2-11).
static CONFIGURED_MODEL: RwLock<Option<String>> = RwLock::new(None);

/// Record the model name from the already-loaded config so the tokenizer can
/// pick a matching HF tokenizer. If the tokenizer was already initialized with
/// a different model family's repo, this refreshes the active tokenizer and
/// clears all token count caches (`TOKEN_CACHE`, `TOOL_TOKEN_CACHE`, and
/// `RAW_TOOL_TOKEN_CACHE`).
pub fn set_configured_model(model: &str) {
    #[cfg(test)]
    if TEST_ISOLATED_CTX.with(|cell| {
        let mut borrow = cell.borrow_mut();
        if let Some(ctx) = borrow.as_mut() {
            let changed = ctx.model.as_deref() != Some(model);
            ctx.model = Some(model.to_string());
            if changed {
                ctx.token_cache.clear();
                ctx.tokenizer.reset_retry_cooldown();
            }
            return true;
        }
        false
    }) {
        // Refresh outside `borrow_mut()` because `refresh_if_needed` reads `TEST_ISOLATED_CTX`.
        TEST_ISOLATED_CTX.with(|cell| {
            let tok = cell
                .borrow()
                .as_ref()
                .map(|ctx| std::sync::Arc::clone(&ctx.tokenizer));
            if let Some(tok) = tok {
                tok.refresh_if_needed();
            }
        });
        return;
    }

    let changed = if let Ok(mut slot) = CONFIGURED_MODEL.write() {
        let changed = slot.as_deref() != Some(model);
        *slot = Some(model.to_string());
        changed
    } else {
        false
    };
    if changed {
        clear_all_token_caches();
        if let Some(active) = TOKENIZER.get() {
            active.reset_retry_cooldown();
            active.refresh_if_needed();
        }
    }
}

/// Resolve the model whose tokenizer we should try to match.
/// Precedence: `SELFWARE_MODEL` env var, then the registered config model.
fn configured_model_name() -> Option<String> {
    #[cfg(test)]
    if let Some(isolated_model) =
        TEST_ISOLATED_CTX.with(|cell| cell.borrow().as_ref().map(|c| c.model.clone()))
    {
        return isolated_model;
    }
    std::env::var("SELFWARE_MODEL")
        .ok()
        .or_else(|| CONFIGURED_MODEL.read().ok().and_then(|slot| slot.clone()))
}

/// Identifies the actual tokenizer backend that produced a cached count so a
/// fallback (`cl100k` / `heuristic`) is never cached under a desired HF repo key.
#[derive(Debug, Clone, Copy, PartialEq, Eq, Hash)]
pub(crate) enum TokenizerBackendKey {
    Hf(&'static str),
    Cl100k,
    Heuristic,
}

const HF_RETRY_COOLDOWN: std::time::Duration = std::time::Duration::from_secs(5);

struct ActiveTokenizerSlot {
    desired_repo: Option<&'static str>,
    state: std::sync::Arc<TokenizerState>,
    last_failed_at: Option<std::time::Instant>,
}

struct ActiveTokenizer {
    state: RwLock<ActiveTokenizerSlot>,
}

fn hf_hub_cache_dir() -> Option<PathBuf> {
    if let Some(dir) = std::env::var_os("HF_HUB_CACHE").filter(|v| !v.is_empty()) {
        return Some(PathBuf::from(dir));
    }
    if let Some(hf_home) = std::env::var_os("HF_HOME").filter(|v| !v.is_empty()) {
        return Some(PathBuf::from(hf_home).join("hub"));
    }
    dirs::home_dir().map(|home| home.join(".cache").join("huggingface").join("hub"))
}

fn hf_repo_cache_dir(repo: &str) -> Option<PathBuf> {
    if repo.is_empty() || repo.contains('\0') || repo.contains('\\') || repo.contains("..") {
        return None;
    }
    let root = hf_hub_cache_dir()?;
    Some(root.join(format!("models--{}", repo.replace('/', "--"))))
}

fn is_safe_snapshot_rev(rev: &str) -> bool {
    !rev.is_empty() && !rev.contains('/') && !rev.contains('\\') && rev != "." && rev != ".."
}

fn cached_hf_tokenizer_path(repo: &str) -> Option<PathBuf> {
    let repo_dir = hf_repo_cache_dir(repo)?;
    if let Ok(raw_rev) = std::fs::read_to_string(repo_dir.join("refs").join("main")) {
        let rev = raw_rev.trim();
        if is_safe_snapshot_rev(rev) {
            let candidate = repo_dir.join("snapshots").join(rev).join("tokenizer.json");
            if candidate.is_file() {
                return Some(candidate);
            }
        }
    }
    let snapshots_dir = repo_dir.join("snapshots");
    if let Ok(entries) = std::fs::read_dir(snapshots_dir) {
        for entry in entries.flatten() {
            let candidate = entry.path().join("tokenizer.json");
            if candidate.is_file() {
                return Some(candidate);
            }
        }
    }
    None
}

fn hf_tokenizer_cached_or_mocked(repo: &str) -> bool {
    #[cfg(test)]
    if TEST_ISOLATED_CTX.with(|cell| {
        cell.borrow()
            .as_ref()
            .is_some_and(|ctx| ctx.hf_loader.is_some())
    }) {
        return true;
    }
    cached_hf_tokenizer_path(repo).is_some()
}

impl ActiveTokenizer {
    fn new() -> Self {
        let model = configured_model_name();
        let desired_repo = model.as_deref().and_then(hf_tokenizer_repo);
        let state = std::sync::Arc::new(TokenizerState::for_model(model.as_deref()));
        let last_failed_at = if desired_repo.is_some()
            && !matches!(state.backend_key(), TokenizerBackendKey::Hf(_))
        {
            Some(std::time::Instant::now())
        } else {
            None
        };
        Self {
            state: RwLock::new(ActiveTokenizerSlot {
                desired_repo,
                state,
                last_failed_at,
            }),
        }
    }

    fn reset_retry_cooldown(&self) {
        if let Ok(mut guard) = self.state.write() {
            guard.last_failed_at = None;
        }
    }

    fn current_slot(
        &self,
    ) -> (
        Option<&'static str>,
        TokenizerBackendKey,
        std::sync::Arc<TokenizerState>,
    ) {
        let model = configured_model_name();
        let desired_repo = model.as_deref().and_then(hf_tokenizer_repo);
        if let Ok(guard) = self.state.read() {
            let backend = guard.state.backend_key();
            if guard.desired_repo == desired_repo {
                match desired_repo {
                    None => {
                        return (None, backend, std::sync::Arc::clone(&guard.state));
                    }
                    Some(repo) if backend == TokenizerBackendKey::Hf(repo) => {
                        return (Some(repo), backend, std::sync::Arc::clone(&guard.state));
                    }
                    Some(repo) => {
                        let should_retry = hf_tokenizer_cached_or_mocked(repo)
                            || guard
                                .last_failed_at
                                .is_none_or(|t| t.elapsed() >= HF_RETRY_COOLDOWN);
                        if !should_retry {
                            return (Some(repo), backend, std::sync::Arc::clone(&guard.state));
                        }
                    }
                }
            }
        }

        let rebuilt = std::sync::Arc::new(TokenizerState::for_model(model.as_deref()));
        let new_backend = rebuilt.backend_key();
        let mut should_clear = false;
        if let Ok(mut guard) = self.state.write() {
            should_clear =
                guard.state.backend_key() != new_backend || guard.desired_repo != desired_repo;
            guard.desired_repo = desired_repo;
            guard.state = std::sync::Arc::clone(&rebuilt);
            guard.last_failed_at =
                if desired_repo.is_some() && !matches!(new_backend, TokenizerBackendKey::Hf(_)) {
                    Some(std::time::Instant::now())
                } else {
                    None
                };
        }
        if should_clear {
            clear_all_token_caches();
        }
        (desired_repo, new_backend, rebuilt)
    }

    fn current_backend_and_state(&self) -> (TokenizerBackendKey, std::sync::Arc<TokenizerState>) {
        let (_, backend, state) = self.current_slot();
        (backend, state)
    }

    fn refresh_if_needed(&self) {
        let _ = self.current_slot();
    }

    #[cfg(test)]
    fn count(&self, content: &str) -> usize {
        let (_, state) = self.current_backend_and_state();
        state.count(content)
    }

    #[cfg(test)]
    fn active_repo(&self) -> Option<&'static str> {
        self.current_slot().0
    }

    #[cfg(test)]
    fn active_backend_key(&self) -> TokenizerBackendKey {
        self.current_slot().1
    }
}

// Try to load a tokenizer matching the configured model, fall back to tiktoken
// cl100k_base, and finally to a heuristic. ActiveTokenizer uses a read lock in
// the steady state and transparently rebuilds when `set_configured_model` or
// `SELFWARE_MODEL` switches the target HF tokenizer repo after first use.
static TOKENIZER: OnceLock<ActiveTokenizer> = OnceLock::new();

fn tokenizer() -> &'static ActiveTokenizer {
    TOKENIZER.get_or_init(ActiveTokenizer::new)
}

#[cfg(test)]
trait ActiveTokenizerLockExt {
    fn count(&self, content: &str) -> usize;
    fn active_repo(&self) -> Option<&'static str>;
}

#[cfg(test)]
impl ActiveTokenizerLockExt for OnceLock<ActiveTokenizer> {
    fn count(&self, content: &str) -> usize {
        self.get_or_init(ActiveTokenizer::new).count(content)
    }

    fn active_repo(&self) -> Option<&'static str> {
        self.get_or_init(ActiveTokenizer::new).active_repo()
    }
}

type TokenCacheKey = (TokenizerBackendKey, u64, usize);
type ToolTokenCacheEntry = (String, String, String, usize);
/// Thread-safe cache mapping `(backend_key, content_hash, byte_len)` -> `(raw_tokens, calibrated_tokens)`.
static TOKEN_CACHE: OnceLock<RwLock<HashMap<TokenCacheKey, (usize, usize)>>> = OnceLock::new();
static TOOL_TOKEN_CACHE: OnceLock<Mutex<HashMap<(TokenizerBackendKey, u64), ToolTokenCacheEntry>>> =
    OnceLock::new();
static RAW_TOOL_TOKEN_CACHE: OnceLock<
    Mutex<HashMap<(TokenizerBackendKey, u64), ToolTokenCacheEntry>>,
> = OnceLock::new();

fn token_cache() -> &'static RwLock<HashMap<TokenCacheKey, (usize, usize)>> {
    TOKEN_CACHE.get_or_init(|| RwLock::new(HashMap::with_capacity(MAX_CACHE_ENTRIES)))
}

fn tool_token_cache() -> &'static Mutex<HashMap<(TokenizerBackendKey, u64), ToolTokenCacheEntry>> {
    TOOL_TOKEN_CACHE.get_or_init(|| Mutex::new(HashMap::new()))
}

fn raw_tool_token_cache() -> &'static Mutex<HashMap<(TokenizerBackendKey, u64), ToolTokenCacheEntry>>
{
    RAW_TOOL_TOKEN_CACHE.get_or_init(|| Mutex::new(HashMap::new()))
}

fn clear_all_token_caches() {
    #[cfg(test)]
    if TEST_ISOLATED_CTX.with(|cell| {
        if let Some(ctx) = cell.borrow_mut().as_mut() {
            ctx.token_cache.clear();
            return true;
        }
        false
    }) {
        return;
    }
    if let Some(cache_lock) = TOKEN_CACHE.get() {
        if let Ok(mut cache) = cache_lock.write() {
            cache.clear();
        }
    }
    if let Some(tool_lock) = TOOL_TOKEN_CACHE.get() {
        if let Ok(mut cache) = tool_lock.lock() {
            cache.clear();
        }
    }
    if let Some(raw_tool_lock) = RAW_TOOL_TOKEN_CACHE.get() {
        if let Ok(mut cache) = raw_tool_lock.lock() {
            cache.clear();
        }
    }
}

#[cfg(test)]
type TestHfLoaderFn = std::sync::Arc<dyn Fn(&str) -> Result<Tokenizer, String> + Send + Sync>;

#[cfg(test)]
struct IsolatedTestTokenizerCtx {
    model: Option<String>,
    hf_loader: Option<TestHfLoaderFn>,
    tokenizer: std::sync::Arc<ActiveTokenizer>,
    token_cache: HashMap<TokenCacheKey, (usize, usize)>,
}

#[cfg(test)]
thread_local! {
    static TEST_ISOLATED_CTX: std::cell::RefCell<Option<IsolatedTestTokenizerCtx>> =
        const { std::cell::RefCell::new(None) };
}

static CL100K_FALLBACK: OnceLock<Option<std::sync::Arc<CoreBPE>>> = OnceLock::new();

fn cl100k_fallback() -> Option<&'static std::sync::Arc<CoreBPE>> {
    CL100K_FALLBACK
        .get_or_init(|| match cl100k_base() {
            Ok(bpe) => Some(std::sync::Arc::new(bpe)),
            Err(e) => {
                warn!(
                    "Failed to initialize tiktoken cl100k_base: {}. \
                     Using heuristic token estimate.",
                    e
                );
                None
            }
        })
        .as_ref()
}

fn env_flag_truthy(name: &str) -> bool {
    std::env::var(name)
        .map(|v| matches!(v.trim(), "1" | "true" | "TRUE" | "yes" | "YES"))
        .unwrap_or(false)
}

fn fetch_hf_tokenizer_bytes_blocking(url: &str, token: Option<&str>) -> Result<Vec<u8>, String> {
    let client = reqwest::blocking::Client::builder()
        .timeout(std::time::Duration::from_secs(15))
        .build()
        .map_err(|e| e.to_string())?;
    let mut req = client.get(url);
    if let Some(tok) = token {
        req = req.bearer_auth(tok);
    }
    let resp = req.send().map_err(|e| e.to_string())?;
    let status = resp.status();
    if !status.is_success() {
        return Err(format!("HTTP {status} fetching HF tokenizer from {url}"));
    }
    let bytes = resp.bytes().map_err(|e| e.to_string())?;
    Ok(bytes.to_vec())
}

fn write_atomic_best_effort(target: &Path, bytes: &[u8]) -> std::io::Result<()> {
    let Some(parent) = target.parent() else {
        return Ok(());
    };
    std::fs::create_dir_all(parent)?;
    let pid = std::process::id();
    let nanos = std::time::SystemTime::now()
        .duration_since(std::time::UNIX_EPOCH)
        .map(|d| d.as_nanos())
        .unwrap_or(0);
    let file_name = target.file_name().and_then(|n| n.to_str()).unwrap_or("tmp");
    let tmp_path = parent.join(format!(".{file_name}.tmp.{pid}.{nanos}"));
    std::fs::write(&tmp_path, bytes)?;
    if let Err(err) = std::fs::rename(&tmp_path, target) {
        let _ = std::fs::remove_file(&tmp_path);
        return Err(err);
    }
    Ok(())
}

fn cache_hf_tokenizer_bytes_best_effort(repo: &str, bytes: &[u8]) {
    let Some(repo_dir) = hf_repo_cache_dir(repo) else {
        return;
    };
    let snapshot_file = repo_dir
        .join("snapshots")
        .join("main")
        .join("tokenizer.json");
    if write_atomic_best_effort(&snapshot_file, bytes).is_ok() {
        let ref_file = repo_dir.join("refs").join("main");
        let keep_existing_ref = std::fs::read_to_string(&ref_file)
            .ok()
            .map(|s| s.trim().to_string())
            .filter(|rev| is_safe_snapshot_rev(rev))
            .is_some_and(|rev| {
                repo_dir
                    .join("snapshots")
                    .join(rev)
                    .join("tokenizer.json")
                    .is_file()
            });
        if !keep_existing_ref {
            let _ = write_atomic_best_effort(&ref_file, b"main");
        }
    }
}

/// Fetch (once, then from the local HF cache) and load `repo`'s `tokenizer.json`
/// quietly without drawing any terminal progress bar over the welcome screen.
fn load_hf_tokenizer_quietly(repo: &str) -> Result<Tokenizer, String> {
    #[cfg(test)]
    {
        let loader = TEST_ISOLATED_CTX.with(|cell| {
            cell.borrow()
                .as_ref()
                .and_then(|ctx| ctx.hf_loader.as_ref().map(std::sync::Arc::clone))
        });
        if let Some(loader) = loader {
            return loader(repo);
        }
    }
    if let Some(cached_path) = cached_hf_tokenizer_path(repo) {
        return Tokenizer::from_file(cached_path).map_err(|e| e.to_string());
    }
    if env_flag_truthy("HF_HUB_OFFLINE") || env_flag_truthy("SELFWARE_OFFLINE") {
        return Err(format!(
            "HF tokenizer '{repo}' not in local cache and offline mode is enabled"
        ));
    }
    let endpoint = std::env::var("HF_ENDPOINT")
        .ok()
        .map(|s| s.trim().trim_end_matches('/').to_string())
        .filter(|s| !s.is_empty())
        .unwrap_or_else(|| "https://huggingface.co".to_string());
    let url = format!("{endpoint}/{repo}/resolve/main/tokenizer.json");
    let token = std::env::var("HF_TOKEN")
        .ok()
        .map(|t| t.trim().to_string())
        .filter(|t| !t.is_empty())
        .or_else(|| {
            std::env::var("HUGGING_FACE_HUB_TOKEN")
                .ok()
                .map(|t| t.trim().to_string())
                .filter(|t| !t.is_empty())
        });
    let bytes = if tokio::runtime::Handle::try_current().is_ok() {
        std::thread::spawn(move || fetch_hf_tokenizer_bytes_blocking(&url, token.as_deref()))
            .join()
            .map_err(|_| "HF tokenizer download thread panicked".to_string())??
    } else {
        fetch_hf_tokenizer_bytes_blocking(&url, token.as_deref())?
    };
    let tokenizer = Tokenizer::from_bytes(&bytes).map_err(|e| e.to_string())?;
    cache_hf_tokenizer_bytes_best_effort(repo, &bytes);
    Ok(tokenizer)
}

enum TokenizerState {
    /// HuggingFace tokenizer matched to the configured model family (`(repo_id, tokenizer)`).
    Hf(&'static str, Box<Tokenizer>),
    /// tiktoken cl100k_base — a reasonable generic approximation.
    Tiktoken(std::sync::Arc<CoreBPE>),
    /// Last-resort heuristic when no tokenizer can be loaded.
    Heuristic,
}

impl TokenizerState {
    fn backend_key(&self) -> TokenizerBackendKey {
        match self {
            TokenizerState::Hf(repo, _) => TokenizerBackendKey::Hf(repo),
            TokenizerState::Tiktoken(_) => TokenizerBackendKey::Cl100k,
            TokenizerState::Heuristic => TokenizerBackendKey::Heuristic,
        }
    }

    /// Build a tokenizer state appropriate for the given model name.
    ///
    /// If `model` is `None` or we cannot determine a matching HF tokenizer
    /// repo, we fall back to the tiktoken cl100k_base encoding, which is a
    /// reasonable generic token-count approximation for most modern LLMs.
    /// If that also fails, we use a character-based heuristic.
    ///
    /// This never panics — every fallthrough path produces a usable state.
    fn for_model(model: Option<&str>) -> Self {
        // Try to load a model-specific HF tokenizer when a model name is
        // provided and looks like a HF repo id (contains '/') or a known
        // family prefix.
        if let Some(model) = model {
            if let Some(repo) = hf_tokenizer_repo(model) {
                match load_hf_tokenizer_quietly(repo) {
                    Ok(tokenizer) => {
                        debug!("Loaded HF tokenizer '{}' for model '{}'", repo, model);
                        return TokenizerState::Hf(repo, Box::new(tokenizer));
                    }
                    Err(e) => {
                        debug!(
                            "Could not load HF tokenizer '{}' for model '{}': {}, \
                             falling back to tiktoken cl100k",
                            repo, model, e
                        );
                    }
                }
            } else {
                debug!(
                    "No HF tokenizer repo mapped for model '{}', using cl100k fallback",
                    model
                );
            }
        }

        // Generic fallback: shared tiktoken cl100k_base singleton
        match cl100k_fallback() {
            Some(bpe) => {
                debug!("Using tiktoken cl100k_base tokenizer as fallback");
                TokenizerState::Tiktoken(std::sync::Arc::clone(bpe))
            }
            None => TokenizerState::Heuristic,
        }
    }

    fn count(&self, content: &str) -> usize {
        match self {
            TokenizerState::Hf(_, t) => t
                .encode(content, false)
                .map(|e| e.get_tokens().len())
                .unwrap_or_else(|_| heuristic_estimate(content)),
            TokenizerState::Tiktoken(bpe) => bpe.encode_with_special_tokens(content).len(),
            TokenizerState::Heuristic => heuristic_estimate(content),
        }
    }
}

/// Map a model name to a Hugging Face tokenizer repo id when the family is
/// known. Returns `None` for unrecognized models (caller falls back to
/// cl100k).
fn hf_tokenizer_repo(model: &str) -> Option<&'static str> {
    let lower = model.to_ascii_lowercase();
    if lower.contains("functiongemma")
        || lower == "boot-assistant"
        || lower.starts_with("boot-assistant")
    {
        Some("unsloth/functiongemma-270m-it")
    } else if lower.contains("gemma") {
        Some("unsloth/gemma-3-1b-it")
    } else if lower.contains("qwen") {
        // All Qwen2.5 variants share the same tokenizer vocabulary.
        Some("Qwen/Qwen2.5-Coder-32B")
    } else if lower.contains("gpt-4") || lower.contains("gpt4") {
        Some("Xenova/gpt-4")
    } else if lower.contains("gpt-3.5") || lower.contains("gpt-3") {
        Some("Xenova/gpt-3.5-turbo")
    } else if lower.contains("llama-3")
        || lower.contains("llama3")
        || lower.contains("llama-4")
        || lower.contains("llama4")
    {
        // Llama 3/4 use the 128k tiktoken-based vocabulary rather than the
        // 32k SentencePiece vocabulary of Llama 1/2.
        Some("NousResearch/Meta-Llama-3-8B")
    } else if lower.contains("llama") {
        Some("hf-internal-testing/llama-tokenizer")
    } else if lower.contains("glm") {
        // GLM-4/5 family — use the public GLM-4 tokenizer which is
        // compatible. If this repo is unavailable the caller falls back
        // to cl100k.
        Some("THUDM/glm-4-9b-chat")
    } else if lower.contains("mistral") || lower.contains("mixtral") {
        Some("mistralai/Mistral-7B-v0.1")
    } else if lower.contains("deepseek") {
        Some("deepseek-ai/deepseek-coder-7b-instruct-v1.5")
    } else {
        None
    }
}

/// Estimate token count for content and add a fixed per-message overhead.
#[inline]
pub fn estimate_tokens_with_overhead(content: &str, message_overhead: usize) -> usize {
    estimate_content_tokens(content) + message_overhead
}

/// Default token estimate per image when dimensions are unknown.
/// Based on a 1024×1024 high-detail image: 4 tiles × 170 + 85 = 765.
pub const DEFAULT_IMAGE_TOKEN_ESTIMATE: usize = 765;

/// Estimate tokens for a string (never returns 0).
pub fn estimate_tokens(text: &str) -> usize {
    estimate_content_tokens(text).max(1)
}

/// Estimate the token cost of a single message, including text, images,
/// reasoning content, sender name, tool call ID, and tool calls.
pub fn estimate_message_tokens(msg: &crate::api::types::Message) -> usize {
    let mut total = estimate_tokens_with_overhead(&msg.content.text_all(), 4)
        + msg.content.image_count() * DEFAULT_IMAGE_TOKEN_ESTIMATE;
    if let Some(ref reasoning) = msg.reasoning_content {
        total += estimate_content_tokens(reasoning);
    }
    if let Some(ref name) = msg.name {
        total += estimate_content_tokens(name);
    }
    if let Some(ref tool_call_id) = msg.tool_call_id {
        total += estimate_content_tokens(tool_call_id);
    }
    if let Some(ref tool_calls) = msg.tool_calls {
        for call in tool_calls {
            total += 10; // Overhead per tool call
            total += estimate_content_tokens(&call.id);
            total += estimate_content_tokens(&call.function.name);
            total += estimate_content_tokens(&call.function.arguments);
        }
    }
    total
}

/// Estimate tokens for a list of messages
pub fn estimate_messages_tokens(messages: &[crate::api::types::Message]) -> usize {
    messages.iter().map(estimate_message_tokens).sum()
}

/// Estimate the token count of tool definitions sent via native function calling.
/// vLLM/OpenAI count these as input tokens, so they must be included in budget calculations.
pub fn estimate_tool_definitions_tokens(tools: &[crate::api::types::ToolDefinition]) -> usize {
    let (backend_key, _) = tokenizer().current_backend_and_state();
    let mut total = 0;
    for tool in tools {
        let schema_str = serde_json::to_string(&tool.function.parameters).unwrap_or_default();
        let mut hasher = std::collections::hash_map::DefaultHasher::new();
        tool.function.name.hash(&mut hasher);
        tool.function.description.hash(&mut hasher);
        schema_str.hash(&mut hasher);
        let key = (backend_key, hasher.finish());

        if let Ok(cache) = tool_token_cache().lock() {
            if let Some((n, d, s, cached)) = cache.get(&key) {
                if n == &tool.function.name && d == &tool.function.description && s == &schema_str {
                    total += *cached;
                    continue;
                }
            }
        }

        // Each tool definition has overhead + name + description + parameter schema
        let one = 10
            + estimate_tokens(&tool.function.name)
            + estimate_tokens(&tool.function.description)
            + estimate_tokens(&schema_str);
        if let Ok(mut cache) = tool_token_cache().lock() {
            if cache.len() >= 1024 {
                cache.clear();
            }
            cache.insert(
                key,
                (
                    tool.function.name.clone(),
                    tool.function.description.clone(),
                    schema_str,
                    one,
                ),
            );
        }
        total += one;
    }
    total
}

#[inline]
fn cached_raw_and_calibrated_tokens(content: &str) -> (usize, usize) {
    #[cfg(test)]
    {
        let isolated_tok = TEST_ISOLATED_CTX.with(|cell| {
            cell.borrow()
                .as_ref()
                .map(|ctx| std::sync::Arc::clone(&ctx.tokenizer))
        });
        if let Some(isolated_tok) = isolated_tok {
            let (backend_key, state) = isolated_tok.current_backend_and_state();
            let hash = hash_content(content);
            let len = content.len();
            let key = (backend_key, hash, len);
            if let Some(pair) = TEST_ISOLATED_CTX.with(|cell| {
                cell.borrow()
                    .as_ref()
                    .and_then(|ctx| ctx.token_cache.get(&key).copied())
            }) {
                return pair;
            }
            let raw = state.count(content);
            let calibrated = apply_code_calibration(raw, content);
            let pair = (raw, calibrated);
            TEST_ISOLATED_CTX.with(|cell| {
                if let Some(ctx) = cell.borrow_mut().as_mut() {
                    ctx.token_cache.insert(key, pair);
                }
            });
            return pair;
        }
    }
    let (backend_key, state) = tokenizer().current_backend_and_state();
    let hash = hash_content(content);
    let len = content.len();
    let key = (backend_key, hash, len);

    if let Ok(cache) = token_cache().read() {
        if let Some(&pair) = cache.get(&key) {
            return pair;
        }
    }

    let raw = state.count(content);
    let calibrated = apply_code_calibration(raw, content);
    let pair = (raw, calibrated);

    if let Ok(mut cache) = token_cache().write() {
        if cache.len() >= MAX_CACHE_ENTRIES {
            cache.clear();
        }
        cache.insert(key, pair);
    }
    pair
}

/// Estimate uncalibrated raw BPE tokens for a string without the `1.10x`
/// code-calibration safety multiplier (used before `ContextOverflow` checks).
#[inline]
pub fn estimate_raw_content_tokens(content: &str) -> usize {
    cached_raw_and_calibrated_tokens(content).0
}

/// Estimate uncalibrated raw BPE tokens for a single message.
pub fn estimate_raw_message_tokens(msg: &crate::api::types::Message) -> usize {
    let mut total = estimate_raw_content_tokens(&msg.content.text_all())
        + 4
        + msg.content.image_count() * DEFAULT_IMAGE_TOKEN_ESTIMATE;
    if let Some(ref reasoning) = msg.reasoning_content {
        total += estimate_raw_content_tokens(reasoning);
    }
    if let Some(ref name) = msg.name {
        total += estimate_raw_content_tokens(name);
    }
    if let Some(ref tool_call_id) = msg.tool_call_id {
        total += estimate_raw_content_tokens(tool_call_id);
    }
    if let Some(ref tool_calls) = msg.tool_calls {
        for call in tool_calls {
            total += 10;
            total += estimate_raw_content_tokens(&call.id);
            total += estimate_raw_content_tokens(&call.function.name);
            total += estimate_raw_content_tokens(&call.function.arguments);
        }
    }
    total
}

/// Estimate uncalibrated raw BPE tokens across a message slice.
pub fn estimate_raw_messages_tokens(messages: &[crate::api::types::Message]) -> usize {
    messages.iter().map(estimate_raw_message_tokens).sum()
}

/// Estimate uncalibrated raw BPE tokens across tool definitions.
pub fn estimate_raw_tool_definitions_tokens(tools: &[crate::api::types::ToolDefinition]) -> usize {
    let (backend_key, _) = tokenizer().current_backend_and_state();
    let mut total = 0;
    for tool in tools {
        let schema_str = serde_json::to_string(&tool.function.parameters).unwrap_or_default();
        let mut hasher = std::collections::hash_map::DefaultHasher::new();
        tool.function.name.hash(&mut hasher);
        tool.function.description.hash(&mut hasher);
        schema_str.hash(&mut hasher);
        let key = (backend_key, hasher.finish());

        if let Ok(cache) = raw_tool_token_cache().lock() {
            if let Some((n, d, s, cached)) = cache.get(&key) {
                if n == &tool.function.name && d == &tool.function.description && s == &schema_str {
                    total += *cached;
                    continue;
                }
            }
        }

        let one = 10
            + estimate_raw_content_tokens(&tool.function.name).max(1)
            + estimate_raw_content_tokens(&tool.function.description).max(1)
            + estimate_raw_content_tokens(&schema_str).max(1);
        if let Ok(mut cache) = raw_tool_token_cache().lock() {
            if cache.len() >= 1024 {
                cache.clear();
            }
            cache.insert(
                key,
                (
                    tool.function.name.clone(),
                    tool.function.description.clone(),
                    schema_str,
                    one,
                ),
            );
        }
        total += one;
    }
    total
}

/// Estimate tokens for raw content.
///
/// Results are cached by content hash and byte length to avoid redundant tokenization.
/// Code-shaped content is calibrated up by `CODE_CALIBRATION_FACTOR`
/// (measured 2026-09-21: the generic tokenizers ran ~9% low on code, so a
/// 350k context cap admitted ~385k actual server tokens).
#[inline]
pub fn estimate_content_tokens(content: &str) -> usize {
    cached_raw_and_calibrated_tokens(content).1
}

/// Compute a fast 64-bit hash of the content string for cache keying.
fn hash_content(content: &str) -> u64 {
    let mut hasher = std::collections::hash_map::DefaultHasher::new();
    content.hash(&mut hasher);
    hasher.finish()
}

fn heuristic_estimate(content: &str) -> usize {
    // Heuristic fallback that remains biased toward overestimation for safety.
    let factor = if content.contains('{') || content.contains(';') {
        3
    } else {
        4
    };
    (content.len() / factor).max(1)
}

#[cfg(test)]
#[path = "../tests/unit/token_count/token_count_test.rs"]
mod tests;
