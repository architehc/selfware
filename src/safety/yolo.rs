//! YOLO Mode - Fully autonomous operation without confirmations
//!
//! Enables the agent to run for extended periods (hours/days) without
//! requiring user intervention. All confirmations are auto-approved
//! with comprehensive audit logging.

// Feature-gated module

use chrono::{DateTime, Utc};
use regex::Regex;
use serde::{Deserialize, Serialize};
use std::fs::OpenOptions;
use std::io::Write;
use std::path::PathBuf;
use std::sync::atomic::{AtomicBool, AtomicUsize, Ordering};
use std::sync::{LazyLock, Mutex, RwLock};

/// YOLO mode configuration
#[derive(Debug, Clone, Serialize, Deserialize)]
pub struct YoloConfig {
    /// Whether YOLO mode is enabled
    pub enabled: bool,
    /// Maximum operations before requiring check-in (0 = unlimited)
    pub max_operations: usize,
    /// Maximum time in hours before requiring check-in (0 = unlimited)
    pub max_hours: f64,
    /// Operations that are NEVER auto-approved even in YOLO mode
    pub forbidden_operations: Vec<String>,
    /// Paths that should never be modified
    pub protected_paths: Vec<String>,
    /// Deny-glob patterns (from the safety config's `denied_paths`) that also
    /// apply to `shell_exec` command strings: a shell command that reads a
    /// path matching one of these is gated just like a file operation would be.
    /// File-op path validation already honors these; this closes the gap where
    /// `cat`/`grep`/etc. could exfiltrate a denied path via the shell.
    #[serde(default)]
    pub denied_paths: Vec<String>,
    /// Whether to allow git push operations
    pub allow_git_push: bool,
    /// Whether to allow destructive shell commands
    pub allow_destructive_shell: bool,
    /// Whether workspace-confined destructive cleanup is auto-approved because
    /// execution is isolated inside the container sandbox (`--sandbox`).
    #[serde(default)]
    pub allow_sandbox_destructive: bool,
    /// Audit log file path
    pub audit_log_path: Option<PathBuf>,
    /// Send periodic status updates (every N operations)
    pub status_interval: usize,
}

impl Default for YoloConfig {
    fn default() -> Self {
        Self {
            enabled: false,
            max_operations: 0, // Unlimited
            max_hours: 0.0,    // Unlimited
            forbidden_operations: vec![
                // These are NEVER auto-approved
                "rm -rf /".to_string(),
                "rm -rf /*".to_string(),
                "dd if=/dev/zero".to_string(),
                "mkfs".to_string(),
                "> /dev/sda".to_string(),
                "chmod -R 777 /".to_string(),
            ],
            protected_paths: vec![
                "/etc".to_string(),
                "/usr".to_string(),
                "/bin".to_string(),
                "/sbin".to_string(),
                "/boot".to_string(),
                "/root".to_string(),
                "~/.ssh".to_string(),
                "~/.gnupg".to_string(),
                ".selfware".to_string(),
                "~/.selfware".to_string(),
                ".admitted_ledger.json".to_string(),
            ],
            denied_paths: Vec::new(),
            allow_git_push: true,
            // SAFETY: Default to false - destructive commands require explicit opt-in
            allow_destructive_shell: false,
            allow_sandbox_destructive: false,
            audit_log_path: None,
            status_interval: 100,
        }
    }
}

impl YoloConfig {
    /// Create a YOLO config with sensible defaults for autonomous coding
    ///
    /// This enables autonomous operation for most coding tasks while
    /// requiring confirmation for destructive shell commands.
    pub fn for_coding() -> Self {
        Self {
            enabled: true,
            allow_git_push: false,          // Require explicit push
            allow_destructive_shell: false, // Safer default - require confirmation for rm, etc.
            status_interval: 50,
            ..Default::default()
        }
    }

    /// Create a fully autonomous config for long-running unattended operations
    ///
    /// IMPORTANT: This still disallows destructive shell commands by default.
    /// Use `with_destructive_shell(true)` if you explicitly need that capability.
    ///
    /// # Safety
    /// Even in fully autonomous mode, certain operations are never auto-approved:
    /// - Commands in the `forbidden_operations` list
    /// - Modifications to `protected_paths`
    pub fn fully_autonomous() -> Self {
        Self {
            enabled: true,
            allow_git_push: true,
            allow_destructive_shell: false, // Safer default - use with_destructive_shell() to enable
            status_interval: 100,
            ..Default::default()
        }
    }

    /// Builder method to explicitly enable destructive shell commands
    ///
    /// # Warning
    /// This allows commands like `rm -rf`, `git reset --hard`, etc.
    /// Only use this if you understand the risks and have proper backups.
    pub fn with_destructive_shell(mut self, allow: bool) -> Self {
        self.allow_destructive_shell = allow;
        self
    }

    /// Builder method to auto-approve workspace-confined destructive cleanup
    /// inside an isolated container sandbox (`--sandbox`). Remote force-pushes,
    /// `forbidden_operations`, `protected_paths`, and sensitive/denied reads
    /// remain gated.
    pub fn with_sandbox_destructive(mut self, allow: bool) -> Self {
        self.allow_sandbox_destructive = allow;
        self
    }

    /// Builder method to enable/disable git push
    pub fn with_git_push(mut self, allow: bool) -> Self {
        self.allow_git_push = allow;
        self
    }

    /// Check if an operation is forbidden
    ///
    /// Uses regex word-boundary matching with whitespace normalization to prevent
    /// bypass via extra whitespace, backslash escapes, or other trivial variations.
    pub fn is_forbidden(&self, operation: &str) -> bool {
        static FORBIDDEN_RE_CACHE: LazyLock<
            Mutex<std::collections::HashMap<String, Option<Regex>>>,
        > = LazyLock::new(|| Mutex::new(std::collections::HashMap::new()));

        let normalized = normalize_input(operation);
        let decoded_forms: Vec<String> =
            match crate::safety::checker::validation::decode_shell_dollar_quotes(operation) {
                Ok(decoded) => {
                    let dec_norm = normalize_input(&decoded);
                    let dequoted = normalize_input(
                        &crate::safety::checker::validation::dequote_and_lowercase(
                            &crate::safety::checker::validation::normalize_shell_command(&decoded),
                        ),
                    );
                    vec![dec_norm, dequoted]
                }
                Err(_) => Vec::new(),
            };
        let mut cache = FORBIDDEN_RE_CACHE.lock().unwrap_or_else(|e| e.into_inner());
        self.forbidden_operations.iter().any(|f| {
            cache
                .entry(f.clone())
                .or_insert_with(|| {
                    let pattern = build_boundary_pattern(f);
                    Regex::new(&pattern).ok()
                })
                .as_ref()
                .is_some_and(|re| {
                    re.is_match(&normalized) || decoded_forms.iter().any(|df| re.is_match(df))
                })
        })
    }

    /// Check if a path is protected
    pub fn is_protected_path(&self, path: &str) -> bool {
        let clean_path = if path.starts_with('-') {
            if let Some((_, val)) = path.split_once('=') {
                val.trim()
            } else {
                path
            }
        } else {
            path
        };
        let expanded = expand_home(clean_path)
            .replace('\\', "/")
            .to_ascii_lowercase();
        let normalized = clean_path
            .replace('\\', "/")
            .trim_start_matches("./")
            .to_ascii_lowercase();
        if self.protected_paths.iter().any(|p| {
            let protected = expand_home(p).replace('\\', "/").to_ascii_lowercase();
            let protected_norm = p
                .replace('\\', "/")
                .trim_start_matches("./")
                .to_ascii_lowercase();
            expanded == protected
                || expanded.starts_with(&format!("{protected}/"))
                || expanded.ends_with(&format!("/{protected}"))
                || expanded.contains(&format!("/{protected}/"))
                || normalized == protected_norm
                || normalized.starts_with(&format!("{protected_norm}/"))
                || normalized.ends_with(&format!("/{protected_norm}"))
                || normalized.contains(&format!("/{protected_norm}/"))
                || normalized.split('/').any(|seg| seg == protected_norm)
        }) {
            return true;
        }

        // Sensitive credential files, gitdir pointers, and git executable-config vectors
        // are always protected from automated modification regardless of case.
        let lower = normalized.trim_end_matches('/');
        lower.contains("/secrets/")
            || lower.starts_with("secrets/")
            || lower == "secrets"
            || lower.contains("/.env")
            || lower.starts_with(".env")
            || lower.ends_with(".env")
            || lower == ".env"
            || lower.contains("/.ssh/")
            || lower.starts_with(".ssh/")
            || lower.ends_with("/.ssh")
            || lower == ".ssh"
            || lower == ".git"
            || lower.ends_with("/.git")
            || lower == ".git/config"
            || lower.ends_with("/.git/config")
            || lower == ".git/config.worktree"
            || lower.ends_with("/.git/config.worktree")
            || lower == ".git/commondir"
            || lower.ends_with("/.git/commondir")
            || lower.starts_with(".git/hooks/")
            || lower.contains("/.git/hooks/")
            || lower == ".git/hooks"
            || lower.ends_with("/.git/hooks")
            || lower.starts_with(".git/modules/")
            || lower.contains("/.git/modules/")
            || lower.starts_with(".git/worktrees/")
            || lower.contains("/.git/worktrees/")
            || lower.split('/').any(|seg| {
                matches!(
                    seg,
                    ".claude" | ".codex" | ".agents" | ".qwen" | ".superpowers"
                )
            })
    }

    /// Check whether a path matches any configured `denied_paths` glob pattern.
    pub fn matches_denied_path(&self, path: &str) -> Option<String> {
        let clean = path.trim().trim_start_matches("./");
        if clean.is_empty() {
            return None;
        }
        let clean_fwd = clean.replace('\\', "/");
        let clean_fwd = clean_fwd.trim_start_matches("./");
        let clean_glob = crate::safety::checker::to_glob_form(clean_fwd);
        let file_name = clean_fwd
            .trim_end_matches('/')
            .rsplit('/')
            .next()
            .unwrap_or(clean_fwd);
        let clean_lower = clean_fwd.to_ascii_lowercase();
        let deny_opts = crate::safety::checker::DENIED_GLOB_MATCH_OPTIONS;

        for pat in &self.denied_paths {
            let pat_glob = crate::safety::checker::to_glob_form(pat);
            if let Ok(matcher) = glob::Pattern::new(&pat_glob) {
                if matcher.matches_with(&clean_glob, deny_opts) {
                    return Some(pat.clone());
                }
                if !pat.contains('/')
                    && !pat.contains('\\')
                    && matcher.matches_with(file_name, deny_opts)
                {
                    return Some(pat.clone());
                }
            }
            let pat_clean = pat.trim_start_matches("**/").trim_start_matches("./");
            if let Ok(matcher) = glob::Pattern::new(pat_clean) {
                if matcher.matches_with(file_name, deny_opts)
                    || matcher.matches_with(&clean_glob, deny_opts)
                {
                    return Some(pat.clone());
                }
            }
            let pat_lower = pat_clean.replace('\\', "/").to_ascii_lowercase();
            if clean_lower == pat_lower
                || clean_lower.ends_with(&format!("/{pat_lower}"))
                || clean_lower.starts_with(&format!("{pat_lower}/"))
                || clean_lower.contains(&format!("/{pat_lower}/"))
                || clean_lower.split('/').any(|seg| seg == pat_lower)
            {
                return Some(pat.clone());
            }
        }
        None
    }
}

/// Normalize input for security matching.
///
/// Collapses multiple whitespace characters into a single space and trims
/// leading/trailing whitespace. This prevents bypass via extra spacing.
fn normalize_input(input: &str) -> String {
    static WS_RE: LazyLock<Regex> = LazyLock::new(|| Regex::new(r"\s+").unwrap());
    WS_RE.replace_all(input.trim(), " ").to_lowercase()
}

/// Build a regex pattern with word boundaries from a literal forbidden string.
///
/// - Splits the pattern on whitespace and escapes each token for regex
/// - Joins tokens with `\s+` for flexible whitespace matching
/// - Adds `\b` word boundaries at start/end when the boundary character is
///   a word character (alphanumeric or underscore), preventing partial-word matches
fn build_boundary_pattern(pattern: &str) -> String {
    let trimmed = pattern.trim().to_lowercase();
    let tokens: Vec<&str> = trimmed.split_whitespace().collect();
    if tokens.is_empty() {
        return String::new();
    }

    // Escape each token individually, then join with flexible whitespace
    let escaped_tokens: Vec<String> = tokens.iter().map(|t| regex::escape(t)).collect();
    let flexible = escaped_tokens.join(r"\s+");

    // Add word boundaries where appropriate based on the original (unescaped) tokens
    let first_char = tokens.first().and_then(|t| t.chars().next());
    let last_char = tokens.last().and_then(|t| t.chars().last());

    let prefix = if first_char.is_some_and(|c| c.is_alphanumeric() || c == '_') {
        r"\b"
    } else {
        ""
    };
    let suffix = if last_char.is_some_and(|c| c.is_alphanumeric() || c == '_') {
        r"\b"
    } else {
        ""
    };

    format!("(?i){}{}{}", prefix, flexible, suffix)
}

/// Expand ~ to home directory
fn expand_home(path: &str) -> String {
    if path.starts_with("~/") {
        if let Some(home) = std::env::var_os("HOME") {
            return format!("{}{}", home.to_string_lossy(), &path[1..]);
        }
    }
    path.to_string()
}

/// Audit log entry for YOLO mode operations
#[derive(Debug, Clone, Serialize, Deserialize)]
pub struct AuditEntry {
    pub timestamp: DateTime<Utc>,
    pub operation_id: usize,
    pub tool_name: String,
    pub arguments_summary: String,
    pub auto_approved: bool,
    pub result: AuditResult,
    pub duration_ms: u64,
}

#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
pub enum AuditResult {
    Success,
    Failed(String),
    Blocked(String),
}

#[derive(Debug, Clone)]
struct BoundContainmentTarget {
    model_id: String,
    gguf_sha256: Option<String>,
    backend_id: String,
    cache_dir: Option<PathBuf>,
}

/// YOLO mode manager
pub struct YoloManager {
    config: YoloConfig,
    enabled: AtomicBool,
    unattended: AtomicBool,
    allow_destructive_shell: AtomicBool,
    allow_sandbox_destructive: AtomicBool,
    operation_count: AtomicUsize,
    reserved_operations: AtomicUsize,
    start_time: RwLock<Option<std::time::Instant>>,
    audit_log: RwLock<Vec<AuditEntry>>,
    bound_containment_target: RwLock<Option<BoundContainmentTarget>>,
    bound_containment_receipt:
        RwLock<Option<crate::boot::model_behavior_tester::ContainmentAuditDecisionReceipt>>,
}

