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
    #[cfg(test)]
    fn count(&self, content: &str) -> usize {
        self.get_or_init(ActiveTokenizer::new).count(content)
    }

    fn active_repo(&self) -> Option<&'static str> {
        self.get_or_init(ActiveTokenizer::new).active_repo()
    }
}

type TokenCacheKey = (TokenizerBackendKey, u64, usize);
type TokenCacheValue = (usize, usize, bool);
type ToolTokenCacheEntry = (String, String, String, usize, bool);
/// Thread-safe cache mapping `(backend_key, content_hash, byte_len)` -> `(raw_tokens, calibrated_tokens, used_heuristic)`.
static TOKEN_CACHE: OnceLock<RwLock<HashMap<TokenCacheKey, TokenCacheValue>>> = OnceLock::new();
static TOOL_TOKEN_CACHE: OnceLock<Mutex<HashMap<(TokenizerBackendKey, u64), ToolTokenCacheEntry>>> =
    OnceLock::new();
static RAW_TOOL_TOKEN_CACHE: OnceLock<
    Mutex<HashMap<(TokenizerBackendKey, u64), ToolTokenCacheEntry>>,
> = OnceLock::new();

fn token_cache() -> &'static RwLock<HashMap<TokenCacheKey, TokenCacheValue>> {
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
    token_cache: HashMap<TokenCacheKey, TokenCacheValue>,
}

#[cfg(test)]
thread_local! {
    static TEST_ISOLATED_CTX: std::cell::RefCell<Option<IsolatedTestTokenizerCtx>> =
        const { std::cell::RefCell::new(None) };
}

#[cfg(test)]
fn current_backend_and_state_for_ctx() -> (TokenizerBackendKey, std::sync::Arc<TokenizerState>) {
    let isolated_tok = TEST_ISOLATED_CTX.with(|cell| {
        cell.borrow()
            .as_ref()
            .map(|ctx| std::sync::Arc::clone(&ctx.tokenizer))
    });
    if let Some(isolated_tok) = isolated_tok {
        return isolated_tok.current_backend_and_state();
    }
    tokenizer().current_backend_and_state()
}

#[cfg(not(test))]
fn current_backend_and_state_for_ctx() -> (TokenizerBackendKey, std::sync::Arc<TokenizerState>) {
    tokenizer().current_backend_and_state()
}

#[cfg(test)]
pub(crate) struct IsolatedTokenizerGuard {
    prev: Option<IsolatedTestTokenizerCtx>,
    _not_send: std::marker::PhantomData<*const ()>,
}

#[cfg(test)]
impl IsolatedTokenizerGuard {
    /// Activate a fresh thread-local tokenizer context for the current test
    /// thread and restore any prior context on drop.
    pub(crate) fn isolate_for_test(initial_model: Option<&str>) -> Self {
        let prev = TEST_ISOLATED_CTX.with(|cell| cell.borrow_mut().take());
        let state = std::sync::Arc::new(TokenizerState::for_model(initial_model));
        let desired_repo = initial_model.and_then(hf_tokenizer_repo);
        let last_failed_at = if desired_repo.is_some()
            && !matches!(state.backend_key(), TokenizerBackendKey::Hf(_))
        {
            Some(std::time::Instant::now())
        } else {
            None
        };
        let tokenizer = std::sync::Arc::new(ActiveTokenizer {
            state: RwLock::new(ActiveTokenizerSlot {
                desired_repo,
                state,
                last_failed_at,
            }),
        });
        let ctx = IsolatedTestTokenizerCtx {
            model: initial_model.map(str::to_string),
            hf_loader: None,
            tokenizer,
            token_cache: HashMap::new(),
        };
        TEST_ISOLATED_CTX.with(|cell| {
            *cell.borrow_mut() = Some(ctx);
        });
        Self {
            prev,
            _not_send: std::marker::PhantomData,
        }
    }

