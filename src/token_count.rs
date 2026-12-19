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
use std::path::{Path, PathBuf};
use std::sync::{Mutex, OnceLock, RwLock};
use tiktoken_rs::{cl100k_base, CoreBPE};
use tokenizers::Tokenizer;
use tracing::{debug, info, warn};

/// Explicit operator opt-in environment variable required before `token_count`
/// may download a missing `tokenizer.json` from Hugging Face. Unset/false by
/// default so token estimation is strictly local-cache-only with zero ambient
/// Hugging Face network egress (`P1 #5b`).
pub const ALLOW_HF_TOKENIZER_DOWNLOAD_ENV: &str = "SELFWARE_ALLOW_HF_TOKENIZER_DOWNLOAD";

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
/// braces/semicolons, unambiguous code keywords/operators, or `>= 2`
/// declaration-level structural code indicators (`SM-4`).
///
/// Common English prose substrings (`"let "`, `"use "`, `"for "`, `"in "`,
/// `"return "`, `"function "`, `"interface "`, `"class "`) are intentionally
/// excluded from unanchored whole-string checks so system prompts and prose
/// are never inflated by `CODE_CALIBRATION_FACTOR`.
fn is_code_shaped(content: &str) -> bool {
    let punctuation = content
        .chars()
        .filter(|c| matches!(c, '{' | '}' | ';'))
        .count();
    if punctuation >= 16 {
        return true;
    }
    const STRONG_CODE_TOKENS: &[&str] = &[
        "fn ",
        "pub fn ",
        "impl ",
        "struct ",
        "enum ",
        "def ",
        "elif ",
        "func ",
        "#include ",
        "::",
        "=>",
        "->",
    ];
    if STRONG_CODE_TOKENS.iter().any(|tok| content.contains(tok)) {
        return true;
    }

    // Multi-indicator fallback (`>= 2` structural code markers) for languages
    // like Python/TypeScript/Java that may define classes/interfaces/imports
    // with fewer than 16 braces/semicolons and without `def ` / `=>`.
    let mut structural_markers = usize::from(punctuation >= 4);
    let mut saw_decl_class_or_iface = false;
    let mut saw_decl_import_or_export = false;
    let mut saw_decl_const_or_pub = false;
    let mut saw_indented_return = false;

    for line in content.lines() {
        let trimmed = line.trim_start();
        if !saw_decl_class_or_iface {
            for prefix in [
                "class ",
                "export class ",
                "public class ",
                "abstract class ",
                "final class ",
                "interface ",
                "export interface ",
                "public interface ",
            ] {
                if let Some(rest) = trimmed.strip_prefix(prefix) {
                    let rest_trim = rest.trim_start();
                    let starts_like_ident = rest_trim
                        .chars()
                        .next()
                        .is_some_and(|c| c.is_ascii_uppercase() || c == '_' || c == '$');
                    if starts_like_ident
                        || trimmed.contains('{')
                        || trimmed.contains(':')
                        || trimmed.contains('<')
                        || trimmed.contains('(')
                    {
                        saw_decl_class_or_iface = true;
                        structural_markers += 1;
                        break;
                    }
                }
            }
        }
        if !saw_decl_import_or_export
            && (trimmed.starts_with("import ")
                || trimmed.starts_with("from ") && trimmed.contains(" import ")
                || trimmed.starts_with("export "))
        {
            saw_decl_import_or_export = true;
            structural_markers += 1;
        }
        if !saw_decl_const_or_pub
            && (trimmed.starts_with("const ")
                || trimmed.starts_with("pub ")
                || trimmed.starts_with("static "))
            && (trimmed.contains('=') || trimmed.contains(':') || trimmed.contains('{'))
        {
            saw_decl_const_or_pub = true;
            structural_markers += 1;
        }
        if !saw_indented_return
            && line.starts_with([' ', '\t'])
            && (trimmed.starts_with("return ")
                || trimmed == "return"
                || trimmed.starts_with("return;"))
        {
            saw_indented_return = true;
            structural_markers += 1;
        }
        if structural_markers >= 2 {
            return true;
        }
    }
    false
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

#[cfg(test)]
thread_local! {
    static TEST_THREAD_CONFIGURED_MODEL: std::cell::RefCell<Option<String>> =
        const { std::cell::RefCell::new(None) };
    static TEST_GLOBAL_MODEL_GUARD_ACTIVE: std::cell::Cell<bool> =
        const { std::cell::Cell::new(false) };
}

/// Record the model name from the already-loaded config so the tokenizer can
/// pick a matching HF tokenizer. If the tokenizer was already initialized with
/// a different model family's repo, this refreshes the active tokenizer and
/// clears all token count caches (`TOKEN_CACHE`, `TOOL_TOKEN_CACHE`, and
/// `RAW_TOOL_TOKEN_CACHE`).
pub fn set_configured_model(model: &str) {
    #[cfg(test)]
    {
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

        if !TEST_GLOBAL_MODEL_GUARD_ACTIVE.with(|c| c.get()) {
            TEST_THREAD_CONFIGURED_MODEL.with(|slot| {
                *slot.borrow_mut() = Some(model.to_string());
            });
            return;
        }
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

#[cfg(test)]
pub(crate) fn snapshot_configured_model_for_test() -> Option<String> {
    TEST_THREAD_CONFIGURED_MODEL.with(|slot| slot.borrow().clone())
}

#[cfg(test)]
pub(crate) fn restore_configured_model_for_test(saved: Option<String>) {
    TEST_THREAD_CONFIGURED_MODEL.with(|slot| {
        *slot.borrow_mut() = saved;
    });
}

/// Resolve the model whose tokenizer we should try to match (`MD #13`).
///
/// Precedence: registered config model first (which already incorporates
/// `SELFWARE_MODEL` and any higher-priority CLI `--model` override), falling
/// back to `SELFWARE_MODEL` only when no configured model has been registered.
fn configured_model_name() -> Option<String> {
    #[cfg(test)]
    {
        if let Some(isolated_model) =
            TEST_ISOLATED_CTX.with(|cell| cell.borrow().as_ref().map(|c| c.model.clone()))
        {
            return isolated_model;
        }
        if !TEST_GLOBAL_MODEL_GUARD_ACTIVE.with(|c| c.get()) {
            if let Some(thread_model) = TEST_THREAD_CONFIGURED_MODEL
                .with(|slot| slot.borrow().clone())
                .filter(|m| !m.trim().is_empty())
            {
                return Some(thread_model);
            }
        }
    }
    CONFIGURED_MODEL
        .read()
        .ok()
        .and_then(|slot| slot.clone())
        .filter(|m| !m.trim().is_empty())
        .or_else(|| {
            std::env::var("SELFWARE_MODEL")
                .ok()
                .map(|m| m.trim().to_string())
                .filter(|m| !m.is_empty())
        })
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
        let state = TokenizerState::shared_for_model(model.as_deref());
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
                            || (hf_tokenizer_download_allowed()
                                && guard
                                    .last_failed_at
                                    .is_none_or(|t| t.elapsed() >= HF_RETRY_COOLDOWN));
                        if !should_retry {
                            return (Some(repo), backend, std::sync::Arc::clone(&guard.state));
                        }
                    }
                }
            }
        }

        let rebuilt = TokenizerState::shared_for_model(model.as_deref());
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