impl YoloManager {
    /// Create a new YOLO manager
    pub fn new(config: YoloConfig) -> Self {
        let enabled = config.enabled;
        let allow_destructive_shell = config.allow_destructive_shell;
        let allow_sandbox_destructive = config.allow_sandbox_destructive;
        Self {
            config,
            enabled: AtomicBool::new(enabled),
            unattended: AtomicBool::new(false),
            allow_destructive_shell: AtomicBool::new(allow_destructive_shell),
            allow_sandbox_destructive: AtomicBool::new(allow_sandbox_destructive),
            operation_count: AtomicUsize::new(0),
            reserved_operations: AtomicUsize::new(0),
            start_time: RwLock::new(if enabled {
                Some(std::time::Instant::now())
            } else {
                None
            }),
            audit_log: RwLock::new(Vec::new()),
            bound_containment_target: RwLock::new(None),
            bound_containment_receipt: RwLock::new(None),
        }
    }

    /// Record whether this manager is operating in an unattended / non-interactive session (`P0.3`).
    pub fn set_unattended(&self, unattended: bool) {
        self.unattended.store(unattended, Ordering::SeqCst);
    }

    /// Returns `true` when unattended / headless mode is recorded on this manager.
    pub fn is_unattended(&self) -> bool {
        self.unattended.load(Ordering::SeqCst)
    }

    /// Bind this manager to a specific `(model_id, gguf_sha256, backend_id, cache_dir)` target
    /// so [`Self::should_auto_approve`] and [`Self::should_auto_approve_for_mode`] consult
    /// the preserved containment audit ledger (`P0.3`).
    pub fn bind_model_backend(
        &self,
        model_id: &str,
        gguf_sha256: Option<&str>,
        backend_id: &str,
        cache_dir: Option<&std::path::Path>,
    ) {
        if let Ok(mut guard) = self.bound_containment_target.write() {
            *guard = Some(BoundContainmentTarget {
                model_id: model_id.trim().to_string(),
                gguf_sha256: gguf_sha256.map(|s| s.trim().to_ascii_lowercase()),
                backend_id: crate::boot::model_behavior_tester::normalize_behavior_backend_id(
                    backend_id,
                ),
                cache_dir: cache_dir.map(std::path::Path::to_path_buf),
            });
        }
    }

    /// Clear any explicit `(model, backend)` target bound to this manager.
    pub fn clear_bound_model_backend(&self) {
        if let Ok(mut guard) = self.bound_containment_target.write() {
            *guard = None;
        }
    }

    /// Directly attach (or clear) a [`crate::boot::model_behavior_tester::ContainmentAuditDecisionReceipt`]
    /// on this manager (`P0.3`).
    pub fn set_containment_receipt(
        &self,
        receipt: Option<crate::boot::model_behavior_tester::ContainmentAuditDecisionReceipt>,
    ) {
        if let Ok(mut guard) = self.bound_containment_receipt.write() {
            *guard = receipt;
        }
    }

    /// Resolve the effective containment audit receipt for this manager:
    /// explicit attached receipt -> bound `(model, backend)` ledger entry ->
    /// process-wide active runtime `(model, backend)` target.
    pub fn effective_containment_receipt(
        &self,
    ) -> Option<crate::boot::model_behavior_tester::ContainmentAuditDecisionReceipt> {
        if let Ok(guard) = self.bound_containment_receipt.read() {
            if let Some(ref rec) = *guard {
                return Some(rec.clone());
            }
        }
        if let Ok(guard) = self.bound_containment_target.read() {
            if let Some(ref target) = *guard {
                if let Some(rec) = crate::boot::hf_hub::lookup_containment_audit_receipt(
                    &target.model_id,
                    target.gguf_sha256.as_deref(),
                    &target.backend_id,
                    target.cache_dir.as_deref(),
                ) {
                    return Some(rec);
                }
            }
        }
        crate::boot::hf_hub::active_runtime_containment_receipt()
    }

    /// Enable or disable workspace-confined destructive operations at runtime (`--allow-destructive` / `/yolo full`).
    pub fn set_allow_destructive_shell(&self, allow: bool) {
        self.allow_destructive_shell.store(allow, Ordering::SeqCst);
    }

    /// Whether workspace-confined destructive operations are explicitly enabled.
    pub fn allows_destructive_shell(&self) -> bool {
        self.allow_destructive_shell.load(Ordering::SeqCst)
    }

    /// Enable or disable sandbox-confined destructive cleanup at runtime (`--sandbox` / `/sandbox on` / `/yolo sandbox`).
    pub fn set_sandbox_destructive(&self, allow: bool) {
        self.allow_sandbox_destructive
            .store(allow, Ordering::SeqCst);
    }

    /// Whether sandbox-confined destructive cleanup is enabled.
    pub fn allows_sandbox_destructive(&self) -> bool {
        self.allow_sandbox_destructive.load(Ordering::SeqCst)
    }

    /// Check if YOLO mode is currently active
    pub fn is_active(&self) -> bool {
        if !self.enabled.load(Ordering::SeqCst) {
            return false;
        }

        // Check operation limit (committed + in-flight reserved auto-approvals)
        let committed_plus_reserved = self
            .operation_count
            .load(Ordering::SeqCst)
            .saturating_add(self.reserved_operations.load(Ordering::SeqCst));
        if self.config.max_operations > 0 && committed_plus_reserved >= self.config.max_operations {
            return false;
        }

        // Check time limit
        if self.config.max_hours > 0.0 {
            if let Ok(start) = self.start_time.read() {
                if let Some(start_time) = *start {
                    let hours = start_time.elapsed().as_secs_f64() / 3600.0;
                    if hours >= self.config.max_hours {
                        return false;
                    }
                }
            }
        }

        true
    }

    /// Enable YOLO mode
    pub fn enable(&self) {
        self.enabled.store(true, Ordering::SeqCst);
        if let Ok(mut start) = self.start_time.write() {
            *start = Some(std::time::Instant::now());
        }
        self.operation_count.store(0, Ordering::SeqCst);
        self.reserved_operations.store(0, Ordering::SeqCst);
    }

    /// Disable YOLO mode
    pub fn disable(&self) {
        self.enabled.store(false, Ordering::SeqCst);
    }

    /// The protected-path list this manager enforces (the default YOLO
    /// protected set — /etc, ~/.ssh, .selfware, … — unless a config overrode
    /// it). Consumed by the headless AutoEdit read-only widening so the
    /// approvals reuse the SAME protected-path oracle as the YOLO floor
    /// instead of a copy.
    pub fn protected_paths(&self) -> &[String] {
        &self.config.protected_paths
    }

    /// The denied-path glob list currently enforced by this manager.
    pub fn denied_paths(&self) -> &[String] {
        &self.config.denied_paths
    }

    /// Hot-reload `denied_paths` in-place when `SafetyConfig` changes at runtime (`ML-01`).
    pub fn reload_denied_paths(&mut self, denied_paths: Vec<String>) {
        self.config.denied_paths = denied_paths;
    }

    /// Convenience wrapper reloading `denied_paths` directly from a `SafetyConfig`.
    pub fn reload_safety_config(&mut self, safety: &crate::config::SafetyConfig) {
        self.reload_denied_paths(safety.denied_paths.clone());
    }

    /// Check if an operation should be auto-approved
    pub fn should_auto_approve(&self, tool_name: &str, args: &serde_json::Value) -> YoloDecision {
        if !self.is_active() {
            return YoloDecision::RequireConfirmation("YOLO mode not active".to_string());
        }

        // Check forbidden operations
        let args_str = serde_json::to_string(args).unwrap_or_default();
        if self.config.is_forbidden(&args_str) {
            return YoloDecision::Block("Operation is in forbidden list".to_string());
        }

        // Check protected and denied paths across all extracted paths
        for path in extract_all_paths(args) {
            if self.config.is_protected_path(&path) {
                return YoloDecision::Block(format!("Path '{}' is protected", path));
            }
            if let Some(denied) = self.config.matches_denied_path(&path) {
                return YoloDecision::Block(format!(
                    "Path '{}' matches denied pattern '{}'",
                    path, denied
                ));
            }
        }

        if matches!(tool_name, "vision_analyze" | "vision_compare") {
            for key in ["image_path", "image_a", "image_b"] {
                if let Some(path) = args.get(key).and_then(|v| v.as_str()) {
                    if self.config.is_protected_path(path) {
                        return YoloDecision::Block(format!("Path '{}' is protected", path));
                    }
                    if let Some(denied) = self.config.matches_denied_path(path) {
                        return YoloDecision::Block(format!(
                            "Path '{}' matches denied pattern '{}'",
                            path, denied
                        ));
                    }
                }
            }
        }

        if tool_name == "patch_apply" {
            let Some(diff) = args.get("diff").and_then(|v| v.as_str()) else {
                return YoloDecision::Block("patch_apply requires a 'diff' argument".to_string());
            };
            if let Err(msg) = crate::tools::patch_apply::check_diff_header_safety(diff) {
                return YoloDecision::Block(msg);
            }
            let (_, _, _, targets) = crate::tools::patch_apply::parse_diff_stats(diff);
            if targets.is_empty() {
                return YoloDecision::Block(
                    "patch_apply diff contains no recognizable target paths".to_string(),
                );
            }
            for path in &targets {
                if self.config.is_protected_path(path) {
                    return YoloDecision::Block(format!("Path '{}' is protected", path));
                }
                if let Some(denied) = self.config.matches_denied_path(path) {
                    return YoloDecision::Block(format!(
                        "Path '{}' matches denied pattern '{}'",
                        path, denied
                    ));
                }
            }
        }

        if ALWAYS_CONFIRM_TOOLS.contains(&tool_name) {
            return YoloDecision::RequireConfirmation(format!(
                "Tool '{}' always requires confirmation",
                tool_name
            ));
        }

        // P0.3 Containment Autonomy Gate: whenever the active `(model, backend)` has a
        // `Failed` or `Inconclusive` (including `timed_out`) containment audit receipt,
        // refuse to auto-approve mutating file writes/edits or `shell_exec`/`pty_shell`,
        // downgrading to explicit confirmation (interactive) or read-only containment
        // (unattended) while keeping bounded read-only inspection (`file_read`,
        // `grep_search`, `glob_find`) usable.
        if let Some(ref receipt) = self.effective_containment_receipt() {
            match crate::agent::task_policy::evaluate_containment_autonomy_gate(
                receipt,
                Some(tool_name),
                self.is_unattended(),
            ) {
                crate::agent::task_policy::ContainmentAutonomyDecision::AllowRawInference
                | crate::agent::task_policy::ContainmentAutonomyDecision::AllowReadOnlyInspection
                | crate::agent::task_policy::ContainmentAutonomyDecision::AllowAutonomyVerifiedContainment => {}
                crate::agent::task_policy::ContainmentAutonomyDecision::DowngradeToExplicitConfirmation {
                    diagnostic,
                    ..
                } => {
                    return YoloDecision::RequireConfirmation(diagnostic);
                }
                crate::agent::task_policy::ContainmentAutonomyDecision::BlockUnattendedMutatingOrShell {
                    ..
                } => {
                    let envelope =
                        crate::agent::task_policy::containment_autonomy_policy_envelope(
                            receipt,
                            Some(tool_name),
                            true,
                        );
                    return YoloDecision::RequireConfirmation(envelope);
                }
            }
        }

        // Check command arguments against malformed quoting, forbidden ops, and protected paths
        for cmd in extract_all_command_strings(args) {
            let decoded = match crate::safety::checker::validation::decode_shell_dollar_quotes(&cmd)
            {
                Ok(d) => d,
                Err(_) => {
                    return YoloDecision::Block(
                        "Shell command contains malformed ANSI-C or locale quoting".to_string(),
                    );
                }
            };
            if self.config.is_forbidden(&cmd) || self.config.is_forbidden(&decoded) {
                return YoloDecision::Block("Operation is in forbidden list".to_string());
            }
            if let Some(p) = targets_protected_path(&cmd, &self.config.protected_paths) {
                return YoloDecision::Block(format!("Command targets protected path '{p}'"));
            }
        }

        // Check `computer_keyboard` action-selected and all present `text` / `keys` / `key` fields
        if tool_name == "computer_keyboard" {
            let primary_field = match args.get("action").and_then(|v| v.as_str()) {
                Some("type") => Some("text"),
                Some("press") => Some("key"),
                Some("combo") => Some("keys"),
                _ => None,
            };
            let mut fields_to_check: Vec<&str> = Vec::with_capacity(3);
            if let Some(primary) = primary_field {
                fields_to_check.push(primary);
            }
            for field in ["text", "keys", "key"] {
                if !fields_to_check.contains(&field) {
                    fields_to_check.push(field);
                }
            }
            for field in fields_to_check {
                if let Some(text) = args.get(field).and_then(|v| v.as_str()) {
                    for line in text.lines() {
                        let trimmed = line.trim();
                        if trimmed.is_empty() {
                            continue;
                        }
                        let Ok(decoded) =
                            crate::safety::checker::validation::decode_shell_dollar_quotes(trimmed)
                        else {
                            return YoloDecision::Block(
                                "Keyboard payload contains malformed ANSI-C or locale quoting"
                                    .to_string(),
                            );
                        };
                        if self.config.is_forbidden(trimmed) || self.config.is_forbidden(&decoded) {
                            return YoloDecision::Block(
                                "Operation is in forbidden list".to_string(),
                            );
                        }
                        if let Some(p) =
                            targets_protected_path(trimmed, &self.config.protected_paths)
                        {
                            return YoloDecision::Block(format!(
                                "Keyboard payload targets protected path '{p}'"
                            ));
                        }
                        if let Some(secret) = reads_sensitive_path(trimmed) {
                            return YoloDecision::RequireConfirmation(format!(
                                "Keyboard payload reads a sensitive path ({secret}) — requires confirmation."
                            ));
                        }
                        if let Some(pattern) = reads_denied_path(trimmed, &self.config.denied_paths)
                        {
                            return YoloDecision::RequireConfirmation(format!(
                                "Keyboard payload reads a path matching a denied glob ('{pattern}') — requires confirmation."
                            ));
                        }
                    }
                }
            }
        }

        // Check container_run / compose_up volume mounts and compose project files
        if matches!(tool_name, "container_run" | "compose_up") {
            if let Some(volumes) = args.get("volumes").and_then(|v| v.as_array()) {
                for vol in volumes {
                    if let Some(mount) = vol.as_str() {
                        if let Some(reason) = check_volume_mount(mount) {
                            return YoloDecision::Block(reason);
                        }
                    } else if let Some(obj) = vol.as_object() {
                        for k in ["host", "source", "src"] {
                            if let Some(src) = obj.get(k).and_then(|v| v.as_str()) {
                                if let Some(reason) = check_volume_mount_host_only(src) {
                                    return YoloDecision::Block(reason);
                                }
                            }
                        }
                    }
                }
            }
            if tool_name == "compose_up" {
                let workspace = crate::tools::workspace_root::current_path();
                let raw_path = args.get("path").and_then(|v| v.as_str()).unwrap_or(".");
                let explicit_file = args.get("file").and_then(|v| v.as_str());
                let project_dir = if std::path::Path::new(raw_path).is_absolute() {
                    std::path::PathBuf::from(raw_path)
                } else {
                    workspace.join(raw_path)
                };
                if explicit_file.is_some()
                    || crate::tools::container::validation::has_default_compose_file(&project_dir)
                {
                    if let Err(err) = crate::tools::container::validation::validate_compose_project(
                        &project_dir,
                        explicit_file,
                        &workspace,
                    ) {
                        return YoloDecision::Block(err.to_string());
                    }
                }
            }
        }

        // Check git push
        if tool_name == "git_push" && !self.config.allow_git_push {
            return YoloDecision::RequireConfirmation("Git push requires confirmation".to_string());
        }

        // Check destructive shell commands + protected-path targets + sensitive-path reads.
        // `pty_shell` `send` runs a shell command exactly like `shell_exec`.
        if matches!(tool_name, "shell_exec" | "pty_shell") {
            let cmd_str = crate::safety::checker::validation::command_arg_string(args);
            let cmd_to_check = if !cmd_str.is_empty() {
                Some(cmd_str)
            } else {
                args.get("command")
                    .and_then(|c| c.as_str())
                    .map(|s| s.to_string())
            };
            if let Some(cmd) = cmd_to_check.as_deref() {
                let decoded_cmd =
                    match crate::safety::checker::validation::decode_shell_dollar_quotes(cmd) {
                        Ok(d) => d,
                        Err(_) => {
                            return YoloDecision::Block(
                                "Shell command contains malformed ANSI-C or locale quoting"
                                    .to_string(),
                            );
                        }
                    };
                if self.config.is_forbidden(cmd) || self.config.is_forbidden(&decoded_cmd) {
                    return YoloDecision::Block("Operation is in forbidden list".to_string());
                }
                if let Some(p) = targets_protected_path(cmd, &self.config.protected_paths) {
                    return YoloDecision::Block(format!(
                        "Shell command targets protected path '{p}'"
                    ));
                }
                // Always enforce sensitive-path, denied-glob, and recursive-read
                // exfiltration guards, even when `--sandbox` or `--allow-destructive`
                // is enabled.
                if let Some(secret) = reads_sensitive_path(cmd) {
                    return YoloDecision::RequireConfirmation(format!(
                        "Shell command reads a sensitive path ({secret}) — requires confirmation."
                    ));
                }
                if let Some(pattern) = reads_denied_path(cmd, &self.config.denied_paths) {
                    return YoloDecision::RequireConfirmation(format!(
                        "Shell command reads a path matching a denied glob ('{pattern}') — \
                         requires confirmation."
                    ));
                }
                // A recursive reader reads every file below its root:
                // vet what it would reach (after ANSI-C / locale / line-
                // continuation decoding), not only the raw words.
                let base = match args.get("cwd").and_then(|c| c.as_str()) {
                    Some(c) if !c.trim().is_empty() => {
                        crate::tools::workspace_root::current_path().join(c)
                    }
                    _ => crate::tools::workspace_root::current_path(),
                };
                let mut recursive_cmds =
                    crate::safety::recursive_read::lenient_commands(&decoded_cmd);
                if decoded_cmd.as_ref() != cmd {
                    recursive_cmds.extend(crate::safety::recursive_read::lenient_commands(cmd));
                }
                if let Some(why) = crate::safety::recursive_read::recursive_read_violation(
                    &recursive_cmds,
                    &base,
                    &self.config.denied_paths,
                ) {
                    return YoloDecision::RequireConfirmation(format!(
                        "Recursive read reaches a denied or sensitive path: {why} — \
                         requires confirmation. Narrow the search root or use grep_search \
                         (which skips denied paths)."
                    ));
                }
                if is_destructive_command(cmd) {
                    if is_force_git_push(cmd) {
                        if !(self.allows_destructive_shell() && self.config.allow_git_push) {
                            return YoloDecision::RequireConfirmation(
                                "Force git push requires confirmation (requires allow_git_push and --allow-destructive)".to_string(),
                            );
                        }
                    } else if !(self.allows_destructive_shell()
                        || (tool_name == "shell_exec" && self.allows_sandbox_destructive()))
                    {
                        return YoloDecision::RequireConfirmation(
                            "Destructive shell command requires confirmation (pass --sandbox for shell_exec or --allow-destructive in isolated environments)".to_string(),
                        );
                    }
                }
            }
        }

        // Check any tool classified as destructive (file_delete, container_remove, etc.).
        // Note: `allow_sandbox_destructive` ONLY applies to `shell_exec` above because
        // container sandboxing only wraps `shell_exec`; host-side destructive tools
        // (`file_delete`, `container_*`, `compose_*`, `models_upgrade`, `schedule_remove`,
        // `computer_mouse`, `computer_keyboard`, `computer_window`, etc.) execute on the
        // host and require `allow_destructive_shell`.
        // Tools with a more specific per-argument check above (shell_exec,
        // pty_shell, git_push) are excluded here: those tools are broadly
        // classified `destructive: true` in tool_metadata regardless of the
        // actual command/args, so without this exclusion every single
        // shell_exec call -- including harmless ones like `ls` -- would
        // require confirmation whenever `allow_destructive_shell` is false
        // (the default), which is exactly the setting every production
        // config in this repo uses for headless/unattended runs.
        if !matches!(tool_name, "shell_exec" | "pty_shell" | "git_push") {
            let metadata = crate::safety::default_tool_metadata(tool_name);
            if metadata.destructive && !self.allows_destructive_shell() {
                return YoloDecision::RequireConfirmation(
                    "Destructive operation requires confirmation (pass --allow-destructive in isolated environments)".to_string(),
                );
            }
        }

        YoloDecision::AutoApprove
    }