    /// Force `TokenizerState::Heuristic` (`chars/N` fallback) on the current
    /// test thread so context-fit tests can verify fail-closed rejection.
    pub(crate) fn isolate_heuristic_for_test() -> Self {
        let prev = TEST_ISOLATED_CTX.with(|cell| cell.borrow_mut().take());
        let tokenizer = std::sync::Arc::new(ActiveTokenizer {
            state: RwLock::new(ActiveTokenizerSlot {
                desired_repo: None,
                state: std::sync::Arc::new(TokenizerState::Heuristic),
                last_failed_at: None,
            }),
        });
        let ctx = IsolatedTestTokenizerCtx {
            model: None,
            hf_loader: None,
            tokenizer,
            token_cache: HashMap::new(),
        };
        TEST_ISOLATED_CTX.with(|cell| {
            *cell.borrow_mut() = Some(ctx);
        });
        Self {
            prev,
            _not_send: std::marker::PhantomData,
        }
    }
}

#[cfg(test)]
impl Drop for IsolatedTokenizerGuard {
    fn drop(&mut self) {
        let prev = self.prev.take();
        TEST_ISOLATED_CTX.with(|cell| {
            *cell.borrow_mut() = prev;
        });
    }
}

#[cfg(test)]
pub(crate) struct ConfiguredModelGuard {
    _lock: crate::test_support::StateLockGuard,
    env: Option<crate::test_support::EnvGuard>,
    prev_model: Option<String>,
}

#[cfg(test)]
impl ConfiguredModelGuard {
    /// Serialize access to global `CONFIGURED_MODEL` / `SELFWARE_MODEL` state
    /// and restore `CONFIGURED_MODEL` + clear token caches on drop.
    pub(crate) fn hold() -> Self {
        let lock = crate::test_support::state_lock();
        let env = crate::test_support::EnvGuard::capture(&["SELFWARE_MODEL"]);
        let prev_model = CONFIGURED_MODEL.read().ok().and_then(|slot| slot.clone());
        Self {
            _lock: lock,
            env: Some(env),
            prev_model,
        }
    }
}

#[cfg(test)]
impl Drop for ConfiguredModelGuard {
    fn drop(&mut self) {
        drop(self.env.take());
        if let Ok(mut slot) = CONFIGURED_MODEL.write() {
            *slot = self.prev_model.take();
        }
        clear_all_token_caches();
        if let Some(active) = TOKENIZER.get() {
            active.reset_retry_cooldown();
            active.refresh_if_needed();
        }
    }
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

    fn count_checked(&self, content: &str) -> (usize, bool) {
        match self {
            TokenizerState::Hf(_, t) => encode_hf_with_cl100k_fallback(
                |s| {
                    t.encode(s, false)
                        .map(|e| e.get_tokens().len())
                        .map_err(|_| ())
                },
                content,
            ),
            TokenizerState::Tiktoken(bpe) => (bpe.encode_with_special_tokens(content).len(), false),
            TokenizerState::Heuristic => (heuristic_estimate(content), true),
        }
    }

    #[cfg(test)]
    fn count(&self, content: &str) -> usize {
        self.count_checked(content).0
    }
}