type TokenCacheKey = (TokenizerBackendKey, u128, usize);
type TokenCacheValue = (usize, usize, bool);
type ToolTokenCacheEntry = (String, String, String, usize, bool);
/// Thread-safe cache mapping `(backend_key, sha256_128_hash, byte_len)` -> `(raw_tokens, calibrated_tokens, used_heuristic)`.
static TOKEN_CACHE: OnceLock<RwLock<HashMap<TokenCacheKey, TokenCacheValue>>> = OnceLock::new();
static TOOL_TOKEN_CACHE: OnceLock<
    Mutex<HashMap<(TokenizerBackendKey, u128), ToolTokenCacheEntry>>,
> = OnceLock::new();
static RAW_TOOL_TOKEN_CACHE: OnceLock<
    Mutex<HashMap<(TokenizerBackendKey, u128), ToolTokenCacheEntry>>,
> = OnceLock::new();

fn token_cache() -> &'static RwLock<HashMap<TokenCacheKey, TokenCacheValue>> {
    TOKEN_CACHE.get_or_init(|| RwLock::new(HashMap::with_capacity(MAX_CACHE_ENTRIES)))
}

fn tool_token_cache() -> &'static Mutex<HashMap<(TokenizerBackendKey, u128), ToolTokenCacheEntry>> {
    TOOL_TOKEN_CACHE.get_or_init(|| Mutex::new(HashMap::new()))
}

fn raw_tool_token_cache(
) -> &'static Mutex<HashMap<(TokenizerBackendKey, u128), ToolTokenCacheEntry>> {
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
    if !TEST_GLOBAL_MODEL_GUARD_ACTIVE.with(|c| c.get()) {
        if let Some(thread_model) = TEST_THREAD_CONFIGURED_MODEL
            .with(|slot| slot.borrow().clone())
            .filter(|m| !m.trim().is_empty())
        {
            let state = TokenizerState::shared_for_model(Some(&thread_model));
            return (state.backend_key(), state);
        }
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
        let state = TokenizerState::shared_for_model(initial_model);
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
    prev_guard_active: bool,
    prev_thread_model: Option<String>,
}

#[cfg(test)]
impl ConfiguredModelGuard {
    /// Serialize access to global `CONFIGURED_MODEL` / `SELFWARE_MODEL` state
    /// and restore `CONFIGURED_MODEL` + clear token caches on drop.
    pub(crate) fn hold() -> Self {
        let lock = crate::test_support::state_lock();
        let env = crate::test_support::EnvGuard::capture(&["SELFWARE_MODEL"]);
        let prev_model = CONFIGURED_MODEL.read().ok().and_then(|slot| slot.clone());
        let prev_guard_active = TEST_GLOBAL_MODEL_GUARD_ACTIVE.with(|c| c.replace(true));
        let prev_thread_model = TEST_THREAD_CONFIGURED_MODEL.with(|s| s.borrow_mut().take());
        Self {
            _lock: lock,
            env: Some(env),
            prev_model,
            prev_guard_active,
            prev_thread_model,
        }
    }
}