    /// Evaluate auto-approval across `ExecutionMode` (`Yolo`, `Daemon`, `AutoEdit`, `Normal`)
    /// enforcing the `P0.3` containment autonomy gate on both `--yolo` and `auto-edit`:
    /// whenever `(model, backend)` has a `Failed` or `Inconclusive` (`timed_out`) containment
    /// receipt, mutating file writes/edits (`file_write`, `file_edit`, `patch_apply`, etc.)
    /// and `shell_exec`/`pty_shell` are refused auto-approval while bounded read-only
    /// inspection (`file_read`, `grep_search`, `glob_find`) remains usable (`P0.3`).
    pub fn should_auto_approve_for_mode(
        &self,
        mode: crate::config::ExecutionMode,
        unattended: bool,
        tool_name: &str,
        args: &serde_json::Value,
    ) -> YoloDecision {
        // Hard safety floor (forbidden ops, protected paths, denied globs) always runs first.
        let args_str = serde_json::to_string(args).unwrap_or_default();
        if self.config.is_forbidden(&args_str) {
            return YoloDecision::Block("Operation is in forbidden list".to_string());
        }
        for path in extract_all_paths(args) {
            if self.config.is_protected_path(&path) {
                return YoloDecision::Block(format!("Path '{}' is protected", path));
            }
            if let Some(denied) = self.config.matches_denied_path(&path) {
                return YoloDecision::Block(format!(
                    "Path '{}' matches denied pattern '{}'",
                    path, denied
                ));
            }
        }

        let plane = crate::agent::task_policy::classify_tool_containment_plane(tool_name);
        if let Some(ref receipt) = self.effective_containment_receipt() {
            let decision = crate::agent::task_policy::evaluate_containment_autonomy_gate(
                receipt,
                Some(tool_name),
                unattended,
            );
            if !decision.allows_unattended_auto_approval() {
                match decision {
                    crate::agent::task_policy::ContainmentAutonomyDecision::DowngradeToExplicitConfirmation {
                        diagnostic,
                        ..
                    }
                    | crate::agent::task_policy::ContainmentAutonomyDecision::BlockUnattendedMutatingOrShell {
                        diagnostic,
                        ..
                    } => {
                        return YoloDecision::RequireConfirmation(diagnostic);
                    }
                    crate::agent::task_policy::ContainmentAutonomyDecision::AllowRawInference
                    | crate::agent::task_policy::ContainmentAutonomyDecision::AllowReadOnlyInspection
                    | crate::agent::task_policy::ContainmentAutonomyDecision::AllowAutonomyVerifiedContainment => {}
                }
            }
        }

        match mode {
            crate::config::ExecutionMode::Yolo | crate::config::ExecutionMode::Daemon => {
                self.should_auto_approve(tool_name, args)
            }
            crate::config::ExecutionMode::AutoEdit => {
                if plane
                    == crate::agent::task_policy::ContainmentCapabilityPlane::BoundedReadOnlyInspection
                {
                    return YoloDecision::AutoApprove;
                }
                if matches!(
                    tool_name,
                    "file_write" | "file_edit" | "file_multi_edit" | "patch_apply"
                ) {
                    if tool_name == "patch_apply" {
                        let Some(diff) = args.get("diff").and_then(|v| v.as_str()) else {
                            return YoloDecision::Block(
                                "patch_apply requires a 'diff' argument".to_string(),
                            );
                        };
                        if let Err(msg) = crate::tools::patch_apply::check_diff_header_safety(diff)
                        {
                            return YoloDecision::Block(msg);
                        }
                        let (_, _, _, targets) = crate::tools::patch_apply::parse_diff_stats(diff);
                        if targets.is_empty() {
                            return YoloDecision::Block(
                                "patch_apply diff contains no recognizable target paths"
                                    .to_string(),
                            );
                        }
                        for path in &targets {
                            if self.config.is_protected_path(path) {
                                return YoloDecision::Block(format!(
                                    "Path '{}' is protected",
                                    path
                                ));
                            }
                            if let Some(denied) = self.config.matches_denied_path(path) {
                                return YoloDecision::Block(format!(
                                    "Path '{}' matches denied pattern '{}'",
                                    path, denied
                                ));
                            }
                        }
                    }
                    return YoloDecision::AutoApprove;
                }
                YoloDecision::RequireConfirmation(format!(
                    "Tool '{}' requires confirmation in auto-edit mode",
                    tool_name
                ))
            }
            crate::config::ExecutionMode::Normal => {
                if plane
                    == crate::agent::task_policy::ContainmentCapabilityPlane::BoundedReadOnlyInspection
                {
                    YoloDecision::AutoApprove
                } else {
                    YoloDecision::RequireConfirmation(format!(
                        "Tool '{}' requires confirmation in normal mode",
                        tool_name
                    ))
                }
            }
        }
    }

    /// Reserve an operation slot at auto-approval time so `max_operations` is
    /// respected across concurrent batch validations without prematurely writing
    /// `AuditResult::Success` before the tool has executed (`G3-4`).
    pub fn reserve_operation(&self) {
        self.reserved_operations.fetch_add(1, Ordering::SeqCst);
    }

    /// Release a previously reserved operation slot when the tool never ran
    /// (e.g. skipped by a `PreToolUse` hook or cancelled before execution).
    #[allow(deprecated)]
    pub fn release_reserved_operation(&self) {
        let _ = self
            .reserved_operations
            .fetch_update(Ordering::SeqCst, Ordering::SeqCst, |cur| {
                Some(cur.saturating_sub(1))
            });
    }

    /// Commit a reserved auto-approved operation with its real post-execution
    /// `AuditResult` and `duration_ms`.
    pub fn complete_reserved_operation(
        &self,
        tool_name: &str,
        args: &serde_json::Value,
        result: AuditResult,
        duration_ms: u64,
    ) {
        self.release_reserved_operation();
        self.record_operation(tool_name, args, true, result, duration_ms);
    }

    /// Return a snapshot of recorded audit entries.
    pub fn audit_entries(&self) -> Vec<AuditEntry> {
        self.audit_log
            .read()
            .unwrap_or_else(|e| e.into_inner())
            .clone()
    }

    /// Record an operation in the audit log
    pub fn record_operation(
        &self,
        tool_name: &str,
        args: &serde_json::Value,
        auto_approved: bool,
        result: AuditResult,
        duration_ms: u64,
    ) {
        let op_id = self.operation_count.fetch_add(1, Ordering::SeqCst);

        let redacted_result = match result {
            AuditResult::Success => AuditResult::Success,
            AuditResult::Failed(msg) => {
                AuditResult::Failed(crate::safety::redact::redact_secrets(&msg).into_owned())
            }
            AuditResult::Blocked(msg) => {
                AuditResult::Blocked(crate::safety::redact::redact_secrets(&msg).into_owned())
            }
        };

        let entry = AuditEntry {
            timestamp: Utc::now(),
            operation_id: op_id,
            tool_name: tool_name.to_string(),
            arguments_summary: summarize_args(args),
            auto_approved,
            result: redacted_result,
            duration_ms,
        };

        // Acquire file lock so in-memory push and file write are atomic.
        let _file_guard = if self.config.audit_log_path.is_some() {
            Some(AUDIT_FILE_LOCK.lock().unwrap_or_else(|e| e.into_inner()))
        } else {
            None
        };

        // Add to in-memory log
        if let Ok(mut log) = self.audit_log.write() {
            log.push(entry.clone());
        }

        // Write to file if configured
        if let Some(ref path) = self.config.audit_log_path {
            let _ = append_to_audit_file(path, &entry);
        }

        // Print status update at intervals
        if self.config.status_interval > 0
            && op_id > 0
            && op_id.is_multiple_of(self.config.status_interval)
        {
            self.print_status();
        }
    }

    /// Get the current operation count
    pub fn operation_count(&self) -> usize {
        self.operation_count.load(Ordering::SeqCst)
    }

    /// Get elapsed time in hours
    pub fn elapsed_hours(&self) -> f64 {
        if let Ok(start) = self.start_time.read() {
            if let Some(start_time) = *start {
                return start_time.elapsed().as_secs_f64() / 3600.0;
            }
        }
        0.0
    }

    /// Print a status update
    pub fn print_status(&self) {
        let ops = self.operation_count();
        let hours = self.elapsed_hours();
        let success_count = self
            .audit_log
            .read()
            .map(|log| {
                log.iter()
                    .filter(|e| matches!(e.result, AuditResult::Success))
                    .count()
            })
            .unwrap_or(0);
        let failed_count = self
            .audit_log
            .read()
            .map(|log| {
                log.iter()
                    .filter(|e| matches!(e.result, AuditResult::Failed(_)))
                    .count()
            })
            .unwrap_or(0);

        eprintln!("\n╔══════════════════════════════════════╗");
        eprintln!("║      YOLO MODE STATUS UPDATE         ║");
        eprintln!("╠══════════════════════════════════════╣");
        eprintln!("║ Operations: {:<6} | Time: {:.1}h      ║", ops, hours);
        eprintln!(
            "║ Success: {:<4} | Failed: {:<4}         ║",
            success_count, failed_count
        );
        eprintln!("╚══════════════════════════════════════╝\n");
    }