fn encode_hf_with_cl100k_fallback<F>(encode_fn: F, content: &str) -> (usize, bool)
where
    F: FnOnce(&str) -> Result<usize, ()>,
{
    match encode_fn(content) {
        Ok(tokens) => (tokens, false),
        Err(()) => match cl100k_fallback() {
            Some(bpe) => (bpe.encode_with_special_tokens(content).len(), false),
            None => (heuristic_estimate(content), true),
        },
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

/// Default token estimate per image when dimensions are unknown (per-node fallback only;
/// context-window admission fails closed via [`TokenFitMeasurement::unmeasured_images`]).
/// Based on a 1024×1024 high-detail image: 4 tiles × 170 + 85 = 765.
pub const DEFAULT_IMAGE_TOKEN_ESTIMATE: usize = 765;

/// Checked token measurement for context-window admission (`AGENTS.md` Rule 4).
///
/// Tracks whether any text component used `TokenizerState::Heuristic` (`chars/N`)
/// and whether any image block lacked a measured image-token projection (or valid
/// pixel dimensions on `data:` URIs).
#[derive(Debug, Clone, Copy, Default, PartialEq, Eq)]
pub struct TokenFitMeasurement {
    pub tokens: usize,
    pub used_heuristic_fallback: bool,
    pub unmeasured_images: usize,
}

impl TokenFitMeasurement {
    #[inline]
    pub fn is_measured_for_fit(&self) -> bool {
        !self.used_heuristic_fallback && self.unmeasured_images == 0
    }
}

fn b64_val(b: u8) -> Option<u8> {
    match b {
        b'A'..=b'Z' => Some(b - b'A'),
        b'a'..=b'z' => Some(b - b'a' + 26),
        b'0'..=b'9' => Some(b - b'0' + 52),
        b'+' | b'-' => Some(62),
        b'/' | b'_' => Some(63),
        _ => None,
    }
}

fn decode_base64_prefix(input: &str, max_bytes: usize) -> Option<(Vec<u8>, bool)> {
    let mut out = Vec::with_capacity(max_bytes.min(4096));
    let mut iter = input.bytes().filter(|b| !b.is_ascii_whitespace());
    loop {
        if out.len() >= max_bytes {
            let reached_end = iter.next().is_none();
            return Some((out, reached_end));
        }
        let Some(c0) = iter.next() else {
            return Some((out, true));
        };
        let c1 = iter.next()?;
        let c2 = iter.next()?;
        let c3 = iter.next()?;
        let v0 = b64_val(c0)?;
        let v1 = b64_val(c1)?;
        out.push((v0 << 2) | (v1 >> 4));
        if c2 == b'=' {
            if c3 != b'=' || iter.next().is_some() {
                return None;
            }
            return Some((out, true));
        }
        let v2 = b64_val(c2)?;
        out.push((v1 << 4) | (v2 >> 2));
        if c3 == b'=' {
            if iter.next().is_some() {
                return None;
            }
            return Some((out, true));
        }
        let v3 = b64_val(c3)?;
        out.push((v2 << 6) | v3);
    }
}

fn parse_jpeg_dimensions(bytes: &[u8]) -> Option<(u32, u32)> {
    if bytes.len() < 4 || bytes[0] != 0xFF || bytes[1] != 0xD8 {
        return None;
    }
    let mut pos = 2;
    while pos < bytes.len() {
        if bytes[pos] != 0xFF {
            return None;
        }
        while pos < bytes.len() && bytes[pos] == 0xFF {
            pos += 1;
        }
        if pos >= bytes.len() {
            return None;
        }
        let marker = bytes[pos];
        pos += 1;
        if marker == 0xD9 || marker == 0xDA {
            return None;
        }
        if marker == 0x01 || (0xD0..=0xD8).contains(&marker) {
            continue;
        }
        if pos + 2 > bytes.len() {
            return None;
        }
        let seg_len = usize::from(u16::from_be_bytes([bytes[pos], bytes[pos + 1]]));
        if seg_len < 2 || pos + seg_len > bytes.len() {
            return None;
        }
        let is_sof = matches!(
            marker,
            0xC0..=0xC3 | 0xC5..=0xC7 | 0xC9..=0xCB | 0xCD..=0xCF
        );
        if is_sof {
            if seg_len < 7 {
                return None;
            }
            let h = u32::from(u16::from_be_bytes([bytes[pos + 3], bytes[pos + 4]]));
            let w = u32::from(u16::from_be_bytes([bytes[pos + 5], bytes[pos + 6]]));
            return (w > 0 && h > 0).then_some((w, h));
        }
        pos += seg_len;
    }
    None
}

fn parse_image_dimensions(bytes: &[u8]) -> Option<(u32, u32)> {
    // PNG IHDR
    if bytes.len() >= 24
        && &bytes[0..8] == b"\x89PNG\r\n\x1a\n"
        && u32::from_be_bytes([bytes[8], bytes[9], bytes[10], bytes[11]]) >= 13
        && &bytes[12..16] == b"IHDR"
    {
        let w = u32::from_be_bytes([bytes[16], bytes[17], bytes[18], bytes[19]]);
        let h = u32::from_be_bytes([bytes[20], bytes[21], bytes[22], bytes[23]]);
        return (w > 0 && h > 0).then_some((w, h));
    }
    // GIF87a / GIF89a
    if bytes.len() >= 10 && (&bytes[0..6] == b"GIF87a" || &bytes[0..6] == b"GIF89a") {
        let w = u32::from(u16::from_le_bytes([bytes[6], bytes[7]]));
        let h = u32::from(u16::from_le_bytes([bytes[8], bytes[9]]));
        return (w > 0 && h > 0).then_some((w, h));
    }
    // WebP (VP8 / VP8L / VP8X)
    if bytes.len() >= 25 && &bytes[0..4] == b"RIFF" && &bytes[8..12] == b"WEBP" {
        match &bytes[12..16] {
            b"VP8 " if bytes.len() >= 30 && &bytes[23..26] == b"\x9d\x01\x2a" => {
                let w = u32::from(u16::from_le_bytes([bytes[26], bytes[27]]) & 0x3FFF);
                let h = u32::from(u16::from_le_bytes([bytes[28], bytes[29]]) & 0x3FFF);
                return (w > 0 && h > 0).then_some((w, h));
            }
            b"VP8L" if bytes[20] == 0x2F => {
                let bits = u32::from_le_bytes([bytes[21], bytes[22], bytes[23], bytes[24]]);
                let w = (bits & 0x3FFF) + 1;
                let h = ((bits >> 14) & 0x3FFF) + 1;
                return Some((w, h));
            }
            b"VP8X" if bytes.len() >= 30 => {
                let w = (u32::from(bytes[24])
                    | (u32::from(bytes[25]) << 8)
                    | (u32::from(bytes[26]) << 16))
                    + 1;
                let h = (u32::from(bytes[27])
                    | (u32::from(bytes[28]) << 8)
                    | (u32::from(bytes[29]) << 16))
                    + 1;
                return Some((w, h));
            }
            _ => return None,
        }
    }
    parse_jpeg_dimensions(bytes)
}

/// Sniff `(width, height)` pixel dimensions from a `data:image/...;base64,...` URL.
pub fn sniff_data_image_dimensions(url: &str) -> Option<(u32, u32)> {
    let trimmed = url.trim();
    if trimmed.len() < 12 || !trimmed[..11].eq_ignore_ascii_case("data:image/") {
        return None;
    }
    let (header, payload) = trimmed.split_once(',')?;
    if !header.to_ascii_lowercase().contains(";base64") {
        return None;
    }
    let (prefix, reached_end) = decode_base64_prefix(payload, 4096)?;
    if let Some(dims) = parse_image_dimensions(&prefix) {
        return Some(dims);
    }
    if !reached_end && prefix.starts_with(&[0xFF, 0xD8]) {
        let (full, _) = decode_base64_prefix(payload, 32 * 1024 * 1024)?;
        return parse_jpeg_dimensions(&full);
    }
    None
}

/// Compute vision high-detail tile tokens from measured `(width, height)` (`> 0`):
/// scale down to fit `2048x2048`, then scale shortest side to `768` if both sides `> 768`,
/// then `tiles = ceil(w / 512) * ceil(h / 512)`, `tokens = 85 + 170 * tiles`.
pub fn vision_tile_tokens(width: u32, height: u32) -> Option<usize> {
    if width == 0 || height == 0 {
        return None;
    }
    let (mut w, mut h) = (u64::from(width), u64::from(height));
    let m1 = w.max(h);
    if m1 > 2048 {
        w = ((w * 2048) / m1).max(1);
        h = ((h * 2048) / m1).max(1);
    }
    let m2 = w.min(h);
    if m2 > 768 {
        w = ((w * 768) / m2).max(1);
        h = ((h * 768) / m2).max(1);
    }
    let tiles = w.div_ceil(512).saturating_mul(h.div_ceil(512));
    Some(85usize.saturating_add((tiles as usize).saturating_mul(170)))
}

/// Return vision tile-formula token estimate (`85 + 170 * tiles`) for a
/// `data:image/...;base64,...` URL, or `None` if dimensions cannot be sniffed.
///
/// Used for display/accounting estimation; context-window admission requires an
/// explicit `ImageUrl::measured_tokens` projection (`AGENTS.md` Rule 4).
pub fn measure_image_url_tokens(url: &str) -> Option<usize> {
    let (w, h) = sniff_data_image_dimensions(url)?;
    vision_tile_tokens(w, h)
}

/// Return `(image_tokens, unmeasured_images)` across all image blocks in `content`.
///
/// An `ImageUrl` block satisfies context-window fit (`unmeasured_images == 0`) ONLY
/// when `image_url.measured_tokens` carries `Some(n)` (`n > 0`) AND the URL is
/// valid (for `data:` URIs, `sniff_data_image_dimensions` must succeed with
/// non-zero pixel dimensions). Otherwise `unmeasured_images` is incremented while
/// keeping `vision_tile_tokens` / `DEFAULT_IMAGE_TOKEN_ESTIMATE` as the fallback
/// token estimate for `estimate_message_tokens`.
pub fn estimate_content_image_tokens(
    content: &crate::api::types::MessageContent,
) -> (usize, usize) {
    let crate::api::types::MessageContent::Blocks(blocks) = content else {
        return (0, 0);
    };
    let mut tokens = 0usize;
    let mut unmeasured = 0usize;
    for block in blocks {
        if let crate::api::types::ContentBlock::ImageUrl { image_url } = block {
            let trimmed = image_url.url.trim();
            let is_data_uri = trimmed.len() >= 5 && trimmed[..5].eq_ignore_ascii_case("data:");
            let sniffed_tile_tokens = if is_data_uri {
                measure_image_url_tokens(trimmed)
            } else {
                None
            };
            let valid_url_for_fit = if is_data_uri {
                sniffed_tile_tokens.is_some()
            } else {
                !trimmed.is_empty()
            };
            match image_url.measured_tokens.filter(|&n| n > 0) {
                Some(measured) if valid_url_for_fit => {
                    tokens = tokens.saturating_add(measured);
                }
                _ => {
                    let fallback = sniffed_tile_tokens.unwrap_or(DEFAULT_IMAGE_TOKEN_ESTIMATE);
                    tokens = tokens.saturating_add(fallback);
                    unmeasured += 1;
                }
            }
        }
    }
    (tokens, unmeasured)
}

/// Estimate tokens for a string (never returns 0).
pub fn estimate_tokens(text: &str) -> usize {
    estimate_content_tokens(text).max(1)
}

/// Measure calibrated token cost of a single message for context-fit checks,
/// recording whether `chars/N` heuristic fallback or unmeasured images occurred.
pub fn measure_message_tokens_for_fit(msg: &crate::api::types::Message) -> TokenFitMeasurement {
    let mut used_heuristic = false;
    let (_, text_cal, text_heur) = cached_raw_and_calibrated_tokens(&msg.content.text_all());
    used_heuristic |= text_heur;
    let (img_tokens, unmeasured_images) = estimate_content_image_tokens(&msg.content);
    let mut total = text_cal + 4 + img_tokens;
    if let Some(ref reasoning) = msg.reasoning_content {
        let (_, cal, h) = cached_raw_and_calibrated_tokens(reasoning);
        total += cal;
        used_heuristic |= h;
    }
    if let Some(ref name) = msg.name {
        let (_, cal, h) = cached_raw_and_calibrated_tokens(name);
        total += cal;
        used_heuristic |= h;
    }
    if let Some(ref tool_call_id) = msg.tool_call_id {
        let (_, cal, h) = cached_raw_and_calibrated_tokens(tool_call_id);
        total += cal;
        used_heuristic |= h;
    }
    if let Some(ref tool_calls) = msg.tool_calls {
        for call in tool_calls {
            total += 10;
            let (_, id_cal, h1) = cached_raw_and_calibrated_tokens(&call.id);
            let (_, fn_cal, h2) = cached_raw_and_calibrated_tokens(&call.function.name);
            let (_, arg_cal, h3) = cached_raw_and_calibrated_tokens(&call.function.arguments);
            total += id_cal + fn_cal + arg_cal;
            used_heuristic |= h1 || h2 || h3;
        }
    }
    TokenFitMeasurement {
        tokens: total,
        used_heuristic_fallback: used_heuristic,
        unmeasured_images,
    }
}

/// Measure calibrated tokens across a message slice for context-fit admission.
pub fn measure_messages_tokens_for_fit(
    messages: &[crate::api::types::Message],
) -> TokenFitMeasurement {
    let mut out = TokenFitMeasurement::default();
    for msg in messages {
        let one = measure_message_tokens_for_fit(msg);
        out.tokens = out.tokens.saturating_add(one.tokens);
        out.used_heuristic_fallback |= one.used_heuristic_fallback;
        out.unmeasured_images = out.unmeasured_images.saturating_add(one.unmeasured_images);
    }
    out
}

/// Estimate the token cost of a single message, including text, images,
/// reasoning content, sender name, tool call ID, and tool calls.
pub fn estimate_message_tokens(msg: &crate::api::types::Message) -> usize {
    measure_message_tokens_for_fit(msg).tokens
}

/// Estimate tokens for a list of messages
pub fn estimate_messages_tokens(messages: &[crate::api::types::Message]) -> usize {
    messages.iter().map(estimate_message_tokens).sum()
}

/// Measure calibrated tokens across tool definitions for context-fit checks.
pub fn measure_tool_definitions_tokens_for_fit(
    tools: &[crate::api::types::ToolDefinition],
) -> TokenFitMeasurement {
    let (backend_key, _) = current_backend_and_state_for_ctx();
    let mut total = 0usize;
    let mut used_heuristic = false;
    for tool in tools {
        let schema_str = serde_json::to_string(&tool.function.parameters).unwrap_or_default();
        let mut hasher = std::collections::hash_map::DefaultHasher::new();
        tool.function.name.hash(&mut hasher);
        tool.function.description.hash(&mut hasher);
        schema_str.hash(&mut hasher);
        let key = (backend_key, hasher.finish());

        if let Ok(cache) = tool_token_cache().lock() {
            if let Some((n, d, s, cached, cached_heur)) = cache.get(&key) {
                if n == &tool.function.name && d == &tool.function.description && s == &schema_str {
                    total += *cached;
                    used_heuristic |= *cached_heur;
                    continue;
                }
            }
        }

        let (_, name_cal, h1) = cached_raw_and_calibrated_tokens(&tool.function.name);
        let (_, desc_cal, h2) = cached_raw_and_calibrated_tokens(&tool.function.description);
        let (_, schema_cal, h3) = cached_raw_and_calibrated_tokens(&schema_str);
        let one_heur = h1 || h2 || h3;
        let one = 10 + name_cal.max(1) + desc_cal.max(1) + schema_cal.max(1);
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
                    one_heur,
                ),
            );
        }
        total += one;
        used_heuristic |= one_heur;
    }
    TokenFitMeasurement {
        tokens: total,
        used_heuristic_fallback: used_heuristic,
        unmeasured_images: 0,
    }
}