#[cfg(test)]
impl Drop for ConfiguredModelGuard {
    fn drop(&mut self) {
        let prev_guard_active = self.prev_guard_active;
        let prev_thread_model = self.prev_thread_model.take();
        TEST_GLOBAL_MODEL_GUARD_ACTIVE.with(|c| c.set(prev_guard_active));
        TEST_THREAD_CONFIGURED_MODEL.with(|s| *s.borrow_mut() = prev_thread_model);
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

/// Warm up the embedded `cl100k_base` BPE rank tables once at client startup
/// without performing any Hugging Face filesystem or network lookup.
pub(crate) fn warmup_embedded_bpe() {
    if let Some(bpe) = cl100k_fallback() {
        let _ = bpe.encode_with_special_tokens("warmup");
    }
}

fn env_flag_truthy(name: &str) -> bool {
    std::env::var(name)
        .map(|v| matches!(v.trim(), "1" | "true" | "TRUE" | "yes" | "YES"))
        .unwrap_or(false)
}

fn is_hf_tokenizer_offline() -> bool {
    env_flag_truthy("HF_HUB_OFFLINE")
        || env_flag_truthy("SELFWARE_OFFLINE")
        || crate::boot::offline_fallback::is_process_offline_mode()
}

fn hf_tokenizer_download_allowed() -> bool {
    !is_hf_tokenizer_offline() && env_flag_truthy(ALLOW_HF_TOKENIZER_DOWNLOAD_ENV)
}

fn scrub_url_credentials_for_log(raw_url: &str) -> String {
    if let Ok(mut parsed) = url::Url::parse(raw_url) {
        let _ = parsed.set_username("");
        let _ = parsed.set_password(None);
        parsed.set_query(None);
        parsed.set_fragment(None);
        parsed.to_string()
    } else {
        crate::config::redact_endpoint(raw_url)
    }
}

const MAX_HF_TOKENIZER_DOWNLOAD_BYTES: u64 = 64 * 1024 * 1024;

/// True iff `raw_url` has exact origin `https://huggingface.co` (scheme `https`,
/// host `huggingface.co`, default HTTPS port, and no embedded userinfo) (`MD #12`).
fn is_strict_huggingface_origin(raw_url: &str) -> bool {
    let Ok(parsed) = reqwest::Url::parse(raw_url.trim()) else {
        return false;
    };
    parsed.scheme() == "https"
        && parsed.username().is_empty()
        && parsed.password().is_none()
        && parsed.host_str() == Some("huggingface.co")
        && parsed.port().is_none()
}

/// Resolve `HF_TOKEN` / `HUGGING_FACE_HUB_TOKEN` ONLY when `url` targets the
/// exact `https://huggingface.co` origin (`MD #12`).
fn hf_token_for_tokenizer_url(url: &str) -> Option<String> {
    if !is_strict_huggingface_origin(url) {
        return None;
    }
    std::env::var("HF_TOKEN")
        .ok()
        .map(|t| t.trim().to_string())
        .filter(|t| !t.is_empty())
        .or_else(|| {
            std::env::var("HUGGING_FACE_HUB_TOKEN")
                .ok()
                .map(|t| t.trim().to_string())
                .filter(|t| !t.is_empty())
        })
}

fn fetch_hf_tokenizer_bytes_blocking(url: &str, token: Option<&str>) -> Result<Vec<u8>, String> {
    use std::io::Read;

    crate::boot::offline_fallback::ensure_endpoint_allowed_in_offline_mode(url)
        .map_err(|e| e.to_string())?;
    let initial_parsed =
        reqwest::Url::parse(url).map_err(|e| format!("Invalid HF tokenizer URL: {e}"))?;
    let initial_scheme = initial_parsed.scheme().to_string();
    let is_https = initial_scheme == "https";
    let initial_host = initial_parsed.host_str().unwrap_or("").to_string();
    let initial_port = initial_parsed.port_or_known_default();
    let strict_hf_auth = is_strict_huggingface_origin(url);
    let effective_token = token.filter(|_| strict_hf_auth);

    // Disable cross-origin redirects so an `HF_ENDPOINT` mirror/proxy or
    // cross-host redirect NEVER receives `HF_TOKEN` (`MD #12`).
    let redirect_policy = reqwest::redirect::Policy::custom(move |attempt| {
        if attempt.previous().len() >= 5 {
            return attempt.error("Too many redirects fetching HF tokenizer");
        }
        let next = attempt.url();
        if !next.username().is_empty() || next.password().is_some() {
            return attempt.error("Refused HF tokenizer redirect with embedded credentials");
        }
        if strict_hf_auth && !is_strict_huggingface_origin(next.as_str()) {
            return attempt.error("Refused redirect off https://huggingface.co during authenticated HF tokenizer download");
        }
        if next.scheme() != initial_scheme
            || next.host_str() != Some(initial_host.as_str())
            || next.port_or_known_default() != initial_port
        {
            return attempt.error("Refused cross-origin redirect during HF tokenizer download");
        }
        attempt.follow()
    });

    let mut builder = reqwest::blocking::Client::builder()
        .timeout(std::time::Duration::from_secs(15))
        .redirect(redirect_policy);
    if is_https {
        builder = builder.https_only(true);
    } else {
        builder = builder.no_proxy();
    }
    let client = builder.build().map_err(|e| e.to_string())?;
    let mut req = client.get(url);
    if let Some(tok) = effective_token {
        req = req.bearer_auth(tok);
    }
    let resp = req.send().map_err(|e| e.to_string())?;
    let status = resp.status();
    if !status.is_success() {
        let safe_url = scrub_url_credentials_for_log(url);
        return Err(format!(
            "HTTP {status} fetching HF tokenizer from {safe_url}"
        ));
    }
    let mut bytes = Vec::new();
    resp.take(MAX_HF_TOKENIZER_DOWNLOAD_BYTES + 1)
        .read_to_end(&mut bytes)
        .map_err(|e| e.to_string())?;
    if bytes.len() as u64 > MAX_HF_TOKENIZER_DOWNLOAD_BYTES {
        return Err(format!(
            "HF tokenizer download exceeded {} byte safety cap",
            MAX_HF_TOKENIZER_DOWNLOAD_BYTES
        ));
    }
    Ok(bytes)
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

/// Load `repo`'s `tokenizer.json` strictly from the local HF cache by default
/// (zero ambient network egress). Only downloads from Hugging Face when the
/// operator explicitly opts in via `SELFWARE_ALLOW_HF_TOKENIZER_DOWNLOAD=1`
/// and offline mode is inactive, disclosing the exact `GET` URL via `tracing::info!`.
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
    if is_hf_tokenizer_offline() {
        return Err(format!(
            "HF tokenizer '{repo}' not in local cache and offline mode is enabled"
        ));
    }
    if !env_flag_truthy(ALLOW_HF_TOKENIZER_DOWNLOAD_ENV) {
        return Err(format!(
            "HF tokenizer '{repo}' not found in local HF cache (cache-only default; \
             set {ALLOW_HF_TOKENIZER_DOWNLOAD_ENV}=1 to allow downloading tokenizer.json)"
        ));
    }
    let raw_endpoint = std::env::var("HF_ENDPOINT")
        .ok()
        .map(|s| s.trim().to_string())
        .filter(|s| !s.is_empty())
        .unwrap_or_else(|| crate::boot::hf_hub::DEFAULT_HF_API_BASE.to_string());
    let endpoint =
        crate::boot::hf_hub::validate_hf_api_base(&raw_endpoint).map_err(|e| e.to_string())?;
    let parsed_endpoint =
        reqwest::Url::parse(&endpoint).map_err(|e| format!("Invalid HF_ENDPOINT: {e}"))?;
    if parsed_endpoint.query().is_some() || parsed_endpoint.fragment().is_some() {
        return Err("Refused HF_ENDPOINT containing query parameters or URL fragment".to_string());
    }
    let clean_repo = crate::boot::hf_hub::validate_hf_repo_id(repo).map_err(|e| e.to_string())?;
    let url = format!("{endpoint}/{clean_repo}/resolve/main/tokenizer.json");
    crate::boot::offline_fallback::ensure_endpoint_allowed_in_offline_mode(&url)
        .map_err(|e| e.to_string())?;
    let disclosed_url = scrub_url_credentials_for_log(&url);
    info!(
        url = %disclosed_url,
        repo = repo,
        "GET {} (opt-in HF tokenizer download via {}=1)",
        disclosed_url,
        ALLOW_HF_TOKENIZER_DOWNLOAD_ENV
    );
    let token = hf_token_for_tokenizer_url(&url);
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

static MEMOIZED_HF_STATES: OnceLock<Mutex<HashMap<&'static str, std::sync::Arc<TokenizerState>>>> =
    OnceLock::new();
static MEMOIZED_FALLBACK_STATE: OnceLock<std::sync::Arc<TokenizerState>> = OnceLock::new();

impl TokenizerState {
    fn backend_key(&self) -> TokenizerBackendKey {
        match self {
            TokenizerState::Hf(repo, _) => TokenizerBackendKey::Hf(repo),
            TokenizerState::Tiktoken(_) => TokenizerBackendKey::Cl100k,
            TokenizerState::Heuristic => TokenizerBackendKey::Heuristic,
        }
    }

    /// Return a shared [`TokenizerState`] for `model`, memoizing verified on-disk
    /// Hugging Face `Tokenizer` loads and the `cl100k_base` fallback across the
    /// process so repeated model switches never re-parse multi-MB `tokenizer.json`
    /// files from disk (bypassed when a test installs a custom `hf_loader`).
    fn shared_for_model(model: Option<&str>) -> std::sync::Arc<Self> {
        #[cfg(test)]
        if TEST_ISOLATED_CTX.with(|cell| {
            cell.borrow()
                .as_ref()
                .is_some_and(|ctx| ctx.hf_loader.is_some())
        }) {
            return std::sync::Arc::new(Self::for_model(model));
        }

        if let Some(repo) = model.and_then(hf_tokenizer_repo) {
            let map_lock = MEMOIZED_HF_STATES.get_or_init(|| Mutex::new(HashMap::new()));
            if let Ok(guard) = map_lock.lock() {
                if let Some(existing) = guard.get(repo) {
                    return std::sync::Arc::clone(existing);
                }
            }
            let built = Self::for_model(model);
            if matches!(built, TokenizerState::Hf(_, _)) {
                let arc = std::sync::Arc::new(built);
                if let Ok(mut guard) = map_lock.lock() {
                    let entry = guard
                        .entry(repo)
                        .or_insert_with(|| std::sync::Arc::clone(&arc));
                    return std::sync::Arc::clone(entry);
                }
                return arc;
            }
        }

        std::sync::Arc::clone(MEMOIZED_FALLBACK_STATE.get_or_init(|| {
            std::sync::Arc::new(match cl100k_fallback() {
                Some(bpe) => TokenizerState::Tiktoken(std::sync::Arc::clone(bpe)),
                None => TokenizerState::Heuristic,
            })
        }))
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
    if trimmed.len() < 12
        || !trimmed
            .get(..11)
            .is_some_and(|p| p.eq_ignore_ascii_case("data:image/"))
    {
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
            let is_data_uri = trimmed
                .get(..5)
                .is_some_and(|p| p.eq_ignore_ascii_case("data:"));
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
        let key = (
            backend_key,
            hash_tool_definition(&tool.function.name, &tool.function.description, &schema_str),
        );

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
        let key = (
            backend_key,
            hash_tool_definition(&tool.function.name, &tool.function.description, &schema_str),
        );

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

/// Compute a 128-bit truncated SHA-256 digest of `content` for collision-resistant cache keying (`SM-9`).
fn hash_content(content: &str) -> u128 {
    use sha2::{Digest, Sha256};
    let digest = Sha256::digest(content.as_bytes());
    let mut bytes = [0u8; 16];
    bytes.copy_from_slice(&digest[..16]);
    u128::from_le_bytes(bytes)
}

fn hash_tool_definition(name: &str, description: &str, schema_str: &str) -> u128 {
    use sha2::{Digest, Sha256};
    let mut hasher = Sha256::new();
    hasher.update((name.len() as u64).to_le_bytes());
    hasher.update(name.as_bytes());
    hasher.update((description.len() as u64).to_le_bytes());
    hasher.update(description.as_bytes());
    hasher.update((schema_str.len() as u64).to_le_bytes());
    hasher.update(schema_str.as_bytes());
    let digest = hasher.finalize();
    let mut bytes = [0u8; 16];
    bytes.copy_from_slice(&digest[..16]);
    u128::from_le_bytes(bytes)
}

fn is_cjk_or_astral_codepoint(ch: char) -> bool {
    let cp = ch as u32;
    cp >= 0x1_0000
        || (0x2E80..=0x9FFF).contains(&cp)
        || (0x3400..=0x4DBF).contains(&cp)
        || (0xAC00..=0xD7AF).contains(&cp)
        || (0xF900..=0xFAFF).contains(&cp)
        || (0xFE30..=0xFE4F).contains(&cp)
        || (0xFF00..=0xFFEF).contains(&cp)
}

fn heuristic_estimate(content: &str) -> usize {
    // Heuristic fallback that remains biased toward overestimation for safety (`SM-4`):
    // - ASCII bytes divide by `factor` (3 for `{`/`;` code, 4 for prose);
    // - CJK/Kana/Hangul/Fullwidth BMP characters count >= 1 token each, and 4-byte
    //   Astral codepoints (emoji / CJK Extension B+) count 2 tokens each;
    // - Other multi-byte UTF-8 scripts (Latin-ext/Cyrillic/Arabic) count ceil(bytes / 2).
    let factor = if content.contains('{') || content.contains(';') {
        3
    } else {
        4
    };
    let mut ascii_bytes = 0usize;
    let mut cjk_or_astral_tokens = 0usize;
    let mut other_non_ascii_bytes = 0usize;
    for ch in content.chars() {
        if ch.is_ascii() {
            ascii_bytes += 1;
        } else if is_cjk_or_astral_codepoint(ch) {
            cjk_or_astral_tokens += if (ch as u32) >= 0x1_0000 { 2 } else { 1 };
        } else {
            other_non_ascii_bytes += ch.len_utf8();
        }
    }
    let total = if cjk_or_astral_tokens == 0 && other_non_ascii_bytes == 0 {
        ascii_bytes / factor
    } else {
        ascii_bytes.div_ceil(factor) + cjk_or_astral_tokens + other_non_ascii_bytes.div_ceil(2)
    };
    total.max(1)
}

#[cfg(test)]
#[path = "../tests/unit/token_count/token_count_test.rs"]
mod tests;

#[cfg(test)]
mod cache_only_boundary_tests {
    use super::*;
    use std::io::{Read, Write};
    use std::net::TcpListener;
    use std::sync::atomic::{AtomicBool, AtomicUsize, Ordering};
    use std::sync::Arc;
    use tokenizers::models::wordlevel::WordLevel;
    use tokenizers::pre_tokenizers::whitespace::Whitespace;

    fn synthetic_tokenizer_json() -> String {
        let word_level: WordLevel = serde_json::from_str(
            r#"{"type":"WordLevel","vocab":{"<unk>":0,"alpha":1,"beta":2,"gamma":3},"unk_token":"<unk>"}"#,
        )
        .expect("deserialize synthetic WordLevel model");
        let mut tok = Tokenizer::new(word_level);
        tok.with_pre_tokenizer(Some(Whitespace));
        tok.to_string(false).expect("serialize synthetic tokenizer")
    }

    #[test]
    fn hf_tokenizer_is_cache_only_by_default_and_honors_explicit_opt_in_and_offline_latches() {
        let _model_guard = ConfiguredModelGuard::hold();
        let _env = crate::test_support::EnvGuard::capture(&[
            ALLOW_HF_TOKENIZER_DOWNLOAD_ENV,
            "SELFWARE_OFFLINE",
            "HF_HUB_OFFLINE",
            "HF_HUB_CACHE",
            "HF_HOME",
            "HF_ENDPOINT",
            "HF_TOKEN",
            "HUGGING_FACE_HUB_TOKEN",
        ]);
        TEST_ISOLATED_CTX.with(|cell| *cell.borrow_mut() = None);

        let cache_dir = tempfile::tempdir().unwrap();
        let payload = synthetic_tokenizer_json();
        let listener = TcpListener::bind("127.0.0.1:0").unwrap();
        listener.set_nonblocking(true).unwrap();
        let addr = listener.local_addr().unwrap();
        let hits = Arc::new(AtomicUsize::new(0));
        let stop = Arc::new(AtomicBool::new(false));
        let hits_srv = Arc::clone(&hits);
        let stop_srv = Arc::clone(&stop);
        let payload_srv = payload.clone();

        let srv = std::thread::spawn(move || {
            while !stop_srv.load(Ordering::Relaxed) {
                match listener.accept() {
                    Ok((mut stream, _)) => {
                        hits_srv.fetch_add(1, Ordering::SeqCst);
                        let _ = stream.set_nonblocking(false);
                        let mut buf = [0u8; 2048];
                        let _ = stream.read(&mut buf);
                        let resp = format!(
                            "HTTP/1.1 200 OK\r\nContent-Type: application/json\r\nContent-Length: {}\r\nConnection: close\r\n\r\n{}",
                            payload_srv.len(),
                            payload_srv
                        );
                        let _ = stream.write_all(resp.as_bytes());
                        let _ = stream.flush();
                    }
                    Err(e) if e.kind() == std::io::ErrorKind::WouldBlock => {
                        std::thread::sleep(std::time::Duration::from_millis(5));
                    }
                    Err(_) => break,
                }
            }
        });

        std::env::set_var("HF_HUB_CACHE", cache_dir.path());
        std::env::remove_var("HF_HOME");
        std::env::set_var("HF_ENDPOINT", format!("http://{addr}"));
        std::env::remove_var(ALLOW_HF_TOKENIZER_DOWNLOAD_ENV);
        std::env::remove_var("SELFWARE_OFFLINE");
        std::env::remove_var("HF_HUB_OFFLINE");

        let repo = "Qwen/Qwen2.5-Coder-32B";

        // 1. Default cache-only mode: uncached HF tokenizer makes ZERO outbound requests and falls back cleanly to Cl100k.
        let miss_err = load_hf_tokenizer_quietly(repo)
            .expect_err("default cache-only mode must refuse uncached network fetch");
        assert!(
            miss_err.contains("cache-only default")
                && miss_err.contains(ALLOW_HF_TOKENIZER_DOWNLOAD_ENV),
            "unexpected cache-miss error: {miss_err}"
        );
        assert_eq!(
            hits.load(Ordering::SeqCst),
            0,
            "default cache-only mode must make zero network requests"
        );

        let fallback_state = TokenizerState::for_model(Some("qwen3.5-27b"));
        assert_eq!(fallback_state.backend_key(), TokenizerBackendKey::Cl100k);
        let (fallback_tokens, used_heur) = fallback_state.count_checked("alpha beta gamma");
        assert!(fallback_tokens > 0 && !used_heur);
        assert_eq!(hits.load(Ordering::SeqCst), 0);

        // 2. Offline latches (`SELFWARE_OFFLINE`, `HF_HUB_OFFLINE`, process offline latch) override opt-in with zero egress.
        std::env::set_var(ALLOW_HF_TOKENIZER_DOWNLOAD_ENV, "1");
        std::env::set_var("SELFWARE_OFFLINE", "1");
        assert!(load_hf_tokenizer_quietly(repo)
            .unwrap_err()
            .contains("offline mode"));
        assert_eq!(hits.load(Ordering::SeqCst), 0);
        std::env::remove_var("SELFWARE_OFFLINE");

        std::env::set_var("HF_HUB_OFFLINE", "1");
        assert!(load_hf_tokenizer_quietly(repo)
            .unwrap_err()
            .contains("offline mode"));
        assert_eq!(hits.load(Ordering::SeqCst), 0);
        std::env::remove_var("HF_HUB_OFFLINE");

        {
            let _proc_offline =
                crate::boot::offline_fallback::ScopedProcessOfflineMode::enter(true);
            assert!(load_hf_tokenizer_quietly(repo)
                .unwrap_err()
                .contains("offline mode"));
            assert_eq!(hits.load(Ordering::SeqCst), 0);
        }

        // 3. Explicit opt-in (`SELFWARE_ALLOW_HF_TOKENIZER_DOWNLOAD=1`) with offline disabled fetches once & caches locally.
        let downloaded = load_hf_tokenizer_quietly(repo).expect(
            "explicit SELFWARE_ALLOW_HF_TOKENIZER_DOWNLOAD=1 must fetch and parse tokenizer",
        );
        assert_eq!(hits.load(Ordering::SeqCst), 1);
        assert_eq!(
            downloaded
                .encode("alpha beta gamma", false)
                .unwrap()
                .get_tokens()
                .len(),
            3
        );
        assert!(cached_hf_tokenizer_path(repo).is_some());

        // 4. Subsequent loads resolve strictly from local cache even after unsetting opt-in and enabling offline mode.
        std::env::remove_var(ALLOW_HF_TOKENIZER_DOWNLOAD_ENV);
        std::env::set_var("SELFWARE_OFFLINE", "1");
        let from_cache = load_hf_tokenizer_quietly(repo)
            .expect("cached HF tokenizer must load locally in cache-only & offline mode");
        assert_eq!(
            from_cache
                .encode("alpha beta gamma", false)
                .unwrap()
                .get_tokens()
                .len(),
            3
        );
        assert_eq!(
            hits.load(Ordering::SeqCst),
            1,
            "cached tokenizer load must make zero additional network requests"
        );

        // 5. Credential-bearing mirror URLs are scrubbed before disclosure logging.
        assert_eq!(
            scrub_url_credentials_for_log(
                "https://user:secret_pw@hf.mirror.internal/Qwen/Qwen2.5-Coder-32B/resolve/main/tokenizer.json?token=leak#frag"
            ),
            "https://hf.mirror.internal/Qwen/Qwen2.5-Coder-32B/resolve/main/tokenizer.json"
        );

        stop.store(true, Ordering::Relaxed);
        let _ = srv.join();
    }

    #[test]
    fn md12_hf_token_withheld_from_non_huggingface_endpoints_and_cross_host_redirects_blocked() {
        let _model_guard = ConfiguredModelGuard::hold();
        let _env = crate::test_support::EnvGuard::capture(&[
            ALLOW_HF_TOKENIZER_DOWNLOAD_ENV,
            "SELFWARE_OFFLINE",
            "HF_HUB_OFFLINE",
            "HF_HUB_CACHE",
            "HF_HOME",
            "HF_ENDPOINT",
            "HF_TOKEN",
            "HUGGING_FACE_HUB_TOKEN",
        ]);
        TEST_ISOLATED_CTX.with(|cell| *cell.borrow_mut() = None);

        std::env::set_var("HF_TOKEN", "hf_super_secret_token_alpha");
        std::env::set_var("HUGGING_FACE_HUB_TOKEN", "hf_super_secret_token_beta");
        std::env::set_var(ALLOW_HF_TOKENIZER_DOWNLOAD_ENV, "1");
        std::env::remove_var("SELFWARE_OFFLINE");
        std::env::remove_var("HF_HUB_OFFLINE");

        // 1. Strict origin checks: token attached ONLY to exact `https://huggingface.co` (default port).
        assert_eq!(
            hf_token_for_tokenizer_url(
                "https://huggingface.co/Qwen/Qwen2.5-Coder-32B/resolve/main/tokenizer.json"
            )
            .as_deref(),
            Some("hf_super_secret_token_alpha")
        );
        assert_eq!(
            hf_token_for_tokenizer_url(
                "https://huggingface.co:443/Qwen/Qwen2.5-Coder-32B/resolve/main/tokenizer.json"
            )
            .as_deref(),
            Some("hf_super_secret_token_alpha")
        );
        for non_hf in [
            "https://hf-mirror.com/Qwen/Qwen2.5-Coder-32B/resolve/main/tokenizer.json",
            "https://huggingface.co.evil.example/Qwen/Qwen2.5-Coder-32B/resolve/main/tokenizer.json",
            "https://sub.huggingface.co/Qwen/Qwen2.5-Coder-32B/resolve/main/tokenizer.json",
            "https://huggingface.co:8443/Qwen/Qwen2.5-Coder-32B/resolve/main/tokenizer.json",
            "http://huggingface.co/Qwen/Qwen2.5-Coder-32B/resolve/main/tokenizer.json",
            "https://user:pass@huggingface.co/Qwen/Qwen2.5-Coder-32B/resolve/main/tokenizer.json",
            "http://127.0.0.1:9999/Qwen/Qwen2.5-Coder-32B/resolve/main/tokenizer.json",
        ] {
            assert!(
                hf_token_for_tokenizer_url(non_hf).is_none(),
                "HF_TOKEN must never be attached to {non_hf}"
            );
        }

        // 2. Invalid/SSRF/non-HTTPS/credentialed HF_ENDPOINT values are rejected before egress.
        let cache_dir = tempfile::tempdir().unwrap();
        std::env::set_var("HF_HUB_CACHE", cache_dir.path());
        std::env::remove_var("HF_HOME");
        for bad_endpoint in [
            "http://hf-mirror.example.com",
            "https://user:secret@huggingface.co",
            "http://169.254.169.254",
            "https://10.0.0.1",
            "https://huggingface.co?leak=1",
        ] {
            std::env::set_var("HF_ENDPOINT", bad_endpoint);
            assert!(
                load_hf_tokenizer_quietly("Qwen/Qwen2.5-Coder-32B").is_err(),
                "validate_hf_api_base must reject unsafe HF_ENDPOINT={bad_endpoint}"
            );
        }

        // 3. Loopback `HF_ENDPOINT` override receives ZERO `Authorization` header even with HF_TOKEN set,
        //    and cross-origin redirect to a second listener is blocked before contacting the target.
        let target_listener = TcpListener::bind("127.0.0.1:0").unwrap();
        target_listener.set_nonblocking(true).unwrap();
        let target_addr = target_listener.local_addr().unwrap();
        let target_hits = Arc::new(AtomicUsize::new(0));
        let target_hits_srv = Arc::clone(&target_hits);
        let stop = Arc::new(AtomicBool::new(false));
        let stop_target = Arc::clone(&stop);

        let target_srv = std::thread::spawn(move || {
            while !stop_target.load(Ordering::Relaxed) {
                match target_listener.accept() {
                    Ok((mut s, _)) => {
                        target_hits_srv.fetch_add(1, Ordering::SeqCst);
                        let _ = s.write_all(b"HTTP/1.1 200 OK\r\nContent-Length: 2\r\n\r\n{}");
                    }
                    Err(e) if e.kind() == std::io::ErrorKind::WouldBlock => {
                        std::thread::sleep(std::time::Duration::from_millis(5));
                    }
                    Err(_) => break,
                }
            }
        });

        let mirror_listener = TcpListener::bind("127.0.0.1:0").unwrap();
        let mirror_addr = mirror_listener.local_addr().unwrap();
        let captured_req = Arc::new(std::sync::Mutex::new(String::new()));
        let captured_req_srv = Arc::clone(&captured_req);
        let mirror_srv = std::thread::spawn(move || {
            if let Ok((mut stream, _)) = mirror_listener.accept() {
                let mut buf = [0u8; 4096];
                let n = stream.read(&mut buf).unwrap_or(0);
                *captured_req_srv.lock().unwrap() = String::from_utf8_lossy(&buf[..n]).into_owned();
                let redirect = format!(
                    "HTTP/1.1 302 Found\r\nLocation: http://{target_addr}/tokenizer.json\r\nContent-Length: 0\r\nConnection: close\r\n\r\n"
                );
                let _ = stream.write_all(redirect.as_bytes());
                let _ = stream.flush();
            }
        });

        std::env::set_var("HF_ENDPOINT", format!("http://{mirror_addr}"));
        let redirect_err = load_hf_tokenizer_quietly("Qwen/Qwen2.5-Coder-32B")
            .expect_err("cross-origin redirect must be refused");
        mirror_srv.join().unwrap();
        stop.store(true, Ordering::Relaxed);
        let _ = target_srv.join();

        let req_raw = captured_req.lock().unwrap().clone();
        assert!(
            !req_raw.to_ascii_lowercase().contains("authorization:")
                && !req_raw.contains("hf_super_secret_token_alpha")
                && !req_raw.contains("hf_super_secret_token_beta"),
            "non-huggingface.co HF_ENDPOINT must never receive Authorization / HF_TOKEN: {req_raw}"
        );
        assert!(
            redirect_err.contains("redirect"),
            "expected redirect refusal error, got: {redirect_err}"
        );
        assert_eq!(
            target_hits.load(Ordering::SeqCst),
            0,
            "cross-origin redirect target must receive zero requests"
        );
    }

    #[test]
    fn md13_md14_sm4_sm9_precedence_utf8_image_prose_cjk_and_128bit_cache_key() {
        use crate::api::types::{ContentBlock, ImageUrl, MessageContent};

        // MD #13: registered `--model` beats `SELFWARE_MODEL`.
        {
            let _model_guard = ConfiguredModelGuard::hold();
            TEST_ISOLATED_CTX.with(|cell| *cell.borrow_mut() = None);
            std::env::set_var("SELFWARE_MODEL", "llama-3-8b");
            set_configured_model("qwen2.5-coder-32b");
            assert_eq!(
                configured_model_name().as_deref(),
                Some("qwen2.5-coder-32b")
            );
            assert_eq!(TOKENIZER.active_repo(), Some("Qwen/Qwen2.5-Coder-32B"));
        }

        // MD #14: multi-byte UTF-8 crossing byte 5 or byte 11 in malformed image URLs never panics.
        for malformed in [
            "da🦀ta:image/png;base64,AAAA",
            "data:image🦀/png;base64,AAAA",
            "data:imagé/png;base64,AAAA",
            "🦀🦀🦀🦀",
            "dätä:image/png;base64,AAAA",
        ] {
            assert_eq!(sniff_data_image_dimensions(malformed), None);
            let content = MessageContent::Blocks(vec![ContentBlock::ImageUrl {
                image_url: ImageUrl {
                    url: malformed.to_string(),
                    detail: None,
                    measured_tokens: Some(512),
                },
            }]);
            let (tokens, unmeasured) = estimate_content_image_tokens(&content);
            assert!(tokens > 0);
            assert!(unmeasured <= 1);
        }

        // SM-4: English prose / system prompts containing "let ", "use ", "for ", "in ",
        // "return ", "function ", "interface ", "class " are NOT inflated by 1.10x.
        let system_prose = "You are a careful software engineering assistant. Please let the user \
            know when you use any tool for searching files in this workspace, and return a clear \
            summary of the primary function, user interface behavior, and bug class you reviewed. "
            .repeat(6);
        assert!(
            !is_code_shaped(&system_prose),
            "ordinary English system prompt must not be classified as code"
        );
        {
            let _tok = IsolatedTokenizerGuard::isolate_for_test(None);
            let raw = estimate_raw_content_tokens(&system_prose);
            assert!(raw >= CODE_SHAPE_MIN_TOKENS);
            assert_eq!(estimate_content_tokens(&system_prose), raw);
        }

        // SM-4: CJK and Astral codepoints in heuristic fallback count >= 1 token per codepoint.
        let cjk = "你好世界人工智能模型上下文窗口预算测量验证";
        let cjk_chars = cjk.chars().count();
        assert!(
            heuristic_estimate(cjk) >= cjk_chars,
            "CJK fallback must count >= 1 token per CJK char: got {} for {} chars",
            heuristic_estimate(cjk),
            cjk_chars
        );
        let astral = "🦀🚀🔥✨";
        assert!(
            heuristic_estimate(astral) >= astral.chars().count(),
            "Astral fallback must count >= 1 token per codepoint"
        );

        // SM-9: 128-bit SHA-256 truncated cache key distinguishes strings beyond 64-bit hash space.
        let h1: u128 = hash_content("cache-key-probe-one");
        let h2: u128 = hash_content("cache-key-probe-two");
        assert_ne!(h1, h2);
        assert!(h1 > u128::from(u64::MAX) || h2 > u128::from(u64::MAX));
    }
}