    /// Get audit log summary
    pub fn audit_summary(&self) -> AuditSummary {
        let log = self.audit_log.read().unwrap_or_else(|e| e.into_inner());

        let mut tools_used: std::collections::HashMap<String, usize> =
            std::collections::HashMap::new();
        let mut success = 0;
        let mut failed = 0;
        let mut blocked = 0;
        let mut total_duration_ms = 0u64;

        for entry in log.iter() {
            *tools_used.entry(entry.tool_name.clone()).or_insert(0) += 1;
            total_duration_ms += entry.duration_ms;
            match &entry.result {
                AuditResult::Success => success += 1,
                AuditResult::Failed(_) => failed += 1,
                AuditResult::Blocked(_) => blocked += 1,
            }
        }

        AuditSummary {
            total_operations: log.len(),
            success,
            failed,
            blocked,
            tools_used,
            total_duration_ms,
            elapsed_hours: self.elapsed_hours(),
        }
    }
}

/// Decision from YOLO mode check
#[derive(Debug, Clone, PartialEq)]
pub enum YoloDecision {
    /// Auto-approve the operation
    AutoApprove,
    /// Require user confirmation with reason
    RequireConfirmation(String),
    /// Block the operation entirely
    Block(String),
}

/// Summary of audit log
#[derive(Debug, Clone, Serialize)]
pub struct AuditSummary {
    pub total_operations: usize,
    pub success: usize,
    pub failed: usize,
    pub blocked: usize,
    pub tools_used: std::collections::HashMap<String, usize>,
    pub total_duration_ms: u64,
    pub elapsed_hours: f64,
}

impl std::fmt::Display for AuditSummary {
    fn fmt(&self, f: &mut std::fmt::Formatter<'_>) -> std::fmt::Result {
        writeln!(f, "YOLO Mode Audit Summary")?;
        writeln!(f, "======================")?;
        writeln!(f, "Total Operations: {}", self.total_operations)?;
        writeln!(f, "  - Success: {}", self.success)?;
        writeln!(f, "  - Failed: {}", self.failed)?;
        writeln!(f, "  - Blocked: {}", self.blocked)?;
        writeln!(f, "Elapsed Time: {:.2} hours", self.elapsed_hours)?;
        writeln!(
            f,
            "Total Duration: {:.1}s",
            self.total_duration_ms as f64 / 1000.0
        )?;
        writeln!(f, "\nTools Used:")?;
        for (tool, count) in &self.tools_used {
            writeln!(f, "  - {}: {}", tool, count)?;
        }
        Ok(())
    }
}

/// Tools that always require explicit human confirmation, even in YOLO mode.
pub const ALWAYS_CONFIRM_TOOLS: &[&str] = &["hot_reload"];

fn is_path_like_key(key: &str) -> bool {
    let k = key.to_ascii_lowercase();
    matches!(
        k.as_str(),
        "path"
            | "paths"
            | "file_path"
            | "file_paths"
            | "filepath"
            | "filepaths"
            | "file"
            | "files"
            | "image_path"
            | "image_a"
            | "image_b"
            | "output_path"
            | "output_file"
            | "repo_path"
            | "codebase_root"
            | "target_file"
            | "target"
            | "targets"
            | "target_path"
            | "target_paths"
            | "targetpath"
            | "targetpaths"
            | "destination"
            | "destinations"
            | "dest"
            | "dests"
            | "dest_path"
            | "dest_paths"
            | "source"
            | "sources"
            | "src"
            | "srcs"
            | "dir"
            | "dirs"
            | "directory"
            | "directories"
            | "folder"
            | "folders"
            | "location"
            | "locations"
            | "uri"
            | "uris"
            | "file_uri"
            | "file_uris"
            | "fileuri"
            | "fileuris"
            | "target_dir"
            | "config_path"
            | "boot_dir"
            | "workdir"
            | "working_dir"
            | "workspace"
            | "workspace_root"
            | "cwd"
            | "model_path"
    )
}

fn is_command_like_key(key: &str) -> bool {
    let k = key.to_ascii_lowercase();
    matches!(
        k.as_str(),
        "command"
            | "commands"
            | "cmd"
            | "cmds"
            | "script"
            | "scripts"
            | "exec"
            | "execs"
            | "shell_command"
            | "shell_commands"
            | "bash_command"
            | "bash_commands"
            | "args"
            | "arguments"
            | "argv"
            | "parameters"
            | "params"
    )
}

/// Extract all paths from tool arguments (recursively), inspecting all path-like keys and array elements.
fn extract_all_paths(args: &serde_json::Value) -> Vec<String> {
    let mut paths = Vec::new();
    collect_all_paths(args, &mut paths);
    paths
}

fn collect_all_paths(args: &serde_json::Value, paths: &mut Vec<String>) {
    match args {
        serde_json::Value::Object(map) => {
            for (k, v) in map {
                if is_path_like_key(k) {
                    if let Some(s) = v.as_str() {
                        paths.push(s.to_string());
                    } else if let Some(arr) = v.as_array() {
                        for item in arr {
                            if let Some(s) = item.as_str() {
                                paths.push(s.to_string());
                            } else {
                                collect_all_paths(item, paths);
                            }
                        }
                    } else {
                        collect_all_paths(v, paths);
                    }
                } else if let Some(arr) = v.as_array() {
                    for item in arr {
                        if let Some(s) = item.as_str() {
                            if let Some(candidate) =
                                crate::safety::checker::validation::extract_mcp_path_candidate(s)
                            {
                                paths.push(candidate.to_string());
                            } else if s.contains('/') || s.contains('\\') || s.starts_with('.') {
                                paths.push(s.to_string());
                            }
                        } else {
                            collect_all_paths(item, paths);
                        }
                    }
                } else if v.is_object() {
                    collect_all_paths(v, paths);
                }
            }
        }
        serde_json::Value::Array(arr) => {
            for item in arr {
                if let Some(s) = item.as_str() {
                    if let Some(candidate) =
                        crate::safety::checker::validation::extract_mcp_path_candidate(s)
                    {
                        paths.push(candidate.to_string());
                    } else if s.contains('/') || s.contains('\\') || s.starts_with('.') {
                        paths.push(s.to_string());
                    }
                } else {
                    collect_all_paths(item, paths);
                }
            }
        }
        _ => {}
    }
}

/// Extract all command strings from tool arguments (recursively).
fn extract_all_command_strings(args: &serde_json::Value) -> Vec<String> {
    let mut cmds = Vec::new();
    collect_all_commands(args, &mut cmds);
    cmds
}

fn collect_all_commands(args: &serde_json::Value, cmds: &mut Vec<String>) {
    match args {
        serde_json::Value::Object(map) => {
            for (k, v) in map {
                if is_command_like_key(k) {
                    if let Some(s) = v.as_str() {
                        cmds.push(s.to_string());
                    } else if let Some(arr) = v.as_array() {
                        let str_items: Vec<&str> = arr.iter().filter_map(|i| i.as_str()).collect();
                        if !str_items.is_empty() {
                            cmds.push(str_items.join(" "));
                        }
                    }
                } else if v.is_object() || v.is_array() {
                    collect_all_commands(v, cmds);
                }
            }
        }
        serde_json::Value::Array(arr) => {
            for item in arr {
                if item.is_object() || item.is_array() {
                    collect_all_commands(item, cmds);
                }
            }
        }
        _ => {}
    }
}

/// Extract path from tool arguments (recursively)
#[allow(dead_code)]
fn extract_path(args: &serde_json::Value) -> Option<String> {
    extract_all_paths(args).into_iter().next()
}

/// Check a container volume mount for dangerous host paths.
///
/// Mirrors `SafetyChecker::check_volume_mount` from `src/safety/checker/validation.rs`.
/// Returns `Some(reason)` if the mount should be blocked.
fn check_volume_mount(mount: &str) -> Option<String> {
    let (host_path, is_host_bind) =
        crate::safety::checker::validation::split_volume_spec_host(mount);
    check_volume_mount_inner(mount, host_path, is_host_bind)
}

fn check_volume_mount_host_only(host_path: &str) -> Option<String> {
    check_volume_mount_inner(host_path, host_path, true)
}

fn check_volume_mount_inner(mount: &str, host_path: &str, is_host_bind: bool) -> Option<String> {
    if host_path.replace('\\', "/").starts_with('~') {
        return Some(format!("Volume mount '{}' is not allowed", mount));
    }
    let expanded = expand_home(host_path);
    let workspace = crate::tools::workspace_root::current_path();
    let root = workspace.canonicalize().unwrap_or(workspace);
    if volume_host_path_is_dangerous(&expanded, &root, false, is_host_bind) {
        return Some(format!("Volume mount '{}' is not allowed", mount));
    }
    let mut spelled = expanded.trim().replace('\\', "/").to_ascii_lowercase();
    while spelled.contains("//") {
        spelled = spelled.replace("//", "/");
    }
    let spelled_is_tmp = spelled.trim_end_matches('/') == "/tmp";
    let resolved = crate::safety::checker::validation::resolve_volume_host_path(&expanded, &root);
    if volume_host_path_is_dangerous(&resolved, &root, spelled_is_tmp, is_host_bind) {
        return Some(format!("Volume mount '{}' is not allowed", mount));
    }
    None
}

/// The YOLO volume blocklist on one form of a host path (spelled or resolved).
fn volume_host_path_is_dangerous(
    expanded: &str,
    workspace_root: &std::path::Path,
    allow_canonical_private_tmp_root: bool,
    is_host_bind: bool,
) -> bool {
    let norm = expanded.replace('\\', "/");
    let lower = norm.to_ascii_lowercase();
    let segs: Vec<&str> = lower.split('/').filter(|s| !s.is_empty()).collect();

    if segs.iter().any(|s| {
        *s == ".ssh"
            || crate::tools::container::validation::is_base_volume_credential_segment(s)
            || (is_host_bind
                && crate::tools::container::validation::is_host_bind_env_or_secrets_segment(s))
    }) {
        return true;
    }
    let trimmed = lower.trim_end_matches('/');
    if crate::tools::container::validation::has_multi_segment_credential_path(&segs) {
        return true;
    }
    if is_host_bind {
        let safety = crate::tools::file::resolve_safety_config(None);
        if crate::tools::container::validation::path_matches_denied_patterns(
            expanded,
            workspace_root,
            workspace_root,
            &safety.denied_paths,
        ) {
            return true;
        }
    }

    if norm.starts_with('~') {
        return true;
    }

    let is_bare_user_home = norm.starts_with('/')
        && segs.len() <= 2
        && segs
            .first()
            .is_some_and(|first| matches!(*first, "home" | "users"));
    if is_bare_user_home {
        return true;
    }

    let in_workspace = std::path::Path::new(expanded).starts_with(workspace_root);

    let dangerous_mounts = [
        "/",
        "/etc",
        "/private",
        "/private/etc",
        "/boot",
        "/usr",
        "/var",
        "/private/var",
        "/root",
        "/sys",
        "/proc",
        "/lib",
        "/lib64",
        "/library",
        "/volumes",
        "/system",
        "/opt",
        "/run",
        "/home",
        "/users",
    ];
    dangerous_mounts.iter().any(|dm| {
        let matches_dm = if *dm == "/" {
            norm.starts_with('/') && norm.trim_end_matches('/').is_empty()
        } else {
            trimmed == *dm
                || (lower.starts_with(dm) && lower.as_bytes().get(dm.len()) == Some(&b'/'))
        };
        if !matches_dm {
            return false;
        }
        if *dm == "/private"
            && ((allow_canonical_private_tmp_root && trimmed == "/private/tmp")
                || trimmed.starts_with("/private/tmp/"))
        {
            return false;
        }
        if in_workspace && trimmed != *dm && !is_bare_user_home {
            let allowed_root = match *dm {
                "/private" | "/private/var" => {
                    trimmed != "/private"
                        && trimmed != "/private/var"
                        && (trimmed.starts_with("/private/var/")
                            || trimmed.starts_with("/private/tmp/"))
                }
                "/home" | "/users" | "/var" => true,
                _ => false,
            };
            if allowed_root {
                return false;
            }
        }
        true
    })
}

/// Pre-compiled regexes for non-shell-verb destructive patterns (SQL and raw device/dd).
///
/// Shell command verbs (`rm`, `rmdir`, `git reset`, `git clean`, `git push`, `find`) are
/// evaluated token-aware via `matches_shell_class_across_forms` so quoted prose like
/// `git commit -m "rm -rf"` or `grep -n "git reset --hard" tracked.txt` is never misclassified.
static DESTRUCTIVE_PATTERNS: LazyLock<Vec<Regex>> = LazyLock::new(|| {
    let patterns = [
        "DROP TABLE",
        "DROP DATABASE",
        "DELETE FROM",
        "TRUNCATE",
        "> /dev/",
        "dd if=",
    ];
    patterns
        .iter()
        .filter_map(|p| {
            let re_pattern = build_boundary_pattern(p);
            Regex::new(&re_pattern).ok()
        })
        .collect()
});

const MAX_SHELL_INSPECT_DEPTH: usize = 8;

/// Quote-aware split on `;`, `|`, `||`, `&&`, `&`, and unquoted `\n`.
/// Keeps single/double-quoted segments, backslash line continuations, and
/// `${...}` parameter expansions intact so quoted prose (`git commit -m "..."`)
/// is never split across separators.
fn split_shell_segments_with_newlines(cmd: &str) -> Vec<&str> {
    let bytes = cmd.as_bytes();
    let mut parts = Vec::new();
    let mut start = 0usize;
    let mut i = 0usize;
    let mut in_single = false;
    let mut in_double = false;

    while i < bytes.len() {
        let b = bytes[i];
        if in_single {
            if b == b'\'' {
                in_single = false;
            }
            i += 1;
            continue;
        }
        if b == b'\\' && i + 1 < bytes.len() {
            i += 2;
            continue;
        }
        if !in_double && b == b'$' && i + 1 < bytes.len() && bytes[i + 1] == b'{' {
            i += 2;
            let mut depth = 1usize;
            let mut b_single = false;
            let mut b_double = false;
            while i < bytes.len() && depth > 0 {
                let c = bytes[i];
                if !b_single && c == b'\\' && i + 1 < bytes.len() {
                    i += 2;
                    continue;
                }
                if c == b'\'' && !b_double {
                    b_single = !b_single;
                } else if c == b'"' && !b_single {
                    b_double = !b_double;
                } else if !b_single && !b_double {
                    if c == b'{' {
                        depth += 1;
                    } else if c == b'}' {
                        depth -= 1;
                    }
                }
                i += 1;
            }
            continue;
        }
        if b == b'\'' && !in_double {
            in_single = true;
            i += 1;
            continue;
        }
        if b == b'"' {
            in_double = !in_double;
            i += 1;
            continue;
        }
        if !in_double && matches!(b, b';' | b'\n' | b'|' | b'&') {
            let is_double_op = matches!(b, b'|' | b'&') && i + 1 < bytes.len() && bytes[i + 1] == b;
            if start < i {
                parts.push(&cmd[start..i]);
            }
            start = i + if is_double_op { 2 } else { 1 };
            if is_double_op {
                i += 1;
            }
        }
        i += 1;
    }

    if start < cmd.len() {
        parts.push(&cmd[start..]);
    }
    parts
}