/// Estimate the token count of tool definitions sent via native function calling.
/// vLLM/OpenAI count these as input tokens, so they must be included in budget calculations.
pub fn estimate_tool_definitions_tokens(tools: &[crate::api::types::ToolDefinition]) -> usize {
    measure_tool_definitions_tokens_for_fit(tools).tokens
}

#[inline]
fn cached_raw_and_calibrated_tokens(content: &str) -> TokenCacheValue {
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
            if let Some(entry) = TEST_ISOLATED_CTX.with(|cell| {
                cell.borrow()
                    .as_ref()
                    .and_then(|ctx| ctx.token_cache.get(&key).copied())
            }) {
                return entry;
            }
            let (raw, used_heuristic) = state.count_checked(content);
            let calibrated = apply_code_calibration(raw, content);
            let entry = (raw, calibrated, used_heuristic);
            TEST_ISOLATED_CTX.with(|cell| {
                if let Some(ctx) = cell.borrow_mut().as_mut() {
                    ctx.token_cache.insert(key, entry);
                }
            });
            return entry;
        }
    }
    let (backend_key, state) = tokenizer().current_backend_and_state();
    let hash = hash_content(content);
    let len = content.len();
    let key = (backend_key, hash, len);

    if let Ok(cache) = token_cache().read() {
        if let Some(&entry) = cache.get(&key) {
            return entry;
        }
    }

    let (raw, used_heuristic) = state.count_checked(content);
    let calibrated = apply_code_calibration(raw, content);
    let entry = (raw, calibrated, used_heuristic);

    if let Ok(mut cache) = token_cache().write() {
        if cache.len() >= MAX_CACHE_ENTRIES {
            cache.clear();
        }
        cache.insert(key, entry);
    }
    entry
}