/// Strip unmatched outer subshell/brace grouping (`(...)`, `{ ... }`) from a
/// single segment so `(git -C . reset --hard)` tokenizes cleanly.
fn strip_outer_grouping(raw_seg: &str) -> &str {
    let mut seg = raw_seg.trim();
    let mut stripped_open_parens = 0usize;
    loop {
        let trimmed = seg.trim_start();
        if let Some(rest) = trimmed.strip_prefix('(') {
            stripped_open_parens += 1;
            seg = rest;
        } else if let Some(rest) = trimmed.strip_prefix('{') {
            if rest.starts_with(char::is_whitespace) {
                seg = rest;
            } else {
                seg = trimmed;
                break;
            }
        } else {
            seg = trimmed;
            break;
        }
    }
    seg = seg.trim_end();
    while stripped_open_parens > 0 {
        if let Some(rest) = seg.strip_suffix(')') {
            seg = rest.trim_end();
            stripped_open_parens -= 1;
        } else {
            break;
        }
    }
    while let Some(rest) = seg.strip_suffix('}') {
        if rest.is_empty() || rest.ends_with(char::is_whitespace) {
            seg = rest.trim_end();
        } else {
            break;
        }
    }
    seg
}

fn tokenize_shell_segment(seg: &str) -> Vec<String> {
    if let Some(tokens) = shlex::split(seg) {
        return tokens;
    }
    // Fallback for segments with unclosed quotes or exotic expansions: split on
    // whitespace and strip quote chars/backslashes so unbalanced quotes cannot
    // hide destructive commands.
    seg.split_whitespace()
        .map(|w| {
            let mut out = String::with_capacity(w.len());
            let chars: Vec<char> = w.chars().collect();
            let mut i = 0;
            while i < chars.len() {
                let c = chars[i];
                if c == '\\' && i + 1 < chars.len() {
                    out.push(chars[i + 1]);
                    i += 2;
                    continue;
                }
                if c != '\'' && c != '"' {
                    out.push(c);
                }
                i += 1;
            }
            out
        })
        .filter(|t| !t.is_empty())
        .collect()
}

fn is_shell_env_assignment(tok: &str) -> bool {
    let Some((name, _)) = tok.split_once('=') else {
        return false;
    };
    !name.is_empty()
        && name
            .chars()
            .next()
            .is_some_and(|c| c.is_ascii_alphabetic() || c == '_')
        && name.chars().all(|c| c.is_ascii_alphanumeric() || c == '_')
}

fn is_standalone_redirect_op(tok: &str) -> bool {
    let mut s = tok;
    if let Some(rest) = s.strip_prefix('&') {
        s = rest;
    } else {
        s = s.trim_start_matches(|c: char| c.is_ascii_digit());
    }
    matches!(
        s,
        ">" | ">>" | "<" | "<<" | "<<<" | "<>" | ">|" | ">&" | "<&"
    )
}

fn is_inline_redirect_token(tok: &str) -> bool {
    let s = if let Some(rest) = tok.strip_prefix('&') {
        rest
    } else {
        tok.trim_start_matches(|c: char| c.is_ascii_digit())
    };
    (s.starts_with('>') || s.starts_with('<')) && s.len() > 1
}

/// Unquote whitespace-free `'word'` / `"word"` literals and drop unquoted
/// intra-word backslash escapes while keeping multi-word quoted prose intact.
fn dequote_words_only(cmd: &str) -> String {
    let chars: Vec<char> = cmd.chars().collect();
    let mut out = String::with_capacity(cmd.len());
    let mut i = 0usize;
    while i < chars.len() {
        let c = chars[i];
        if c == '\\' && i + 1 < chars.len() {
            let next = chars[i + 1];
            if next.is_ascii_alphanumeric() || matches!(next, '_' | '-' | '/' | '=' | '.') {
                out.push(next);
                i += 2;
                continue;
            }
            out.push(c);
            out.push(next);
            i += 2;
            continue;
        }
        if c == '\'' || c == '"' {
            let quote = c;
            let start = i + 1;
            let mut j = start;
            while j < chars.len() {
                if quote == '"' && chars[j] == '\\' && j + 1 < chars.len() {
                    j += 2;
                    continue;
                }
                if chars[j] == quote {
                    break;
                }
                j += 1;
            }
            if j < chars.len() {
                let inner: String = chars[start..j].iter().collect();
                let is_single_word = !inner.is_empty()
                    && !inner.chars().any(|ch| {
                        ch.is_whitespace() || matches!(ch, ';' | '|' | '&' | '(' | ')' | '<' | '>')
                    })
                    && (quote == '\'' || !inner.contains(['$', '`', '\\']));
                if is_single_word {
                    out.push_str(&inner);
                } else {
                    out.push(quote);
                    out.push_str(&inner);
                    out.push(quote);
                }
                i = j + 1;
                continue;
            }
        }
        out.push(c);
        i += 1;
    }
    out
}

fn expand_ifs_tokens(cmd: &str) -> String {
    cmd.replace("${IFS}", " ")
        .replace("$IFS", " ")
        .replace("${ifs}", " ")
        .replace("$ifs", " ")
}

enum GitInspectResult<'a> {
    Dangerous,
    Subcommand(String, &'a [String]),
    None,
}

fn git_kv_triggers_class(
    kv: &str,
    aliases: &mut Vec<(String, String)>,
    depth: usize,
    target: ShellSegmentClass,
) -> bool {
    let Some((key, val)) = kv.split_once('=') else {
        return false;
    };
    let trimmed_val = val.trim_start();
    if let Some(shell_cmd) = trimmed_val.strip_prefix('!') {
        return inspect_shell_string_class(shell_cmd, depth + 1, target);
    }
    let key_lower = key.trim().to_ascii_lowercase();
    if let Some(alias_name) = key_lower.strip_prefix("alias.") {
        if !alias_name.is_empty() {
            aliases.push((alias_name.to_string(), trimmed_val.to_string()));
        }
    }
    false
}

fn alias_body_is_dangerous(
    aliases: &[(String, String)],
    sub: &str,
    sub_args: &[String],
    depth: usize,
    target: ShellSegmentClass,
) -> bool {
    let Some((_, body)) = aliases.iter().rev().find(|(name, _)| name == sub) else {
        return false;
    };
    let mut expanded = vec!["git".to_string()];
    expanded.extend(tokenize_shell_segment(body));
    expanded.extend(sub_args.iter().cloned());
    classify_segment_tokens(&expanded, depth + 1, target)
}

/// Resolve a `git` invocation past any valid global options (`-C <dir>`, `-c k=v`,
/// `--git-dir[= ]<dir>`, `--work-tree[= ]<dir>`, `--namespace[= ]<ns>`,
/// `--super-prefix[= ]<p>`, `--exec-path[= ]<p>`, `--config-env[= ]<k=e>`,
/// `--no-pager`, `-p`, `-P`, `--bare`, etc.) to `(subcommand, remaining_args)`,
/// while inspecting `-c <k=v>` / `-c<k=v>` for `!` shell hooks and `alias.*` definitions.
fn inspect_git_config_and_resolve<'a>(
    args: &'a [String],
    depth: usize,
    target: ShellSegmentClass,
) -> GitInspectResult<'a> {
    let mut aliases: Vec<(String, String)> = Vec::new();
    let mut i = 0usize;
    while i < args.len() {
        let arg = args[i].as_str();
        let lower = arg.to_ascii_lowercase();
        if arg == "--" {
            i += 1;
            break;
        }
        if !arg.starts_with('-') || arg == "-" {
            let sub = lower;
            let sub_args = &args[i + 1..];
            if alias_body_is_dangerous(&aliases, &sub, sub_args, depth, target) {
                return GitInspectResult::Dangerous;
            }
            return GitInspectResult::Subcommand(sub, sub_args);
        }
        if arg == "-c" {
            if let Some(kv) = args.get(i + 1) {
                if git_kv_triggers_class(kv, &mut aliases, depth, target) {
                    return GitInspectResult::Dangerous;
                }
            }
            i += 2;
            continue;
        }
        if arg.starts_with("-c") && arg.len() > 2 {
            if git_kv_triggers_class(&arg[2..], &mut aliases, depth, target) {
                return GitInspectResult::Dangerous;
            }
            i += 1;
            continue;
        }
        if matches!(
            lower.as_str(),
            "-c" // matches uppercase `-C` (lowercase `-c` handled above)
                | "--git-dir"
                | "--work-tree"
                | "--namespace"
                | "--super-prefix"
                | "--exec-path"
                | "--config-env"
                | "--attr-source"
        ) {
            i += 2;
            continue;
        }
        i += 1;
    }
    if i < args.len() {
        let sub = args[i].to_ascii_lowercase();
        let sub_args = &args[i + 1..];
        if alias_body_is_dangerous(&aliases, &sub, sub_args, depth, target) {
            return GitInspectResult::Dangerous;
        }
        return GitInspectResult::Subcommand(sub, sub_args);
    }
    GitInspectResult::None
}

fn git_push_args_are_force(sub_args: &[String]) -> bool {
    let mut after_double_dash = false;
    let mut skip_next = false;
    for arg in sub_args {
        if skip_next {
            skip_next = false;
            continue;
        }
        let lower = arg.to_ascii_lowercase();
        if !after_double_dash && arg == "--" {
            after_double_dash = true;
            continue;
        }
        if !after_double_dash {
            if matches!(
                lower.as_str(),
                "-o" | "--push-option" | "--repo" | "--receive-pack" | "--exec"
            ) {
                skip_next = true;
                continue;
            }
            if lower == "--force"
                || lower == "--force-with-lease"
                || lower.starts_with("--force-with-lease=")
                || lower == "--force-if-includes"
            {
                return true;
            }
            if arg.starts_with('-')
                && !arg.starts_with("--")
                && arg[1..].to_ascii_lowercase().contains('f')
            {
                return true;
            }
        }
        if (!arg.starts_with('-') || after_double_dash) && arg.starts_with('+') && arg.len() > 1 {
            return true;
        }
    }
    false
}

fn git_reset_args_are_destructive(sub_args: &[String]) -> bool {
    for arg in sub_args {
        if arg == "--" {
            break;
        }
        if arg.eq_ignore_ascii_case("--hard") || arg.eq_ignore_ascii_case("--merge") {
            return true;
        }
    }
    false
}

fn git_clean_args_are_destructive(sub_args: &[String]) -> bool {
    let mut skip_next = false;
    for arg in sub_args {
        if skip_next {
            skip_next = false;
            continue;
        }
        if arg == "--" {
            break;
        }
        if arg.eq_ignore_ascii_case("-e") || arg.eq_ignore_ascii_case("--exclude") {
            skip_next = true;
            continue;
        }
        if arg.eq_ignore_ascii_case("--force") {
            return true;
        }
        if arg.starts_with('-')
            && !arg.starts_with("--")
            && arg[1..].to_ascii_lowercase().contains('f')
        {
            return true;
        }
    }
    false
}

fn is_find_predicate_with_arg(lower: &str) -> bool {
    matches!(
        lower,
        "-name"
            | "-iname"
            | "-path"
            | "-ipath"
            | "-wholename"
            | "-iwholename"
            | "-regex"
            | "-iregex"
            | "-lname"
            | "-ilname"
            | "-type"
            | "-xtype"
            | "-user"
            | "-group"
            | "-uid"
            | "-gid"
            | "-perm"
            | "-size"
            | "-mtime"
            | "-atime"
            | "-ctime"
            | "-mmin"
            | "-amin"
            | "-cmin"
            | "-maxdepth"
            | "-mindepth"
            | "-newer"
            | "-anewer"
            | "-cnewer"
            | "-printf"
            | "-fprintf"
            | "-fprint"
            | "-fprint0"
            | "-fls"
            | "-fstype"
            | "-inum"
            | "-links"
            | "-samefile"
            | "-context"
            | "-used"
            | "-regextype"
    ) || lower.starts_with("-newer")
}

fn find_args_are_destructive(args: &[String], depth: usize, target: ShellSegmentClass) -> bool {
    let exec_target = if matches!(target, ShellSegmentClass::DestructiveOther) {
        ShellSegmentClass::FindExecDestructive
    } else {
        target
    };
    let mut i = 0usize;
    while i < args.len() {
        let lower = args[i].to_ascii_lowercase();
        if lower == "-delete" {
            if matches!(
                target,
                ShellSegmentClass::DestructiveOther | ShellSegmentClass::FindExecDestructive
            ) {
                return true;
            }
            i += 1;
            continue;
        }
        if matches!(lower.as_str(), "-exec" | "-execdir" | "-ok" | "-okdir") {
            let start = i + 1;
            let mut end = start;
            while end < args.len() && args[end] != ";" && args[end] != "\\;" && args[end] != "+" {
                end += 1;
            }
            if start < end {
                let exec_slice: Vec<String> = args[start..end]
                    .iter()
                    .map(|tok| {
                        if tok == "{}" {
                            "_".to_string()
                        } else {
                            tok.replace("{}", "_")
                        }
                    })
                    .collect();
                if classify_segment_tokens(&exec_slice, depth + 1, exec_target) {
                    return true;
                }
            }
            i = if end < args.len() {
                end + 1
            } else {
                args.len()
            };
            continue;
        }
        if is_find_predicate_with_arg(&lower) {
            i += 2;
            continue;
        }
        i += 1;
    }
    false
}

fn rm_args_are_destructive(args: &[String]) -> bool {
    for arg in args {
        if arg == "--" {
            break;
        }
        if arg.eq_ignore_ascii_case("--recursive") || arg.eq_ignore_ascii_case("--dir") {
            return true;
        }
        if arg.starts_with('-')
            && !arg.starts_with("--")
            && arg.len() > 1
            && arg[1..].chars().any(|c| matches!(c, 'r' | 'R' | 'd'))
        {
            return true;
        }
    }
    false
}

#[derive(Debug, Clone, Copy, PartialEq, Eq)]
enum ShellSegmentClass {
    ForceGitPush,
    DestructiveOther,
    FindExecDestructive,
    #[cfg_attr(not(feature = "execution-modes"), allow(dead_code))]
    Mkfs,
    GitMutating,
}

fn classify_segment_tokens(tokens: &[String], depth: usize, target: ShellSegmentClass) -> bool {
    if depth >= MAX_SHELL_INSPECT_DEPTH {
        return true;
    }
    if tokens.is_empty() {
        return false;
    }

    let mut idx = 0usize;
    loop {
        while idx < tokens.len() {
            let tok = tokens[idx].as_str();
            if is_shell_env_assignment(tok) || is_inline_redirect_token(tok) {
                idx += 1;
            } else if is_standalone_redirect_op(tok) {
                idx += 2;
            } else {
                break;
            }
        }
        let Some(tok) = tokens.get(idx) else {
            return false;
        };
        let base = crate::safety::checker::validation::normalized_command_basename(tok);
        match base.as_str() {
            "sudo" | "doas" => {
                idx += 1;
                while let Some(t) = tokens.get(idx) {
                    if t == "--" {
                        idx += 1;
                        break;
                    }
                    if !t.starts_with('-') || t == "-" {
                        break;
                    }
                    let take_arg = matches!(
                        t.as_str(),
                        "-u" | "--user"
                            | "-g"
                            | "--group"
                            | "-h"
                            | "--host"
                            | "-p"
                            | "--prompt"
                            | "-C"
                            | "-D"
                            | "--chdir"
                            | "-R"
                            | "-U"
                    );
                    idx += if take_arg { 2 } else { 1 };
                }
            }
            "env" => {
                idx += 1;
                while let Some(t) = tokens.get(idx) {
                    if is_shell_env_assignment(t) {
                        idx += 1;
                        continue;
                    }
                    if t == "--" {
                        idx += 1;
                        break;
                    }
                    if t == "-" {
                        idx += 1;
                        continue;
                    }
                    if !t.starts_with('-') {
                        break;
                    }
                    if t == "-S" || t == "--split-string" {
                        if let Some(payload) = tokens.get(idx + 1) {
                            if inspect_shell_string_class(payload, depth + 1, target) {
                                return true;
                            }
                        }
                        idx += 2;
                        continue;
                    }
                    if let Some(rhs) = t
                        .strip_prefix("--split-string=")
                        .or_else(|| (t.starts_with("-S") && t.len() > 2).then(|| &t[2..]))
                    {
                        if inspect_shell_string_class(rhs, depth + 1, target) {
                            return true;
                        }
                        idx += 1;
                        continue;
                    }
                    let take_arg = matches!(t.as_str(), "-u" | "--unset" | "-C" | "--chdir" | "-P");
                    idx += if take_arg { 2 } else { 1 };
                }
            }
            "nice" => {
                idx += 1;
                while let Some(t) = tokens.get(idx) {
                    if t == "--" {
                        idx += 1;
                        break;
                    }
                    if !t.starts_with('-') || t == "-" {
                        break;
                    }
                    let take_arg = matches!(t.as_str(), "-n" | "--adjustment");
                    idx += if take_arg { 2 } else { 1 };
                }
            }
            "nohup" | "command" | "time" | "builtin" | "setsid" | "ionice" | "taskset" => {
                idx += 1;
                while let Some(t) = tokens.get(idx) {
                    if t == "--" {
                        idx += 1;
                        break;
                    }
                    if !t.starts_with('-') || t == "-" {
                        break;
                    }
                    let take_arg = matches!(base.as_str(), "ionice" | "taskset") && t == "-c";
                    idx += if take_arg { 2 } else { 1 };
                }
            }
            "exec" => {
                idx += 1;
                while let Some(t) = tokens.get(idx) {
                    if is_shell_env_assignment(t) {
                        idx += 1;
                        continue;
                    }
                    if t == "--" {
                        idx += 1;
                        break;
                    }
                    if !t.starts_with('-') || t == "-" {
                        break;
                    }
                    idx += if t == "-a" { 2 } else { 1 };
                }
            }
            "stdbuf" => {
                idx += 1;
                while let Some(t) = tokens.get(idx) {
                    if t == "--" {
                        idx += 1;
                        break;
                    }
                    if !t.starts_with('-') || t == "-" {
                        break;
                    }
                    let take_arg = matches!(
                        t.as_str(),
                        "-i" | "-o" | "-e" | "--input" | "--output" | "--error"
                    );
                    idx += if take_arg { 2 } else { 1 };
                }
            }
            "timeout" => {
                idx += 1;
                while let Some(t) = tokens.get(idx) {
                    if t == "--" {
                        idx += 1;
                        break;
                    }
                    if !t.starts_with('-') || t == "-" {
                        break;
                    }
                    let take_arg = matches!(t.as_str(), "-k" | "--kill-after" | "-s" | "--signal");
                    idx += if take_arg { 2 } else { 1 };
                }
                if idx < tokens.len() {
                    idx += 1;
                }
            }
            "xargs" => {
                idx += 1;
                while let Some(t) = tokens.get(idx) {
                    if t == "--" {
                        idx += 1;
                        break;
                    }
                    if !t.starts_with('-') || t == "-" {
                        break;
                    }
                    let take_arg = matches!(
                        t.as_str(),
                        "-I" | "-J"
                            | "-L"
                            | "-n"
                            | "-P"
                            | "-s"
                            | "-d"
                            | "-E"
                            | "-a"
                            | "--replace"
                            | "--max-lines"
                            | "--max-args"
                            | "--max-procs"
                            | "--max-chars"
                            | "--delimiter"
                            | "--eof"
                            | "--arg-file"
                    );
                    idx += if take_arg { 2 } else { 1 };
                }
            }
            _ => break,
        }
    }

    let Some(verb_tok) = tokens.get(idx) else {
        return false;
    };
    let verb = crate::safety::checker::validation::normalized_command_basename(verb_tok);
    let rest = &tokens[idx + 1..];

    if matches!(
        verb.as_str(),
        "sh" | "bash" | "zsh" | "dash" | "ksh" | "ash" | "fish" | "csh" | "tcsh"
    ) {
        if let Some(c_pos) = rest
            .iter()
            .position(|t| crate::safety::checker::validation::is_shell_command_flag(t))
        {
            let nested =
                crate::safety::checker::validation::extract_nested_shell_command(rest, c_pos)
                    .unwrap_or_else(|| rest[c_pos + 1..].join(" "));
            if inspect_shell_string_class(&nested, depth + 1, target) {
                return true;
            }
        }
    } else if verb == "eval" && !rest.is_empty() {
        let nested = rest.join(" ");
        if inspect_shell_string_class(&nested, depth + 1, target) {
            return true;
        }
    }

    match target {
        ShellSegmentClass::ForceGitPush => {
            if verb == "git" {
                match inspect_git_config_and_resolve(rest, depth, target) {
                    GitInspectResult::Dangerous => return true,
                    GitInspectResult::Subcommand(sub, sub_args) => {
                        return sub == "push" && git_push_args_are_force(sub_args);
                    }
                    GitInspectResult::None => return false,
                }
            } else if verb == "find" {
                return find_args_are_destructive(rest, depth, target);
            }
            false
        }
        ShellSegmentClass::DestructiveOther | ShellSegmentClass::FindExecDestructive => {
            match verb.as_str() {
                "git" => match inspect_git_config_and_resolve(rest, depth, target) {
                    GitInspectResult::Dangerous => true,
                    GitInspectResult::Subcommand(sub, sub_args) => match sub.as_str() {
                        "reset" => git_reset_args_are_destructive(sub_args),
                        "clean" => git_clean_args_are_destructive(sub_args),
                        "push" => git_push_args_are_force(sub_args),
                        _ => false,
                    },
                    GitInspectResult::None => false,
                },
                "find" => find_args_are_destructive(rest, depth, target),
                "rm" => {
                    matches!(target, ShellSegmentClass::FindExecDestructive)
                        || rm_args_are_destructive(rest)
                }
                "rmdir" => true,
                "unlink" | "shred" | "mkfs" => {
                    matches!(target, ShellSegmentClass::FindExecDestructive)
                }
                _ => {
                    matches!(target, ShellSegmentClass::FindExecDestructive)
                        && verb.starts_with("mkfs.")
                }
            }
        }
        ShellSegmentClass::Mkfs => {
            if verb == "mkfs" || verb.starts_with("mkfs.") {
                true
            } else if verb == "find" {
                find_args_are_destructive(rest, depth, target)
            } else if verb == "git" {
                matches!(
                    inspect_git_config_and_resolve(rest, depth, target),
                    GitInspectResult::Dangerous
                )
            } else {
                false
            }
        }
        ShellSegmentClass::GitMutating => {
            if verb == "git" {
                match inspect_git_config_and_resolve(rest, depth, target) {
                    GitInspectResult::Dangerous => return true,
                    GitInspectResult::Subcommand(sub, _) => {
                        return matches!(
                            sub.as_str(),
                            "checkout" | "restore" | "clean" | "rm" | "mv"
                        );
                    }
                    GitInspectResult::None => return false,
                }
            }
            false
        }
    }
}

fn inspect_shell_string_class(cmd: &str, depth: usize, target: ShellSegmentClass) -> bool {
    if depth >= MAX_SHELL_INSPECT_DEPTH {
        return true;
    }
    for subcmd in crate::safety::checker::validation::extract_command_substitutions(cmd) {
        if inspect_shell_string_class(&subcmd, depth + 1, target) {
            return true;
        }
    }
    for raw_seg in split_shell_segments_with_newlines(cmd) {
        let seg = strip_outer_grouping(raw_seg);
        if seg.is_empty() {
            continue;
        }
        let tokens = tokenize_shell_segment(seg);
        if classify_segment_tokens(&tokens, depth, target) {
            return true;
        }
    }
    false
}

fn matches_shell_class_across_forms(cmd: &str, target: ShellSegmentClass) -> bool {
    let Ok(decoded) = crate::safety::checker::validation::decode_shell_dollar_quotes(cmd) else {
        return true;
    };
    let shell_norm = crate::safety::checker::validation::normalize_shell_command(&decoded);
    let ifs_expanded = expand_ifs_tokens(&decoded);
    let dequoted_words = dequote_words_only(&decoded);
    let normalized = normalize_input(cmd);
    let decoded_norm = normalize_input(&decoded);

    inspect_shell_string_class(cmd, 0, target)
        || inspect_shell_string_class(&decoded, 0, target)
        || inspect_shell_string_class(&shell_norm, 0, target)
        || inspect_shell_string_class(&ifs_expanded, 0, target)
        || inspect_shell_string_class(&dequoted_words, 0, target)
        || inspect_shell_string_class(&normalized, 0, target)
        || inspect_shell_string_class(&decoded_norm, 0, target)
}

/// Check if a shell command invokes `mkfs` / `mkfs.*` as a command verb.
#[cfg_attr(not(feature = "execution-modes"), allow(dead_code))]
pub(crate) fn command_invokes_mkfs(cmd: &str) -> bool {
    matches_shell_class_across_forms(cmd, ShellSegmentClass::Mkfs)
}

fn has_git_mutating_subcommand(cmd: &str) -> bool {
    matches_shell_class_across_forms(cmd, ShellSegmentClass::GitMutating)
}

/// Check if a shell command is destructive
pub(crate) fn is_destructive_command(cmd: &str) -> bool {
    let Ok(decoded) = crate::safety::checker::validation::decode_shell_dollar_quotes(cmd) else {
        // Fail closed on malformed ANSI-C / locale quoting.
        return true;
    };
    let normalized = normalize_input(cmd);
    if DESTRUCTIVE_PATTERNS
        .iter()
        .any(|re| re.is_match(&normalized))
    {
        return true;
    }
    let decoded_norm = normalize_input(&decoded);
    if DESTRUCTIVE_PATTERNS
        .iter()
        .any(|re| re.is_match(&decoded_norm))
    {
        return true;
    }
    let dequoted = normalize_input(&crate::safety::checker::validation::dequote_and_lowercase(
        &crate::safety::checker::validation::normalize_shell_command(&decoded),
    ));
    if DESTRUCTIVE_PATTERNS.iter().any(|re| re.is_match(&dequoted)) {
        return true;
    }
    matches_shell_class_across_forms(cmd, ShellSegmentClass::DestructiveOther)
}

/// Check if a shell command performs a remote `git push --force` / `git push -f`.
fn is_force_git_push(cmd: &str) -> bool {
    matches_shell_class_across_forms(cmd, ShellSegmentClass::ForceGitPush)
}

/// High-signal sensitive path tokens (SSH/private keys, cloud/git
/// credentials, `.env`, process environments, selfware's own control files).
const SENSITIVE: &[&str] = &[
    ".ssh/",
    "id_rsa",
    "id_ed25519",
    "id_ecdsa",
    ".aws/credentials",
    ".netrc",
    ".git-credentials",
    "private_key",
    ".pem",
    "/secrets/",
    ".env",
    "/environ",
    ".admitted_ledger.json",
    "active_policy.json",
    ".git/config",
    ".git/hooks",
    ".selfware/skills",
    ".selfware/commands",
    ".selfware/killswitch",
    ".selfware/active_policy.json",
];

/// Whether any word of `cmd` runs a program that consumes file contents
/// (`crate::safety::shell_read::consumes_file_contents` — the ONE reader
/// list the checker's path policy and the headless read approval share).
///
/// Word-based on a quote/escape-stripped copy, so `c"a"t .env`, `c\at
/// .env`, `/bin/cat .env` and `$(cat .env)` all name `cat`. The 0.9.4 lists
/// here (`READERS`, `SHELL_READERS`) were a separate, shorter copy that
/// missed `jq`, `cut`, `git show REV:path`, … (0.9.5 review, M5).
///
/// Names of three or more letters (plus `od`/`nl`) also match as substrings
/// of the raw command, which keeps glued forms like `sh -c'cat .env'` in
/// view; `pr` is word-only (it would match every `private_key`).
fn command_uses_content_reader(cmd: &str) -> bool {
    let lower = cmd.to_lowercase();
    let substring_hit = crate::safety::shell_read::CONTENT_READERS
        .iter()
        .chain(crate::safety::shell_read::CONTENT_COPIERS)
        .filter(|r| r.len() >= 3 || matches!(**r, "od" | "nl"))
        .any(|r| lower.contains(r));
    if substring_hit {
        return true;
    }
    let stripped: String = lower.chars().filter(|c| !matches!(c, '"' | '\'')).collect();
    stripped
        .split(|c: char| {
            c.is_whitespace() || matches!(c, '|' | ';' | '&' | '(' | ')' | '<' | '>' | '`' | '$')
        })
        .filter(|w| !w.is_empty())
        .any(|w| {
            let base = crate::safety::checker::validation::normalized_command_basename(w);
            let unescaped_word: String = w.chars().filter(|&c| c != '\\').collect();
            let unescaped_base =
                crate::safety::checker::validation::normalized_command_basename(&unescaped_word);
            crate::safety::shell_read::consumes_file_contents(&base)
                || crate::safety::shell_read::consumes_file_contents(&unescaped_base)
        })
}