/// Estimate uncalibrated raw BPE tokens for a string without the `1.10x`
/// code-calibration safety multiplier (used before `ContextOverflow` checks).
#[inline]
pub fn estimate_raw_content_tokens(content: &str) -> usize {
    cached_raw_and_calibrated_tokens(content).0
}

/// Measure uncalibrated raw tokens for a single message for context-fit checks.
pub fn measure_raw_message_tokens_for_fit(msg: &crate::api::types::Message) -> TokenFitMeasurement {
    let mut used_heuristic = false;
    let (text_raw, _, text_heur) = cached_raw_and_calibrated_tokens(&msg.content.text_all());
    used_heuristic |= text_heur;
    let (img_tokens, unmeasured_images) = estimate_content_image_tokens(&msg.content);
    let mut total = text_raw + 4 + img_tokens;
    if let Some(ref reasoning) = msg.reasoning_content {
        let (raw, _, h) = cached_raw_and_calibrated_tokens(reasoning);
        total += raw;
        used_heuristic |= h;
    }
    if let Some(ref name) = msg.name {
        let (raw, _, h) = cached_raw_and_calibrated_tokens(name);
        total += raw;
        used_heuristic |= h;
    }
    if let Some(ref tool_call_id) = msg.tool_call_id {
        let (raw, _, h) = cached_raw_and_calibrated_tokens(tool_call_id);
        total += raw;
        used_heuristic |= h;
    }
    if let Some(ref tool_calls) = msg.tool_calls {
        for call in tool_calls {
            total += 10;
            let (id_raw, _, h1) = cached_raw_and_calibrated_tokens(&call.id);
            let (fn_raw, _, h2) = cached_raw_and_calibrated_tokens(&call.function.name);
            let (arg_raw, _, h3) = cached_raw_and_calibrated_tokens(&call.function.arguments);
            total += id_raw + fn_raw + arg_raw;
            used_heuristic |= h1 || h2 || h3;
        }
    }
    TokenFitMeasurement {
        tokens: total,
        used_heuristic_fallback: used_heuristic,
        unmeasured_images,
    }
}