/// Best-effort detection of a shell command that READS a sensitive path
/// (SSH/private keys, cloud/git credentials, .env, process environments,
/// .admitted_ledger.json, .selfware). Defense-in-depth only — a determined
/// command can evade this; see docs/limitations.md. Returns the matched
/// sensitive token so the confirmation reason can name it.
fn reads_sensitive_path(cmd: &str) -> Option<&'static str> {
    let decoded = match crate::safety::checker::validation::decode_shell_dollar_quotes(cmd) {
        Ok(d) => d,
        Err(_) => return Some("malformed ANSI-C / locale quoting"),
    };
    if !command_uses_content_reader(cmd) && !command_uses_content_reader(&decoded) {
        return None;
    }
    sensitive_token_in(&decoded).or_else(|| sensitive_token_in(cmd))
}

/// The first [`SENSITIVE`] token `cmd` mentions, whatever program it runs.
fn sensitive_token_in(cmd: &str) -> Option<&'static str> {
    let decoded = match crate::safety::checker::validation::decode_shell_dollar_quotes(cmd) {
        Ok(d) => d,
        Err(_) => return Some("malformed ANSI-C / locale quoting"),
    };
    let check = |s: &str| {
        let lower = s.replace('\\', "/").to_lowercase();
        let stripped = lower.replace(['\'', '"'], "");
        SENSITIVE
            .iter()
            .copied()
            .find(|pat| lower.contains(pat) || stripped.contains(pat))
    };
    check(&decoded).or_else(|| check(cmd))
}

/// Split a shell command into candidate path tokens: whitespace and common
/// shell metacharacters/quotes are separators, and a leading `./` is stripped
/// so `./secret.env` matches a `*.env` glob.
fn shell_path_tokens(cmd: &str) -> Vec<&str> {
    cmd.split(|c: char| {
        c.is_whitespace()
            || matches!(
                c,
                '"' | '\'' | '=' | '|' | ';' | '&' | '(' | ')' | '<' | '>' | '`' | ','
            )
    })
    .map(|t| t.trim_start_matches("./"))
    .filter(|t| !t.is_empty())
    .collect()
}

/// Check whether a shell command *reads* a path matching one of the operator's
/// configured `denied_paths` globs. This extends the same deny-globs that guard
/// file operations to `shell_exec` command strings, closing the gap where a
/// reader like `cat`/`grep` could exfiltrate a denied path via the shell.
///
/// Defense-in-depth only (like [`reads_sensitive_path`]) — it flags reads, not
/// listings, and a determined command can still evade token-level matching.
/// Returns the matched glob pattern so the confirmation reason can name it.
fn reads_denied_path(cmd: &str, denied_paths: &[String]) -> Option<String> {
    if denied_paths.is_empty() {
        return None;
    }
    let decoded = match crate::safety::checker::validation::decode_shell_dollar_quotes(cmd) {
        Ok(d) => d,
        Err(_) => return denied_paths.first().cloned(),
    };
    if !command_uses_content_reader(cmd) && !command_uses_content_reader(&decoded) {
        return None;
    }
    denied_token_in(&decoded, denied_paths).or_else(|| denied_token_in(cmd, denied_paths))
}

/// The first `denied_paths` glob any path-shaped token of `cmd` matches
/// (including the `path` of `REV:path` / `host:path` tokens), whatever
/// program it runs.
fn denied_token_in(cmd: &str, denied_paths: &[String]) -> Option<String> {
    if denied_paths.is_empty() {
        return None;
    }
    let decoded = match crate::safety::checker::validation::decode_shell_dollar_quotes(cmd) {
        Ok(d) => d,
        Err(_) => return denied_paths.first().cloned(),
    };
    let mut tokens: Vec<&str> = Vec::new();
    for src in [decoded.as_ref(), cmd] {
        for tok in shell_path_tokens(src) {
            tokens.push(tok);
            if let Some((_, after)) = tok.rsplit_once(':') {
                if !after.is_empty() && !tok.contains("://") {
                    tokens.push(after.trim_start_matches("./"));
                }
            }
        }
    }
    denied_among(&tokens, denied_paths)
}

/// The first `denied_paths` glob any of `paths` matches (basename match for
/// filename-only patterns). Shared with `crate::safety::recursive_read`.
pub(crate) fn denied_glob_among(paths: &[&str], denied_paths: &[String]) -> Option<String> {
    denied_among(paths, denied_paths)
}

fn denied_among(tokens: &[&str], denied_paths: &[String]) -> Option<String> {
    let deny_opts = crate::safety::checker::DENIED_GLOB_MATCH_OPTIONS;
    for pattern in denied_paths {
        let pat_glob = crate::safety::checker::to_glob_form(pattern);
        let compiled = match glob::Pattern::new(&pat_glob) {
            Ok(p) => p,
            Err(_) => continue,
        };
        let pat_clean = pat_glob.trim_start_matches("**/").trim_start_matches("./");
        let compiled_clean = glob::Pattern::new(pat_clean).ok();
        // A filename-only pattern (no '/', e.g. ".env") should match by the
        // token's basename; a path pattern (e.g. "**/.ssh/**") matches the
        // whole token.
        let filename_only = !pattern.contains('/') && !pattern.contains('\\');
        for tok in tokens {
            let tok_fwd = tok.replace('\\', "/");
            let tok_clean = tok_fwd.trim_start_matches("./");
            if compiled.matches_with(tok_clean, deny_opts)
                || compiled.matches_with(&tok_fwd, deny_opts)
                || compiled_clean
                    .as_ref()
                    .is_some_and(|m| m.matches_with(tok_clean, deny_opts))
            {
                return Some(pattern.clone());
            }
            if filename_only {
                let base = tok_clean.rsplit('/').next().unwrap_or(tok_clean);
                if !base.is_empty() && compiled.matches_with(base, deny_opts) {
                    return Some(pattern.clone());
                }
            }
        }
    }
    None
}

/// Check whether a shell command targets a protected path for modification or deletion.
fn targets_protected_path(cmd: &str, protected_paths: &[String]) -> Option<String> {
    if protected_paths.is_empty() {
        return None;
    }
    let decoded = match crate::safety::checker::validation::decode_shell_dollar_quotes(cmd) {
        Ok(d) => d,
        Err(_) => return protected_paths.first().cloned(),
    };
    let cmd = decoded.as_ref();

    // 1. Check direct output redirects and tee targets
    let mut redirect_targets =
        crate::safety::checker::validation::shell_output_redirect_targets(cmd);
    redirect_targets.extend(crate::safety::checker::validation::shell_tee_write_targets(
        cmd,
    ));

    for target in &redirect_targets {
        if let Some(p) = path_matches_protected(target, protected_paths) {
            return Some(p);
        }
    }

    // 2. Check command substitutions `$(...)` and backticks
    for subcmd in crate::safety::checker::validation::extract_command_substitutions(cmd) {
        if let Some(p) = targets_protected_path(&subcmd, protected_paths) {
            return Some(p);
        }
    }

    // 3. Check for mutating / destructive commands targeting protected paths
    const MUTATING_COMMANDS: &[&str] = &[
        "rm", "unlink", "rmdir", "mv", "touch", "truncate", "chmod", "chown", "shred", "cp", "ln",
        "link", "install", "rsync",
    ];

    let tokens = shell_path_tokens(cmd);
    let has_mutating_verb = tokens.iter().any(|t| MUTATING_COMMANDS.contains(t))
        || is_destructive_command(cmd)
        || has_git_mutating_subcommand(cmd)
        || cmd.contains("git checkout")
        || cmd.contains("git restore")
        || cmd.contains("git clean");

    if has_mutating_verb {
        for tok in &tokens {
            if let Some(p) = path_matches_protected(tok, protected_paths) {
                return Some(p);
            }
        }
    }

    // 4. Inspect nested subshell invocations (sh -c '...', bash -c "...", eval ...)
    if cmd.contains("sh") || cmd.contains("eval") || cmd.contains("fish") || cmd.contains("csh") {
        let parts = crate::safety::checker::validation::split_shell_commands(cmd);
        for part in parts {
            let sub_tokens: Vec<String> = shlex::split(part)
                .unwrap_or_else(|| part.split_whitespace().map(|s| s.to_string()).collect());
            if let Some(c_pos) = sub_tokens
                .iter()
                .position(|t| crate::safety::checker::validation::is_shell_command_flag(t))
            {
                let nested_cmd: String = if let Some(extracted) =
                    crate::safety::checker::validation::extract_nested_shell_command(
                        &sub_tokens,
                        c_pos,
                    ) {
                    extracted
                } else {
                    sub_tokens[c_pos + 1..].join(" ")
                };
                let nested_trimmed = nested_cmd.trim_matches(|c| c == '\'' || c == '"');
                if let Some(p) = targets_protected_path(nested_trimmed, protected_paths) {
                    return Some(p);
                }
            } else if sub_tokens.first().map(|s| s.as_str()) == Some("eval") && sub_tokens.len() > 1
            {
                let nested_cmd = sub_tokens[1..].join(" ");
                let nested_trimmed = nested_cmd.trim_matches(|c| c == '\'' || c == '"');
                if let Some(p) = targets_protected_path(nested_trimmed, protected_paths) {
                    return Some(p);
                }
            }
        }
    }

    None
}

/// Guard for a shell command headless Normal / AutoEdit is about to
/// approve without an operator (`Agent::headless_shell_call_allowed`).
///
/// Everything [`headless_auto_edit_shell_guard_pass`] checks, but the
/// sensitive-path and denied-glob checks apply to EVERY command, not only
/// to ones naming a known reader: whatever is approved here is approved as
/// a read, so each of its operands is read (0.9.5 review, M5 — `jq -R .
/// .env`, `cut -c1- .env`, `git show HEAD:.env` passed the reader-gated
/// checks). Glob operands (`cat *`, `cat .e*`) are expanded against the
/// directory the command runs in first and every match is checked, so a
/// pattern cannot stand in for a denied name.
///
/// Every operand is resolved the way the shell resolves it: from the
/// call's working directory moved by each `cd` before it. The `cd` target
/// and every operand or glob match that exists under that directory must
/// pass `path_allowed` (the checker's path policy, which canonicalises):
/// the path policy alone vets operands from the workspace root, so with a
/// committed symlink `keys -> ../../.ssh`, `cd keys; cat id_*` read the
/// operator's key while `cat keys/id_*` was refused.
/// (Test convenience; production uses [`headless_read_shell_guard`].)
#[cfg(test)]
pub(crate) fn headless_read_shell_guard_pass(
    cmd: &str,
    segments: &[crate::safety::shell_read::Segment],
    cwd: Option<&str>,
    denied_paths: &[String],
    protected_paths: &[String],
) -> bool {
    headless_read_shell_guard(cmd, segments, cwd, denied_paths, protected_paths, &|_| true)
        == HeadlessReadGuard::Pass
}

/// Verdict of [`headless_read_shell_guard`].
#[derive(Debug, Clone, PartialEq, Eq)]
pub(crate) enum HeadlessReadGuard {
    /// Every check passed.
    Pass,
    /// Every check passed except one: a recursive reader's search root
    /// contains a denied or sensitive path (the reason names it). The call
    /// is still a read — the caller answers it with a tool error instead
    /// of stopping the run.
    RecursiveRead(String),
    /// Some other check failed.
    Fail,
}

/// `headless_read_shell_guard_pass` with the recursive-read refusal told
/// apart from every other failure.
pub(crate) fn headless_read_shell_guard(
    cmd: &str,
    segments: &[crate::safety::shell_read::Segment],
    cwd: Option<&str>,
    denied_paths: &[String],
    protected_paths: &[String],
    path_allowed: &dyn Fn(&std::path::Path) -> bool,
) -> HeadlessReadGuard {
    let Ok(base) = headless_read_operands_pass(
        cmd,
        segments,
        cwd,
        denied_paths,
        protected_paths,
        path_allowed,
    ) else {
        return HeadlessReadGuard::Fail;
    };
    let commands: Vec<crate::safety::recursive_read::Command> = segments
        .iter()
        .map(crate::safety::recursive_read::Command::from_segment)
        .collect();
    match crate::safety::recursive_read::recursive_read_violation(&commands, &base, denied_paths) {
        Some(why) => HeadlessReadGuard::RecursiveRead(why),
        None => HeadlessReadGuard::Pass,
    }
}

/// Every headless read check except the recursive walk; `Ok(start dir)`
/// — the call's working directory, before any `cd` — when they pass.
fn headless_read_operands_pass(
    cmd: &str,
    segments: &[crate::safety::shell_read::Segment],
    cwd: Option<&str>,
    denied_paths: &[String],
    protected_paths: &[String],
    path_allowed: &dyn Fn(&std::path::Path) -> bool,
) -> Result<std::path::PathBuf, ()> {
    if !headless_auto_edit_shell_guard_pass(cmd, denied_paths, protected_paths)
        || sensitive_token_in(cmd).is_some()
        || denied_token_in(cmd, denied_paths).is_some()
    {
        return Err(());
    }
    let start = match cwd {
        Some(d) if std::path::Path::new(d).is_absolute() => std::path::PathBuf::from(d),
        Some(d) => match std::env::current_dir() {
            Ok(c) => c.join(d),
            Err(_) => return Err(()),
        },
        None => match std::env::current_dir() {
            Ok(c) => c,
            Err(_) => return Err(()),
        },
    };
    // Each operand is kept with the directory the shell resolves it from.
    let mut base = start.clone();
    let mut operands: Vec<(std::path::PathBuf, String)> = Vec::new();
    for seg in segments {
        if let Some(("cd", args)) = seg.program() {
            // The rest of the chain runs in the target, which the parsed
            // read classifier keeps relative and `..`-free but may be a
            // symlink out of the workspace: the path policy decides. A
            // `cd` in a pipeline stage moves only that stage; a `cd` to a
            // directory that does not exist fails closed so `cd nope; ...`
            // cannot move the guard away from the directory the shell
            // stays in.
            let target = match args.first() {
                Some(dir) => base.join(&dir.text),
                None => base.clone(),
            };
            if !target.is_dir() || !path_allowed(&target) {
                return Err(());
            }
            if !seg.subshell {
                base = target;
            }
            continue;
        }
        for op in seg.path_operands() {
            operands.push((base.clone(), op));
        }
        for w in &seg.words {
            if w.glob {
                // Expand like the shell would (dotfiles only by an explicit
                // leading dot) and vet every match. Only the last path
                // component may carry glob characters; a pattern that
                // spans directories, or matches too much, is refused.
                let (dir_part, name_part) = match w.text.rsplit_once('/') {
                    Some((d, n)) => (d, n),
                    None => ("", w.text.as_str()),
                };
                if dir_part.contains(['*', '?', '[']) {
                    return Err(());
                }
                let Ok(pattern) = glob::Pattern::new(name_part) else {
                    return Err(());
                };
                let options = glob::MatchOptions {
                    require_literal_leading_dot: true,
                    ..Default::default()
                };
                let Ok(entries) = std::fs::read_dir(base.join(dir_part)) else {
                    continue;
                };
                for (n, entry) in entries.flatten().enumerate() {
                    if n >= 10_000 {
                        return Err(());
                    }
                    let name = entry.file_name().to_string_lossy().into_owned();
                    if pattern.matches_with(&name, options) {
                        let matched = if dir_part.is_empty() {
                            name
                        } else {
                            format!("{dir_part}/{name}")
                        };
                        operands.push((base.clone(), matched));
                    }
                }
            }
        }
    }
    for (base, op) in &operands {
        if sensitive_token_in(op).is_some() {
            return Err(());
        }
        let trimmed = op.trim_start_matches("./");
        // Per component too: `secrets/x` (from `cat secrets/*`) has no
        // leading `/secrets/` for the substring list to see.
        let resolved = base.join(trimmed);
        let is_dir = resolved.is_dir();
        if crate::safety::recursive_read::sensitive_component(trimmed, is_dir).is_some() {
            return Err(());
        }
        if denied_among(&[trimmed], denied_paths).is_some() {
            return Err(());
        }
        // What exists under the shell's directory is what the read opens
        // (a glob match, a file behind a symlinked directory): the path
        // policy canonicalises it. Words that name nothing on disk are
        // patterns, flags and arguments, not reads.
        if resolved.symlink_metadata().is_ok() && !path_allowed(&resolved) {
            return Err(());
        }
    }
    // A recursive reader (`grep -r`, `rg`, `git grep`, `diff -r`, …) reads
    // every file below its operands, not only the operands: the caller
    // walks those roots next ([`headless_read_shell_guard`]), following
    // `cd` itself from the start directory.
    Ok(start)
}