/// Measure uncalibrated raw tokens across a message slice for context-fit admission.
pub fn measure_raw_messages_tokens_for_fit(
    messages: &[crate::api::types::Message],
) -> TokenFitMeasurement {
    let mut out = TokenFitMeasurement::default();
    for msg in messages {
        let one = measure_raw_message_tokens_for_fit(msg);
        out.tokens = out.tokens.saturating_add(one.tokens);
        out.used_heuristic_fallback |= one.used_heuristic_fallback;
        out.unmeasured_images = out.unmeasured_images.saturating_add(one.unmeasured_images);
    }
    out
}

/// Estimate uncalibrated raw BPE tokens for a single message.
pub fn estimate_raw_message_tokens(msg: &crate::api::types::Message) -> usize {
    measure_raw_message_tokens_for_fit(msg).tokens
}

/// Estimate uncalibrated raw BPE tokens across a message slice.
pub fn estimate_raw_messages_tokens(messages: &[crate::api::types::Message]) -> usize {
    messages.iter().map(estimate_raw_message_tokens).sum()
}

/// Measure uncalibrated raw tokens across tool definitions for context-fit checks.
pub fn measure_raw_tool_definitions_tokens_for_fit(
    tools: &[crate::api::types::ToolDefinition],
) -> TokenFitMeasurement {
    let (backend_key, _) = current_backend_and_state_for_ctx();
    let mut total = 0usize;
    let mut used_heuristic = false;
    for tool in tools {
        let schema_str = serde_json::to_string(&tool.function.parameters).unwrap_or_default();
        let mut hasher = std::collections::hash_map::DefaultHasher::new();
        tool.function.name.hash(&mut hasher);
        tool.function.description.hash(&mut hasher);
        schema_str.hash(&mut hasher);
        let key = (backend_key, hasher.finish());

        if let Ok(cache) = raw_tool_token_cache().lock() {
            if let Some((n, d, s, cached, cached_heur)) = cache.get(&key) {
                if n == &tool.function.name && d == &tool.function.description && s == &schema_str {
                    total += *cached;
                    used_heuristic |= *cached_heur;
                    continue;
                }
            }
        }

        let (name_raw, _, h1) = cached_raw_and_calibrated_tokens(&tool.function.name);
        let (desc_raw, _, h2) = cached_raw_and_calibrated_tokens(&tool.function.description);
        let (schema_raw, _, h3) = cached_raw_and_calibrated_tokens(&schema_str);
        let one_heur = h1 || h2 || h3;
        let one = 10 + name_raw.max(1) + desc_raw.max(1) + schema_raw.max(1);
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
                    one_heur,
                ),
            );
        }
        total += one;
        used_heuristic |= one_heur;
    }
    TokenFitMeasurement {
        tokens: total,
        used_heuristic_fallback: used_heuristic,
        unmeasured_images: 0,
    }
}

/// Estimate uncalibrated raw BPE tokens across tool definitions.
pub fn estimate_raw_tool_definitions_tokens(tools: &[crate::api::types::ToolDefinition]) -> usize {
    measure_raw_tool_definitions_tokens_for_fit(tools).tokens
}

/// Measure `(raw_fit, calibrated_fit)` across messages + optional tool definitions
/// for context-window admission (`AGENTS.md` Rule 4).
pub fn measure_raw_and_calibrated_input_tokens_for_fit(
    messages: &[crate::api::types::Message],
    tools: Option<&[crate::api::types::ToolDefinition]>,
) -> (TokenFitMeasurement, TokenFitMeasurement) {
    let mut raw = measure_raw_messages_tokens_for_fit(messages);
    let mut cal = measure_messages_tokens_for_fit(messages);
    if let Some(tools) = tools {
        let raw_t = measure_raw_tool_definitions_tokens_for_fit(tools);
        let cal_t = measure_tool_definitions_tokens_for_fit(tools);
        raw.tokens = raw.tokens.saturating_add(raw_t.tokens);
        raw.used_heuristic_fallback |= raw_t.used_heuristic_fallback;
        cal.tokens = cal.tokens.saturating_add(cal_t.tokens);
        cal.used_heuristic_fallback |= cal_t.used_heuristic_fallback;
    }
    (raw, cal)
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