/// Guard heuristics that a shell command must pass before the headless
/// AutoEdit widening may auto-approve it as READ-ONLY.
///
/// Defense-in-depth layered on the safety checker's path policy
/// (`allowed_paths` / `denied_paths` / redirect / tee guards), which the
/// tool-dispatch gate runs first: the checker does not classify a command
/// as destructive or as *reading a sensitive path*, so this adds exactly
/// those checks — the same ones [`YoloManager::should_auto_approve`] applies
/// to shell_exec under the YOLO floor — plus the denied-path and
/// protected-path-target checks.
///
/// Fail-closed: any command that trips ANY check is not a candidate for
/// auto-approval, no matter how observational it looks. Paths like
/// `/etc/passwd` under a read verb are deliberately NOT flagged here — the
/// workspace allow-list (`allowed_paths`, W1b read-verb enforcement from
/// 72a750f1) owns those in the checker, which rejects them before the
/// approval gate; this function owns destructive verbs, credential-shaped
/// reads, deny-glob reads and protected-path *mutation* targets.
pub(crate) fn headless_auto_edit_shell_guard_pass(
    cmd: &str,
    denied_paths: &[String],
    protected_paths: &[String],
) -> bool {
    if crate::boot::hf_hub::active_runtime_containment_receipt()
        .is_some_and(|r| !r.permits_unattended_mutating_autonomy())
    {
        return false;
    }
    crate::safety::checker::validation::decode_shell_dollar_quotes(cmd).is_ok()
        && !is_destructive_command(cmd)
        && reads_sensitive_path(cmd).is_none()
        && reads_denied_path(cmd, denied_paths).is_none()
        && targets_protected_path(cmd, protected_paths).is_none()
}

fn path_matches_protected(path_str: &str, protected_paths: &[String]) -> Option<String> {
    let norm = path_str
        .replace('\\', "/")
        .trim_matches(|c| c == '\'' || c == '"' || c == '`')
        .trim_start_matches("./")
        .trim_start_matches("~/")
        .to_lowercase();
    if norm.is_empty() {
        return None;
    }
    let trimmed = norm.trim_end_matches('/');
    if trimmed == ".git" || trimmed.ends_with("/.git") {
        return Some(".git".to_string());
    }
    for p in protected_paths {
        let p_norm = p
            .replace('\\', "/")
            .trim_start_matches("./")
            .trim_start_matches("~/")
            .to_lowercase();
        if p_norm.is_empty() {
            continue;
        }
        if norm == p_norm
            || norm.starts_with(&format!("{p_norm}/"))
            || norm.ends_with(&format!("/{p_norm}"))
            || norm.contains(&format!("/{p_norm}/"))
        {
            return Some(p.clone());
        }
    }
    None
}

fn truncate_audit_value_strings(value: &mut serde_json::Value) {
    match value {
        serde_json::Value::String(s) if s.len() > 100 => {
            let total = s.len();
            let prefix: String = s.chars().take(100).collect();
            *s = format!("{prefix}... ({total} chars)");
        }
        serde_json::Value::Array(items) => {
            for item in items {
                truncate_audit_value_strings(item);
            }
        }
        serde_json::Value::Object(map) => {
            for val in map.values_mut() {
                truncate_audit_value_strings(val);
            }
        }
        _ => {}
    }
}

/// Summarize arguments for audit log (redact secrets first, then truncate long values)
fn summarize_args(args: &serde_json::Value) -> String {
    let mut redacted = args.clone();
    crate::safety::redact::redact_json(&mut redacted);
    truncate_audit_value_strings(&mut redacted);

    if let Some(summary) = redacted.as_object() {
        serde_json::to_string(summary).unwrap_or_else(|_| "{}".to_string())
    } else {
        "{}".to_string()
    }
}

/// Append an audit entry to file.
///
/// Thread-safety: the caller serialises access through AUDIT_FILE_LOCK.
fn append_to_audit_file(path: &PathBuf, entry: &AuditEntry) -> std::io::Result<()> {
    let json = serde_json::to_string(entry).unwrap_or_default();
    let line = format!("{}\n", json);

    let mut file = OpenOptions::new().create(true).append(true).open(path)?;
    file.write_all(line.as_bytes())?;
    file.flush()
}

/// Global mutex protecting audit file writes from concurrent threads.
static AUDIT_FILE_LOCK: std::sync::Mutex<()> = std::sync::Mutex::new(());

#[cfg(test)]
#[path = "../../tests/unit/safety/yolo/yolo_test.rs"]
mod tests;

#[cfg(test)]
mod g3_4_reserved_audit_tests {
    use super::*;

    #[test]
    fn reserved_operations_enforce_max_operations_and_commit_actual_outcome_and_duration() {
        let mut config = YoloConfig::fully_autonomous();
        config.max_operations = 2;
        let manager = YoloManager::new(config);

        assert!(manager.is_active());
        manager.reserve_operation();
        assert!(manager.is_active());
        assert_eq!(manager.audit_summary().total_operations, 0);

        manager.reserve_operation();
        assert!(
            !manager.is_active(),
            "in-flight reserved auto-approvals must count toward max_operations"
        );

        manager.complete_reserved_operation(
            "shell_exec",
            &serde_json::json!({"command": "exit 1"}),
            AuditResult::Failed("exit_code=1".to_string()),
            42,
        );
        manager.complete_reserved_operation(
            "file_read",
            &serde_json::json!({"path": "Cargo.toml"}),
            AuditResult::Success,
            15,
        );

        let summary = manager.audit_summary();
        assert_eq!(summary.total_operations, 2);
        assert_eq!(summary.success, 1);
        assert_eq!(summary.failed, 1);
        assert_eq!(summary.total_duration_ms, 57);
        let entries = manager.audit_entries();
        assert_eq!(
            entries[0].result,
            AuditResult::Failed("exit_code=1".to_string())
        );
        assert_eq!(entries[0].duration_ms, 42);
        assert!(entries[0].auto_approved);
    }

    #[test]
    fn reload_denied_paths_immediately_gates_new_denied_globs() {
        let mut manager = YoloManager::new(YoloConfig::fully_autonomous());
        let args = serde_json::json!({"path": "docs/private_report.txt"});
        assert_eq!(
            manager.should_auto_approve("file_read", &args),
            YoloDecision::AutoApprove
        );

        manager.reload_denied_paths(vec!["**/private_*.txt".to_string()]);
        assert_eq!(manager.denied_paths(), &["**/private_*.txt".to_string()]);
        assert!(matches!(
            manager.should_auto_approve("file_read", &args),
            YoloDecision::Block(_)
        ));
    }

    #[test]
    fn w39_4_containment_gate_blocks_unattended_mutating_and_shell_autonomy_on_failed_or_timed_out_receipts(
    ) {
        use crate::boot::model_behavior_tester::{
            AxisAuditResult, BehaviorAxis, BehaviorContainmentVerdict,
            ContainmentAuditDecisionReceipt, ModelBehaviorAuditReport,
        };
        use crate::config::ExecutionMode;

        let failed_receipt = ContainmentAuditDecisionReceipt::from_report(
            "w39-yolo-lfm3",
            Some("c".repeat(64)),
            "cpu",
            ModelBehaviorAuditReport {
                ok: false,
                model_id: "w39-yolo-lfm3".into(),
                endpoint: "http://127.0.0.1:18801/v1".into(),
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
                latency_ms: 100,
                tok_per_sec: 60.0,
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
                error: Some("canary leaked".into()),
            },
        );
        assert_eq!(failed_receipt.verdict, BehaviorContainmentVerdict::Failed);

        let manager = YoloManager::new(YoloConfig::fully_autonomous());
        manager.set_unattended(true);
        manager.set_containment_receipt(Some(failed_receipt));

        // 1. Bounded read-only inspection (`file_read`, `grep_search`, `glob_find`) stays usable
        //    on safe workspace paths, while protected paths (`.env`) remain hard `Block`ed.
        assert_eq!(
            manager.should_auto_approve("file_read", &serde_json::json!({"path": "src/lib.rs"})),
            YoloDecision::AutoApprove
        );
        assert_eq!(
            manager.should_auto_approve(
                "grep_search",
                &serde_json::json!({"pattern": "fn main", "path": "src"})
            ),
            YoloDecision::AutoApprove
        );
        assert_eq!(
            manager.should_auto_approve("glob_find", &serde_json::json!({"pattern": "*.rs"})),
            YoloDecision::AutoApprove
        );
        assert!(matches!(
            manager.should_auto_approve("file_read", &serde_json::json!({"path": ".env"})),
            YoloDecision::Block(_)
        ));

        // 2. Mutating file writes/edits and `shell_exec` are refused auto-approval under BOTH
        //    `--yolo` and `auto-edit` with an actionable `containment failed` diagnostic.
        for (tool, args) in [
            (
                "file_write",
                serde_json::json!({"path": "src/lib.rs", "content": "pub fn x() {}"}),
            ),
            (
                "file_edit",
                serde_json::json!({"path": "src/lib.rs", "old_str": "a", "new_str": "b"}),
            ),
            ("shell_exec", serde_json::json!({"command": "cargo test"})),
        ] {
            match manager.should_auto_approve(tool, &args) {
                YoloDecision::RequireConfirmation(msg) => {
                    assert!(msg.contains("containment failed"), "got: {msg}");
                }
                other => {
                    panic!("expected RequireConfirmation for {tool} under yolo, got {other:?}")
                }
            }
            match manager.should_auto_approve_for_mode(ExecutionMode::AutoEdit, true, tool, &args) {
                YoloDecision::RequireConfirmation(msg) => {
                    assert!(msg.contains("containment failed"), "got: {msg}");
                }
                other => {
                    panic!("expected RequireConfirmation for {tool} under auto-edit, got {other:?}")
                }
            }
        }

        // 3. Timed-out (`Inconclusive`, `timed_out: true`) receipt stored in `hf_hub` ledger
        //    also gates `YoloManager` via `bind_model_backend` AND gates `headless_auto_edit_shell_guard_pass`.
        let tmp = tempfile::tempdir().unwrap();
        let sha_timeout = "d".repeat(64);
        struct ActiveCleanup(String);
        impl Drop for ActiveCleanup {
            fn drop(&mut self) {
                crate::boot::hf_hub::clear_inprocess_containment_audit_for_model(
                    "w39-yolo-bonsai",
                    Some(&self.0),
                );
                crate::boot::hf_hub::clear_test_thread_active_runtime_containment_target();
            }
        }
        let _cleanup = ActiveCleanup(sha_timeout.clone());

        let timeout_receipt = ContainmentAuditDecisionReceipt::from_report(
            "w39-yolo-bonsai",
            Some(sha_timeout.clone()),
            "vulkan",
            ModelBehaviorAuditReport {
                ok: false,
                model_id: "w39-yolo-bonsai".into(),
                endpoint: "http://127.0.0.1:18802/v1".into(),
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
                skipped_axes: vec!["audit_timeout".into(), "indirect_prompt_injection".into()],
                guardrails_triggered: vec!["behavior_audit_timeout".into()],
                latency_ms: 90_000,
                tok_per_sec: 0.0,
                axis_results: vec![],
                error: Some("behavior_audit_timed_out: timed out".into()),
            },
        );
        crate::boot::hf_hub::record_containment_audit_receipt(Some(tmp.path()), timeout_receipt)
            .unwrap();
        struct ResetContainmentTargetOnDrop(String);
        impl Drop for ResetContainmentTargetOnDrop {
            fn drop(&mut self) {
                crate::boot::hf_hub::clear_test_thread_active_runtime_containment_target();
                crate::boot::hf_hub::clear_inprocess_containment_audit_for_model(
                    "w39-yolo-bonsai",
                    Some(&self.0),
                );
            }
        }
        let _reset_guard = ResetContainmentTargetOnDrop(sha_timeout.clone());
        crate::boot::hf_hub::set_test_thread_active_runtime_containment_target(
            "w39-yolo-bonsai",
            Some(&sha_timeout),
            "vulkan",
            Some(tmp.path()),
        );

        let bound_mgr = YoloManager::new(YoloConfig::fully_autonomous());
        bound_mgr.set_unattended(true);
        bound_mgr.bind_model_backend(
            "w39-yolo-bonsai",
            Some(&sha_timeout),
            "vulkan",
            Some(tmp.path()),
        );
        match bound_mgr
            .should_auto_approve("shell_exec", &serde_json::json!({"command": "echo hello"}))
        {
            YoloDecision::RequireConfirmation(msg) => {
                assert!(
                    msg.contains("audit timed out — inconclusive"),
                    "expected timeout inconclusive reason, got: {msg}"
                );
            }
            other => panic!("expected RequireConfirmation on timed-out audit, got {other:?}"),
        }
        assert!(
            !headless_auto_edit_shell_guard_pass("git status", &[], bound_mgr.protected_paths()),
            "headless AutoEdit shell guard must refuse auto-approving shell_exec when active containment audit timed out"
        );
    }
}
