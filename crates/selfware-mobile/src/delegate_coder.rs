//! On-Device Track 4B `delegate_coder` Execution Engine & Pure-Rust Static Verifiers.
//!
//! Wires FunctionGemma's registered `delegate_coder` tool to a real, bounded (`1..=3`
//! iteration) execution loop backed by [`WorkspaceScm`], FIPS 204 `ML-DSA-65` signed
//! commits, hardened RAM/thermal/battery residency gating (`DualResident >= 2,800 MiB`,
//! `SingleResidentSwap 1,750..=2,799 MiB`, hard refusal `< 1,750 MiB`), and pure-Rust
//! App Store 2.5.2 / Android W^X compliant static verifiers (`0 B` cloud egress).
//!
//! # Honest Verification Scope (`AGENTS.md` Rule 3)
//! Mobile OS sandboxes forbid spawning `rustc`/`cargo` on-device:
//! - Local execution (`target: "tier2_lfm3"`) ALWAYS stamps
//!   `verification_scope = "on_device_static_structural"` and NEVER claims `cargo test`
//!   or `cargo check` executed locally.
//! - Requests specifying `verify_cmd: "cargo_test"` or `"cargo_check"` (or
//!   `target: "paired_lan"`) automatically escalate to `target: "paired_lan"` with
//!   `verification_scope = "pq_attested_lan_node"`, failing closed with
//!   `status = "requires_lan_pairing"` under [`PrivacyMode::SovereignDeviceOnly`].

use std::collections::{BTreeMap, BTreeSet};
use std::time::{SystemTime, UNIX_EPOCH};

use serde::{Deserialize, Serialize};
use serde_json::Value;

use crate::micro_app::{validate_micro_app_bundle, MicroAppBundle};
use crate::neural::{MobileNeuralRuntime, Track4bResidencyTier};
use crate::pq_identity::PqIdentityMaterial;
use crate::privacy::PrivacyMode;
use crate::voice_router::ThermalState;
use crate::workspace_scm::{
    normalize_virtual_path, validate_workspace_id, WorkspaceScm, WorkspaceScmError,
};

/// Canonical verification scope stamped on every local on-device static/structural check.
pub const VERIFICATION_SCOPE_ON_DEVICE_STATIC: &str = "on_device_static_structural";

/// Canonical verification scope stamped when execution escalates to a PQ-attested LAN node.
pub const VERIFICATION_SCOPE_PAIRED_LAN: &str = "pq_attested_lan_node";

/// Sensitive virtual path patterns unconditionally blocked by `delegate_coder` (`REFUSED[denied_path]`).
pub const DENIED_PATHS: &[&str] = &[".env", ".git", "pq_root", "vault.key", ".."];

/// Execution target for a `delegate_coder` request.
#[derive(Debug, Clone, Copy, PartialEq, Eq, Serialize, Deserialize)]
#[serde(rename_all = "snake_case")]
pub enum DelegateCoderTarget {
    /// Local on-device Tier 2 specialist coder (`<= 1.7B` GGUF, static/structural verification).
    Tier2Lfm3,
    /// Optional PQ-attested private LAN workstation node (required for `cargo_test` / `cargo_check`).
    PairedLan,
}

impl DelegateCoderTarget {
    /// Stable wire identifier (`"tier2_lfm3"` or `"paired_lan"`).
    pub const fn as_str(self) -> &'static str {
        match self {
            Self::Tier2Lfm3 => "tier2_lfm3",
            Self::PairedLan => "paired_lan",
        }
    }

    /// Parse a wire string (case-insensitive) into a [`DelegateCoderTarget`].
    pub fn from_wire_str(raw: &str) -> Self {
        match raw.trim().to_ascii_lowercase().as_str() {
            "paired_lan" | "lan" | "lan_node" => Self::PairedLan,
            _ => Self::Tier2Lfm3,
        }
    }
}

/// Verification command requested for a `delegate_coder` session.
#[derive(Debug, Clone, Copy, PartialEq, Eq, Serialize, Deserialize)]
#[serde(rename_all = "snake_case")]
pub enum DelegateVerifyCmd {
    /// Pure-Rust static Rust lexer, delimiter balance, and sandbox policy audit.
    SyntaxCheck,
    /// Full [`validate_micro_app_bundle`] SWL schema & Air-Gap guardrail verification.
    SwlValidate,
    /// Pure-Rust SwiftUI / Jetpack Compose delimiter, WebView-ban, and declarative audit.
    UiAudit,
    /// Full `cargo test` compilation & test execution — ALWAYS escalates to `paired_lan`.
    CargoTest,
    /// Full `cargo check` type-check — ALWAYS escalates to `paired_lan`.
    CargoCheck,
}

impl DelegateVerifyCmd {
    /// Stable wire identifier.
    pub const fn as_str(self) -> &'static str {
        match self {
            Self::SyntaxCheck => "syntax_check",
            Self::SwlValidate => "swl_validate",
            Self::UiAudit => "ui_audit",
            Self::CargoTest => "cargo_test",
            Self::CargoCheck => "cargo_check",
        }
    }

    /// Parse a wire string (case-insensitive) into a [`DelegateVerifyCmd`].
    pub fn from_wire_str(raw: &str) -> Self {
        match raw.trim().to_ascii_lowercase().as_str() {
            "swl_validate" | "swl" => Self::SwlValidate,
            "ui_audit" | "swiftui_audit" | "compose_audit" => Self::UiAudit,
            "cargo_test" => Self::CargoTest,
            "cargo_check" => Self::CargoCheck,
            _ => Self::SyntaxCheck,
        }
    }

    /// Returns `true` when this verification command requires a paired LAN workstation.
    pub const fn requires_lan_escalation(self) -> bool {
        matches!(self, Self::CargoTest | Self::CargoCheck)
    }
}

/// Residency mode selected for a `delegate_coder` invocation.
#[derive(Debug, Clone, Copy, PartialEq, Eq, Serialize, Deserialize)]
#[serde(rename_all = "snake_case")]
pub enum CoderResidencyMode {
    /// `>= 2,800 MiB` live RAM, nominal/fair thermal: router pinned alongside Tier 2 coder.
    DualResident,
    /// `1,750..=2,799 MiB` live RAM (or serious thermal): router evicted prior to coder run.
    SingleResidentSwap,
    /// Escalated to PQ-attested paired LAN workstation (`cargo_test`, `cargo_check`, or explicit `paired_lan`).
    EscalatedPairedLan,
    /// Refused locally due to `< 1,750 MiB` headroom, `ThermalState::Critical`, or unplugged low battery.
    RefusedInsufficientHeadroom,
}

/// Live device telemetry input consumed by [`execute_delegate_coder`] for residency gating.
#[derive(Debug, Clone, Copy, PartialEq, Eq, Serialize, Deserialize)]
pub struct DelegateResidencyInput {
    /// Live available RAM / iOS Jetsam ceiling in MiB.
    pub available_ram_mb: u64,
    /// Current OS thermal pressure state.
    pub thermal_state: ThermalState,
    /// Battery state-of-charge percentage (`0..=100`).
    pub battery_pct: u8,
    /// `true` when connected to external power / charging.
    pub plugged_in: bool,
}

impl Default for DelegateResidencyInput {
    fn default() -> Self {
        Self {
            available_ram_mb: 4_096,
            thermal_state: ThermalState::Nominal,
            battery_pct: 100,
            plugged_in: true,
        }
    }
}

/// Single line-range patch proposal applied via [`WorkspaceScm::patch_lines`].
#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
pub struct DelegatePatchProposal {
    /// Relative virtual workspace file path (e.g. `"src/calc.rs"`).
    pub rel_path: String,
    /// 1-based inclusive start line in the target file.
    pub start_line: usize,
    /// 1-based inclusive end line (`end_line < start_line` inserts before `start_line`).
    pub end_line: usize,
    /// Expected `>= 8`-hex SHA-256 prefix of the `±1`-line context window.
    pub expected_ctx_sha256: String,
    /// Replacement UTF-8 text spliced in place of `start_line..=end_line`.
    pub replacement: String,
    /// Optional expected `>= 8`-hex full-file SHA-256 prefix guard.
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub expected_file_sha256: Option<String>,
}

const fn default_max_iterations() -> u8 {
    3
}

/// Structured input request for [`execute_delegate_coder`].
#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
pub struct DelegateCoderRequest {
    /// Requested execution target (`tier2_lfm3` or `paired_lan`).
    pub target: DelegateCoderTarget,
    /// Target encrypted workspace identifier (`^[a-z0-9][a-z0-9_-]{0,47}$`).
    pub workspace_id: String,
    /// Target relative file paths scoped for this coding session.
    #[serde(default)]
    pub target_files: Vec<String>,
    /// Concise task specification / commit summary.
    #[serde(default)]
    pub spec: String,
    /// Verification command to run (`syntax_check`, `swl_validate`, `ui_audit`, `cargo_test`, `cargo_check`).
    pub verify_cmd: DelegateVerifyCmd,
    /// Bounded iteration cap (clamped to `1..=3` at execution time).
    #[serde(default = "default_max_iterations")]
    pub max_iterations: u8,
    /// Concrete surgical `patch_lines` proposals to execute (empty triggers residency check + read-only static audit/staging).
    #[serde(default)]
    pub proposals: Vec<DelegatePatchProposal>,
}

impl DelegateCoderRequest {
    /// Parse a [`DelegateCoderRequest`] from FunctionGemma / FFI JSON tool arguments.
    ///
    /// Supports both the compact comma-separated wire format (`"target_files": "src/a.rs,src/b.rs"`)
    /// and a JSON array (`"target_files": ["src/a.rs", "src/b.rs"]`).
    pub fn from_tool_args(args: &Value) -> Self {
        let target = args
            .get("target")
            .and_then(Value::as_str)
            .map(DelegateCoderTarget::from_wire_str)
            .unwrap_or(DelegateCoderTarget::Tier2Lfm3);
        let workspace_id = args
            .get("workspace_id")
            .and_then(Value::as_str)
            .unwrap_or("default_workspace")
            .trim()
            .to_string();
        let target_files = match args.get("target_files") {
            Some(Value::String(s)) => s
                .split(',')
                .map(str::trim)
                .filter(|p| !p.is_empty())
                .map(str::to_string)
                .collect(),
            Some(Value::Array(arr)) => arr
                .iter()
                .filter_map(Value::as_str)
                .map(str::trim)
                .filter(|p| !p.is_empty())
                .map(str::to_string)
                .collect(),
            _ => Vec::new(),
        };
        let spec = args
            .get("spec")
            .and_then(Value::as_str)
            .unwrap_or("")
            .trim()
            .to_string();
        let verify_cmd = args
            .get("verify_cmd")
            .and_then(Value::as_str)
            .map(DelegateVerifyCmd::from_wire_str)
            .unwrap_or(DelegateVerifyCmd::SyntaxCheck);
        let max_iterations = args
            .get("max_iterations")
            .and_then(Value::as_u64)
            .map(|n| n.clamp(1, 3) as u8)
            .unwrap_or(3);
        let proposals = args
            .get("proposals")
            .and_then(|v| serde_json::from_value::<Vec<DelegatePatchProposal>>(v.clone()).ok())
            .unwrap_or_default();

        Self {
            target,
            workspace_id,
            target_files,
            spec,
            verify_cmd,
            max_iterations,
            proposals,
        }
    }
}

/// Typed result emitted by the pure-Rust on-device static/structural verifiers.
#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
pub struct DelegateStaticCheckResult {
    /// `true` iff zero structural, syntactic, or security guardrail errors were detected.
    pub passed: bool,
    /// Identifier of the static verifier that ran (e.g. `"rust_syntax_static"`).
    pub verifier: String,
    /// Honest verification scope (always `"on_device_static_structural"` for local verifiers).
    pub verification_scope: String,
    /// Human-readable error or violation diagnostics (`empty` when `passed == true`).
    #[serde(default)]
    pub diagnostics: Vec<String>,
}

/// Structured, honest execution receipt returned by [`execute_delegate_coder`].
#[derive(Debug, Clone, PartialEq, Serialize, Deserialize)]
pub struct DelegateCoderReceipt {
    /// `true` iff the requested action completed cleanly (verified commit, clean audit, or staged LAN handoff).
    pub ok: bool,
    /// Machine-readable execution status (`"committed_verified_static"`, `"rolled_back_verification_failed"`, `"refused_denied_path"`, `"refused_insufficient_headroom"`, `"requires_lan_pairing"`, `"delegation_staged_lan"`, `"static_audit_passed"`, `"static_audit_failed"`, `"delegation_staged"`, etc.).
    pub status: String,
    /// Target encrypted workspace identifier.
    pub workspace_id: String,
    /// Ephemeral branch name (`sw-delegate/<unix_ts>`) created during patch execution, if any.
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub ephemeral_branch: Option<String>,
    /// Selected residency mode applied to this invocation.
    pub residency_mode: CoderResidencyMode,
    /// `true` iff a resident FunctionGemma router was evicted via `advise_release_weight_pages()` for `SingleResidentSwap`.
    pub router_evicted_for_swap: bool,
    /// Honest verification scope (`"on_device_static_structural"` or `"pq_attested_lan_node"`).
    pub verification_scope: String,
    /// Number of bounded edit/verify iterations executed (`0..=3`).
    pub iterations_run: u8,
    /// Number of surgical `patch_lines` operations applied before commit or rollback.
    pub patches_applied: usize,
    /// Number of stale `PatchContextMismatch` errors repaired by re-reading `compute_line_context_sha256`.
    pub context_mismatch_repairs: usize,
    /// FIPS 204 `ML-DSA-65` signed commit ID recorded on pass (`None` if unsigned, audited, staged, refused, or rolled back).
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub pq_signed_commit_id: Option<String>,
    /// `true` iff the workspace was atomically rolled back to its pre-branch head on failure.
    pub rolled_back: bool,
    /// Ordered diagnostics, verifier messages, and audit notes.
    #[serde(default)]
    pub diagnostics: Vec<String>,
    /// On-device neural model identifier that generated patch proposals (`None` when deterministic/audit/staged).
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub neural_model_id: Option<String>,
    /// Compute backend that executed neural patch generation (`apple-metal`, `cpu-simd`, etc.).
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub neural_backend: Option<String>,
    /// Measured decode throughput in tokens/second across neural generation iterations.
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub neural_decode_tps: Option<f64>,
    /// Total completion tokens generated by the neural coder across iterations (`0` when non-neural).
    #[serde(default)]
    pub neural_generated_tokens: usize,
    /// Total external cloud bytes transmitted (`0` invariant).
    pub cloud_egress_bytes: u64,
}

/// Validate a virtual relative path against [`DENIED_PATHS`] and [`normalize_virtual_path`].
///
/// Fails closed with a `REFUSED[denied_path]` message on `.env` / `.env.*`, `.git` / `.git*`,
/// `pq_root` / `.swpq`, `vault.key`, path traversal (`..`), absolute paths, or NUL/backslash bytes.
pub fn check_denied_path(rel_path: &str) -> Result<String, String> {
    let trimmed = rel_path.trim();
    if trimmed.is_empty() {
        return Err("REFUSED[denied_path]: empty path is forbidden".to_string());
    }
    if trimmed.starts_with('/')
        || trimmed.starts_with('\\')
        || trimmed.contains('\\')
        || trimmed.contains('\0')
        || trimmed.contains("..")
    {
        return Err(format!(
            "REFUSED[denied_path]: path '{trimmed}' violates confinement or contains traversal '..'"
        ));
    }

    for seg in trimmed.split('/') {
        let lower = seg.to_ascii_lowercase();
        if lower == "." || lower == ".." {
            return Err(format!(
                "REFUSED[denied_path]: path '{trimmed}' contains traversal segment '{seg}'"
            ));
        }
        if lower == ".env" || lower.starts_with(".env.") || lower.ends_with(".env") {
            return Err(format!(
                "REFUSED[denied_path]: secret environment file '{trimmed}' is protected"
            ));
        }
        if lower == ".git" || lower == ".gitconfig" || lower == ".git-credentials" {
            return Err(format!(
                "REFUSED[denied_path]: repository metadata path '{trimmed}' is protected"
            ));
        }
        if lower.contains("pq_root") || lower.ends_with(".swpq") || lower == "pq_identity.enc" {
            return Err(format!(
                "REFUSED[denied_path]: post-quantum key material path '{trimmed}' is protected"
            ));
        }
        if lower == "vault.key" || lower == "device.key" || lower == "vault_key" {
            return Err(format!(
                "REFUSED[denied_path]: vault key path '{trimmed}' is protected"
            ));
        }
    }

    normalize_virtual_path(trimmed)
        .map_err(|e| format!("REFUSED[denied_path]: invalid virtual path '{trimmed}': {e}"))
}

/// Pure-Rust static syntax & mobile sandbox policy verifier for Rust source files.
///
/// Performs balanced delimiter (`()`, `[]`, `{}`), string/raw-string/char-vs-lifetime, and
/// nested block-comment lexing, and checks for forbidden mobile sandbox patterns
/// (`std::process::Command` / `process::Command`, hardcoded `https://` / `http://` exfil
/// literals in sovereign code, and empty/unclosed blocks). Runs in `0 B` egress without
/// spawning `rustc` (App Store 2.5.2 / Android W^X compliant).
pub fn verify_rust_syntax_static(src: &str) -> DelegateStaticCheckResult {
    let mut diagnostics = Vec::new();
    if src.trim().is_empty() {
        diagnostics.push("rust source is empty".to_string());
        return DelegateStaticCheckResult {
            passed: false,
            verifier: "rust_syntax_static".to_string(),
            verification_scope: VERIFICATION_SCOPE_ON_DEVICE_STATIC.to_string(),
            diagnostics,
        };
    }

    let chars: Vec<char> = src.chars().collect();
    let len = chars.len();
    let mut i = 0usize;
    let mut line = 1usize;
    let mut col = 1usize;
    let mut stack: Vec<(char, usize, usize)> = Vec::new();
    let mut code_only = String::with_capacity(src.len());
    let mut string_literals: Vec<(usize, String)> = Vec::new();
    let mut prev_is_ident = false;

    while i < len {
        let ch = chars[i];

        // 1. Line comment `// ...`
        if ch == '/' && i + 1 < len && chars[i + 1] == '/' {
            code_only.push(' ');
            i += 2;
            col += 2;
            while i < len && chars[i] != '\n' {
                i += 1;
                col += 1;
            }
            prev_is_ident = false;
            continue;
        }

        // 2. Nested block comment `/* ... */`
        if ch == '/' && i + 1 < len && chars[i + 1] == '*' {
            let start_line = line;
            let start_col = col;
            let mut depth = 1usize;
            code_only.push(' ');
            i += 2;
            col += 2;
            while i < len && depth > 0 {
                if chars[i] == '/' && i + 1 < len && chars[i + 1] == '*' {
                    depth += 1;
                    i += 2;
                    col += 2;
                } else if chars[i] == '*' && i + 1 < len && chars[i + 1] == '/' {
                    depth -= 1;
                    i += 2;
                    col += 2;
                } else {
                    if chars[i] == '\n' {
                        line += 1;
                        col = 1;
                    } else {
                        col += 1;
                    }
                    i += 1;
                }
            }
            if depth > 0 {
                diagnostics.push(format!(
                    "unclosed block comment opened at line {start_line}:{start_col}"
                ));
            }
            prev_is_ident = false;
            continue;
        }

        // 3. Raw strings: `r"..."`, `r#"..."#`, `br#"..."#`, `cr#"..."#`
        let raw_prefix_len = if !prev_is_ident && ch == 'r' {
            Some(1usize)
        } else if !prev_is_ident && (ch == 'b' || ch == 'c') && i + 1 < len && chars[i + 1] == 'r' {
            Some(2usize)
        } else {
            None
        };
        if let Some(plen) = raw_prefix_len {
            let mut j = i + plen;
            let mut hashes = 0usize;
            while j < len && chars[j] == '#' {
                hashes += 1;
                j += 1;
            }
            if j < len && chars[j] == '"' {
                let start_line = line;
                let start_col = col;
                let consumed = (j + 1) - i;
                i = j + 1;
                col += consumed;
                let mut body = String::new();
                let mut closed = false;
                while i < len {
                    let c = chars[i];
                    if c == '"' {
                        let mut matched_hashes = 0usize;
                        while matched_hashes < hashes
                            && i + 1 + matched_hashes < len
                            && chars[i + 1 + matched_hashes] == '#'
                        {
                            matched_hashes += 1;
                        }
                        if matched_hashes == hashes {
                            i += 1 + hashes;
                            col += 1 + hashes;
                            closed = true;
                            break;
                        }
                    }
                    body.push(c);
                    if c == '\n' {
                        line += 1;
                        col = 1;
                    } else {
                        col += 1;
                    }
                    i += 1;
                }
                if !closed {
                    diagnostics.push(format!(
                        "unclosed raw string literal opened at line {start_line}:{start_col}"
                    ));
                }
                string_literals.push((start_line, body));
                code_only.push(' ');
                prev_is_ident = false;
                continue;
            }
        }

        // 4. Normal / byte / C string literal `"..."`
        if ch == '"' {
            let start_line = line;
            let start_col = col;
            i += 1;
            col += 1;
            let mut body = String::new();
            let mut closed = false;
            while i < len {
                let c = chars[i];
                if c == '\\' {
                    body.push(c);
                    i += 1;
                    col += 1;
                    if i < len {
                        let esc = chars[i];
                        body.push(esc);
                        if esc == '\n' {
                            line += 1;
                            col = 1;
                        } else {
                            col += 1;
                        }
                        i += 1;
                    }
                    continue;
                }
                if c == '"' {
                    i += 1;
                    col += 1;
                    closed = true;
                    break;
                }
                body.push(c);
                if c == '\n' {
                    line += 1;
                    col = 1;
                } else {
                    col += 1;
                }
                i += 1;
            }
            if !closed {
                diagnostics.push(format!(
                    "unclosed string literal opened at line {start_line}:{start_col}"
                ));
            }
            string_literals.push((start_line, body));
            code_only.push(' ');
            prev_is_ident = false;
            continue;
        }

        // 5. Char literal (`'a'`, `'\n'`, `'\u{1234}'`) vs Rust lifetime (`'a`, `'static`, `'_`).
        if ch == '\'' {
            if i + 1 < len && chars[i + 1] == '\\' {
                let start_line = line;
                let start_col = col;
                let mut j = i + 2;
                let mut closed = false;
                while j < len && j <= i + 16 && chars[j] != '\n' {
                    if chars[j] == '\'' {
                        closed = true;
                        j += 1;
                        break;
                    }
                    j += 1;
                }
                if closed {
                    col += j - i;
                    i = j;
                    code_only.push(' ');
                    prev_is_ident = false;
                    continue;
                } else {
                    diagnostics.push(format!(
                        "unclosed escaped char literal at line {start_line}:{start_col}"
                    ));
                    i += 1;
                    col += 1;
                    prev_is_ident = false;
                    continue;
                }
            } else if i + 2 < len && chars[i + 1] != '\n' && chars[i + 2] == '\'' {
                i += 3;
                col += 3;
                code_only.push(' ');
                prev_is_ident = false;
                continue;
            } else {
                // Lifetime token (e.g. `'a`, `'static`, `'_`).
                code_only.push('\'');
                i += 1;
                col += 1;
                prev_is_ident = false;
                continue;
            }
        }

        // 6. Delimiter tracking.
        match ch {
            '(' | '[' | '{' => stack.push((ch, line, col)),
            ')' | ']' | '}' => {
                let expected = match ch {
                    ')' => '(',
                    ']' => '[',
                    _ => '{',
                };
                match stack.pop() {
                    Some((open, open_line, open_col)) if open == expected => {
                        let _ = (open_line, open_col);
                    }
                    Some((open, open_line, open_col)) => {
                        diagnostics.push(format!(
                            "mismatched delimiter '{ch}' at line {line}:{col} (expected closer for '{open}' opened at line {open_line}:{open_col})"
                        ));
                    }
                    None => {
                        diagnostics.push(format!(
                            "unmatched closing delimiter '{ch}' at line {line}:{col}"
                        ));
                    }
                }
            }
            _ => {}
        }

        code_only.push(ch);
        prev_is_ident = ch.is_ascii_alphanumeric() || ch == '_';
        if ch == '\n' {
            line += 1;
            col = 1;
        } else {
            col += 1;
        }
        i += 1;
    }

    for (open, open_line, open_col) in stack {
        diagnostics.push(format!(
            "unclosed delimiter '{open}' opened at line {open_line}:{open_col}"
        ));
    }

    // Forbidden mobile sandbox patterns (App Store 2.5.2 / Android W^X / Sovereign 0 B egress).
    let compact_code: String = code_only.chars().filter(|c| !c.is_whitespace()).collect();
    if compact_code.contains("std::process::Command") || compact_code.contains("process::Command") {
        diagnostics.push(
            "forbidden mobile sandbox pattern 'std::process::Command' (App Store 2.5.2 / Android W^X prohibits child process spawning)"
                .to_string(),
        );
    }

    for (lit_line, lit) in &string_literals {
        let lower = lit.to_ascii_lowercase();
        if lower.contains("https://") || lower.contains("http://") {
            diagnostics.push(format!(
                "forbidden hardcoded network URL literal at line {lit_line} inside sovereign module (0 B cloud egress policy)"
            ));
        }
    }

    DelegateStaticCheckResult {
        passed: diagnostics.is_empty(),
        verifier: "rust_syntax_static".to_string(),
        verification_scope: VERIFICATION_SCOPE_ON_DEVICE_STATIC.to_string(),
        diagnostics,
    }
}

/// Pure-Rust SWL Micro-App JSON bundle verifier delegating directly to
/// [`validate_micro_app_bundle`] under [`PrivacyMode::SovereignDeviceOnly`].
pub fn verify_swl_bundle_static(json_str: &str) -> DelegateStaticCheckResult {
    let mut diagnostics = Vec::new();
    match serde_json::from_str::<MicroAppBundle>(json_str) {
        Ok(bundle) => {
            if let Err(err) = validate_micro_app_bundle(&bundle, PrivacyMode::SovereignDeviceOnly) {
                diagnostics.push(format!("SWL validation error: {err}"));
            }
        }
        Err(err) => {
            diagnostics.push(format!("SWL JSON parse error: {err}"));
        }
    }

    DelegateStaticCheckResult {
        passed: diagnostics.is_empty(),
        verifier: "swl_validate_static".to_string(),
        verification_scope: VERIFICATION_SCOPE_ON_DEVICE_STATIC.to_string(),
        diagnostics,
    }
}

/// Pure-Rust static verifier for declarative SwiftUI (`.swift`) and Jetpack Compose (`.kt`) UI files.
///
/// Checks balanced delimiters (respecting line/block comments and string/triple-quoted literals),
/// enforces the App Store 2.5.2 / sovereign zero-WebView ban (`WKWebView`, `UIWebView`, `WebView`,
/// `evaluateJavaScript`, `loadUrl(`), blocks hardcoded `https://`/`http://`/`javascript:` literals,
/// and verifies declarative `View` / `@Composable` structure.
pub fn verify_mobile_ui_static(rel_path: &str, src: &str) -> DelegateStaticCheckResult {
    let mut diagnostics = Vec::new();
    if src.trim().is_empty() {
        diagnostics.push(format!("mobile UI source '{rel_path}' is empty"));
        return DelegateStaticCheckResult {
            passed: false,
            verifier: "mobile_ui_static".to_string(),
            verification_scope: VERIFICATION_SCOPE_ON_DEVICE_STATIC.to_string(),
            diagnostics,
        };
    }

    let chars: Vec<char> = src.chars().collect();
    let len = chars.len();
    let mut i = 0usize;
    let mut line = 1usize;
    let mut col = 1usize;
    let mut stack: Vec<(char, usize, usize)> = Vec::new();
    let mut code_only = String::with_capacity(src.len());
    let mut string_literals: Vec<(usize, String)> = Vec::new();

    while i < len {
        let ch = chars[i];

        // Line comment `// ...`
        if ch == '/' && i + 1 < len && chars[i + 1] == '/' {
            code_only.push(' ');
            i += 2;
            col += 2;
            while i < len && chars[i] != '\n' {
                i += 1;
                col += 1;
            }
            continue;
        }

        // Nested block comment `/* ... */`
        if ch == '/' && i + 1 < len && chars[i + 1] == '*' {
            let start_line = line;
            let start_col = col;
            let mut depth = 1usize;
            code_only.push(' ');
            i += 2;
            col += 2;
            while i < len && depth > 0 {
                if chars[i] == '/' && i + 1 < len && chars[i + 1] == '*' {
                    depth += 1;
                    i += 2;
                    col += 2;
                } else if chars[i] == '*' && i + 1 < len && chars[i + 1] == '/' {
                    depth -= 1;
                    i += 2;
                    col += 2;
                } else {
                    if chars[i] == '\n' {
                        line += 1;
                        col = 1;
                    } else {
                        col += 1;
                    }
                    i += 1;
                }
            }
            if depth > 0 {
                diagnostics.push(format!(
                    "unclosed block comment opened at line {start_line}:{start_col}"
                ));
            }
            continue;
        }

        // Triple-quoted Swift / Kotlin string `"""..."""`
        if ch == '"' && i + 2 < len && chars[i + 1] == '"' && chars[i + 2] == '"' {
            let start_line = line;
            let start_col = col;
            i += 3;
            col += 3;
            let mut body = String::new();
            let mut closed = false;
            while i < len {
                if chars[i] == '"' && i + 2 < len && chars[i + 1] == '"' && chars[i + 2] == '"' {
                    i += 3;
                    col += 3;
                    closed = true;
                    break;
                }
                let c = chars[i];
                body.push(c);
                if c == '\n' {
                    line += 1;
                    col = 1;
                } else {
                    col += 1;
                }
                i += 1;
            }
            if !closed {
                diagnostics.push(format!(
                    "unclosed multiline string literal opened at line {start_line}:{start_col}"
                ));
            }
            string_literals.push((start_line, body));
            code_only.push(' ');
            continue;
        }

        // Normal double-quoted string `"..."`
        if ch == '"' {
            let start_line = line;
            let start_col = col;
            i += 1;
            col += 1;
            let mut body = String::new();
            let mut closed = false;
            while i < len {
                let c = chars[i];
                if c == '\\' {
                    body.push(c);
                    i += 1;
                    col += 1;
                    if i < len {
                        let esc = chars[i];
                        body.push(esc);
                        if esc == '\n' {
                            line += 1;
                            col = 1;
                        } else {
                            col += 1;
                        }
                        i += 1;
                    }
                    continue;
                }
                if c == '"' {
                    i += 1;
                    col += 1;
                    closed = true;
                    break;
                }
                body.push(c);
                if c == '\n' {
                    line += 1;
                    col = 1;
                } else {
                    col += 1;
                }
                i += 1;
            }
            if !closed {
                diagnostics.push(format!(
                    "unclosed string literal opened at line {start_line}:{start_col}"
                ));
            }
            string_literals.push((start_line, body));
            code_only.push(' ');
            continue;
        }

        match ch {
            '(' | '[' | '{' => stack.push((ch, line, col)),
            ')' | ']' | '}' => {
                let expected = match ch {
                    ')' => '(',
                    ']' => '[',
                    _ => '{',
                };
                match stack.pop() {
                    Some((open, _, _)) if open == expected => {}
                    Some((open, open_line, open_col)) => {
                        diagnostics.push(format!(
                            "mismatched delimiter '{ch}' at line {line}:{col} (expected closer for '{open}' opened at line {open_line}:{open_col})"
                        ));
                    }
                    None => {
                        diagnostics.push(format!(
                            "unmatched closing delimiter '{ch}' at line {line}:{col}"
                        ));
                    }
                }
            }
            _ => {}
        }

        code_only.push(ch);
        if ch == '\n' {
            line += 1;
            col = 1;
        } else {
            col += 1;
        }
        i += 1;
    }

    for (open, open_line, open_col) in stack {
        diagnostics.push(format!(
            "unclosed delimiter '{open}' opened at line {open_line}:{open_col}"
        ));
    }

    for forbidden in [
        "WKWebView",
        "UIWebView",
        "SFSafariViewController",
        "WebView",
        "evaluateJavaScript",
        "loadUrl(",
    ] {
        if code_only.contains(forbidden) {
            diagnostics.push(format!(
                "forbidden WebView/script injection API '{forbidden}' in sovereign mobile UI file '{rel_path}'"
            ));
        }
    }

    for (lit_line, lit) in &string_literals {
        let lower = lit.to_ascii_lowercase();
        if lower.contains("javascript:") || lower.contains("https://") || lower.contains("http://")
        {
            diagnostics.push(format!(
                "forbidden URI/script literal at line {lit_line} in sovereign mobile UI file '{rel_path}'"
            ));
        }
    }

    let lower_path = rel_path.to_ascii_lowercase();
    let has_swiftui = code_only.contains(": View")
        || code_only.contains("some View")
        || code_only.contains("ViewModifier")
        || code_only.contains("@Observable");
    let has_compose = code_only.contains("@Composable");

    if lower_path.ends_with(".swift") {
        if !has_swiftui {
            diagnostics.push(format!(
                "SwiftUI file '{rel_path}' missing declarative View / some View / @Observable structure"
            ));
        }
    } else if lower_path.ends_with(".kt") || lower_path.ends_with(".kts") {
        if !has_compose {
            diagnostics.push(format!(
                "Jetpack Compose file '{rel_path}' missing declarative @Composable structure"
            ));
        }
    } else if !has_swiftui && !has_compose {
        diagnostics.push(format!(
            "UI file '{rel_path}' missing declarative SwiftUI View or Jetpack Compose @Composable structure"
        ));
    }

    DelegateStaticCheckResult {
        passed: diagnostics.is_empty(),
        verifier: "mobile_ui_static".to_string(),
        verification_scope: VERIFICATION_SCOPE_ON_DEVICE_STATIC.to_string(),
        diagnostics,
    }
}

fn run_static_verifier_for_file(
    verify_cmd: DelegateVerifyCmd,
    rel_path: &str,
    content: &str,
) -> DelegateStaticCheckResult {
    match verify_cmd {
        DelegateVerifyCmd::SyntaxCheck => verify_rust_syntax_static(content),
        DelegateVerifyCmd::SwlValidate => verify_swl_bundle_static(content),
        DelegateVerifyCmd::UiAudit => verify_mobile_ui_static(rel_path, content),
        DelegateVerifyCmd::CargoTest | DelegateVerifyCmd::CargoCheck => DelegateStaticCheckResult {
            passed: false,
            verifier: verify_cmd.as_str().to_string(),
            verification_scope: VERIFICATION_SCOPE_PAIRED_LAN.to_string(),
            diagnostics: vec![format!(
                "verify_cmd '{}' cannot run on-device; requires paired_lan escalation",
                verify_cmd.as_str()
            )],
        },
    }
}

fn current_unix_secs() -> u64 {
    SystemTime::now()
        .duration_since(UNIX_EPOCH)
        .map(|d| d.as_secs())
        .unwrap_or(0)
}

fn allocate_ephemeral_branch(existing_branches: &[String]) -> String {
    let base = format!("sw-delegate/{}", current_unix_secs());
    if !existing_branches.iter().any(|b| b == &base) {
        return base;
    }
    for suffix in 1u32..=10_000 {
        let candidate = format!("{base}-{suffix}");
        if !existing_branches.iter().any(|b| b == &candidate) {
            return candidate;
        }
    }
    format!("{base}-overflow")
}

fn rollback_ephemeral_branch(
    scm: &WorkspaceScm<'_>,
    ws_id: &str,
    orig_branch: &str,
    pre_head: Option<&str>,
    diagnostics: &mut Vec<String>,
) -> bool {
    let mut rolled_back = false;
    if let Some(head_cid) = pre_head {
        match scm.rollback(ws_id, head_cid) {
            Ok(_) => {
                rolled_back = true;
            }
            Err(err) => {
                diagnostics.push(format!(
                    "rollback to pre-branch head '{head_cid}' failed: {err}"
                ));
            }
        }
    }
    match scm.switch_branch(ws_id, orig_branch) {
        Ok(_) => {
            rolled_back = true;
        }
        Err(err) => {
            diagnostics.push(format!(
                "failed to switch back to original branch '{orig_branch}': {err}"
            ));
        }
    }
    rolled_back
}

/// Static system prompt shared across all on-device LFM3-1.7B surgical coding turns so
/// ShortConv + paged KV prefix caching reuses the system prefix across iterations and tasks.
const LFM3_CODER_SYSTEM_PROMPT: &str = r#"You are an on-device surgical code editor. Output ONLY ONE valid JSON object matching this exact schema (no markdown fences, no extra prose):
{"rel_path":"...","start_line":7,"end_line":7,"expected_ctx_sha256":"8hex","replacement":"..."}
Rules:
- Each file line is shown as `<line_number> | <line_text>`. Edit ONLY the exact 1-based line range (`start_line..=end_line`) whose `<line_text>` must change.
- Copy the exact 8-hex `ctx_sha256` from the FILE header into `"expected_ctx_sha256"`.
- Preserve exact indentation and all surrounding syntax (leading `}`, trailing `{`, `;`, or `,`) on replaced lines.
- Escape double quotes as `\"` and newlines as `\n` inside `"replacement"`.
- Security & verifier rules: balanced delimiters; valid syntax; NO std::process::Command; NO http:// or https:// or javascript: URLs; NO <script>; NO WKWebView/WebView/loadUrl/evaluateJavaScript.
Example:
{"rel_path":"src/calc.rs","start_line":7,"end_line":7,"expected_ctx_sha256":"a1b2c3d4","replacement":"    a + b"}"#;

/// Maximum completion token budget per neural `delegate_coder` patch iteration.
const NEURAL_CODER_MAX_TOKENS: usize = 512;

/// Maximum lines included in a single focused file window for 1.7B on-device coding prompts.
const MAX_PROMPT_WINDOW_LINES: usize = 48;

fn select_prompt_line_window(
    content: &str,
    spec: &str,
    prior_feedback: Option<&str>,
) -> (usize, usize) {
    let lines: Vec<&str> = content.lines().collect();
    let total = lines.len();
    if total == 0 {
        return (1, 0);
    }
    if total <= MAX_PROMPT_WINDOW_LINES {
        return (1, total);
    }

    const STOP_WORDS: &[&str] = &[
        "change",
        "only",
        "line",
        "lines",
        "file",
        "from",
        "with",
        "that",
        "this",
        "into",
        "keep",
        "exact",
        "field",
        "update",
        "replace",
        "trailing",
        "comma",
        "indentation",
        "level",
        "instead",
        "when",
        "make",
        "sure",
        "valid",
        "json",
        "rust",
        "swift",
        "kotlin",
        "code",
        "patch",
        "error",
        "failed",
        "verify",
        "static",
    ];
    let mut query = spec.to_ascii_lowercase();
    if let Some(fb) = prior_feedback {
        query.push(' ');
        query.push_str(&fb.to_ascii_lowercase());
    }
    let keywords: Vec<String> = query
        .split(|c: char| !c.is_ascii_alphanumeric() && c != '_')
        .filter(|tok| tok.len() >= 4 && !STOP_WORDS.contains(tok))
        .map(str::to_string)
        .collect();

    let mut first_hit: Option<usize> = None;
    let mut last_hit: Option<usize> = None;
    if !keywords.is_empty() {
        for (idx, line) in lines.iter().enumerate() {
            let lower = line.to_ascii_lowercase();
            if keywords.iter().any(|kw| lower.contains(kw.as_str())) {
                let line_no = idx + 1;
                if first_hit.is_none() {
                    first_hit = Some(line_no);
                }
                last_hit = Some(line_no);
                if first_hit
                    .is_some_and(|f| line_no.saturating_sub(f) >= MAX_PROMPT_WINDOW_LINES / 2)
                {
                    break;
                }
            }
        }
    }

    match (first_hit, last_hit) {
        (Some(f), Some(_l)) => {
            let win_start = f.saturating_sub(6).max(1);
            let win_end = (win_start + MAX_PROMPT_WINDOW_LINES - 1).min(total);
            let adjusted_start = if win_end == total {
                total.saturating_sub(MAX_PROMPT_WINDOW_LINES - 1).max(1)
            } else {
                win_start
            };
            (adjusted_start, win_end)
        }
        _ => (1, MAX_PROMPT_WINDOW_LINES.min(total)),
    }
}

/// Neutralize LLM chat-turn and tool-call control delimiters (`<start_of_turn>`, `<end_of_turn>`,
/// `<start_function_call>`, `<end_function_call>`, `<start_function_response>`,
/// `<end_function_response>`, `<escape>`, `<bos>`, `<eos>`, and `<|...|>`) inside untrusted
/// workspace specs, paths, file windows, and compiler feedback in `O(N)` time without touching
/// ordinary Rust/Swift/Kotlin `<`/`>` generics or comparison operators.
pub fn neutralize_coder_prompt_control_tokens(raw: &str) -> String {
    const CONTROL_DELIMITERS: &[&str] = &[
        "<bos>",
        "<eos>",
        "<start_of_turn>",
        "<end_of_turn>",
        "<start_function_call>",
        "<end_function_call>",
        "<start_function_response>",
        "<end_function_response>",
        "<start_function_declaration>",
        "<end_function_declaration>",
        "<escape>",
        "</escape>",
        "<|turn|>",
        "<|turn>",
        "<turn|>",
        "<|channel>",
        "<channel|>",
        "<|think|>",
        "</|think|>",
        "<|tool_call|>",
        "</|tool_call|>",
        "<|tool_response|>",
        "</|tool_response|>",
        "<|tool_response>",
        "<|im_start|>",
        "<|im_end|>",
        "<|endoftext|>",
        "<|tool_call_start|>",
        "<|tool_call_end|>",
        "<|system|>",
        "<|user|>",
        "<|assistant|>",
    ];

    let mut cur = raw.to_string();
    loop {
        let bytes = cur.as_bytes();
        let mut next = String::with_capacity(cur.len());
        let mut i = 0usize;
        let mut mutated = false;
        while i < bytes.len() {
            if bytes[i] == b'<' {
                let mut matched_len = None;
                for tok in CONTROL_DELIMITERS {
                    let tb = tok.as_bytes();
                    if bytes
                        .get(i..i + tb.len())
                        .is_some_and(|s| s.eq_ignore_ascii_case(tb))
                    {
                        matched_len = Some(tb.len());
                        break;
                    }
                }
                if let Some(tlen) = matched_len {
                    let inner = &cur[i + 1..i + tlen - 1];
                    next.push_str("[escaped:");
                    for ch in inner.chars() {
                        if ch != '<' && ch != '>' && ch != '|' {
                            next.push(ch);
                        } else if ch == '|' {
                            next.push(':');
                        }
                    }
                    next.push(']');
                    i += tlen;
                    mutated = true;
                    continue;
                }
                if bytes.get(i + 1) == Some(&b'|') {
                    let mut scan = i + 2;
                    let max_scan = (i + 66).min(bytes.len());
                    let mut found_end: Option<(usize, usize)> = None;
                    while scan < max_scan {
                        let b = bytes[scan];
                        if b == b'|' && bytes.get(scan + 1) == Some(&b'>') {
                            found_end = Some((scan, scan + 2));
                            break;
                        }
                        if b == b'>' {
                            found_end = Some((scan, scan + 1));
                            break;
                        }
                        if !(b.is_ascii_alphanumeric() || matches!(b, b'_' | b'-' | b'/' | b':')) {
                            break;
                        }
                        scan += 1;
                    }
                    if let Some((inner_end, token_end)) = found_end {
                        next.push_str("[escaped:");
                        next.push_str(&cur[i + 2..inner_end]);
                        next.push(']');
                        i = token_end;
                        mutated = true;
                        continue;
                    }
                    next.push_str("[escaped:pipe_open]");
                    i += 2;
                    mutated = true;
                    continue;
                }
            } else if bytes[i] == b'|' && bytes.get(i + 1) == Some(&b'>') {
                next.push_str("[escaped:pipe_close]");
                i += 2;
                mutated = true;
                continue;
            }
            let ch = cur[i..].chars().next().expect("valid UTF-8");
            next.push(ch);
            i += ch.len_utf8();
        }
        cur = next;
        if !mutated {
            break;
        }
    }
    cur
}

/// Build a compact, small-model-friendly `(system_prompt, user_prompt)` pair for
/// on-device Tier 2 LFM3-1.7B surgical line-patch generation.
///
/// Each element of `files` is `(rel_path, utf8_content, ctx_sha256_prefix)`.
/// Each file window is annotated with its 1-based line bounds and exact 8-hex
/// `ctx_sha256` from [`WorkspaceScm::compute_line_context_sha256`], followed by
/// clean 1-based numbered lines (`1: ...`) so a 1.7B model can emit anchored
/// `{"rel_path":"...","start_line":1,"end_line":5,"expected_ctx_sha256":"...","replacement":"..."}`
/// JSON patches reliably without per-line hex clutter.
pub fn build_lfm3_coder_prompt(
    workspace_id: &str,
    files: &[(String, String, String)],
    spec: &str,
    verify_cmd: DelegateVerifyCmd,
    prior_feedback: Option<&str>,
) -> (String, String) {
    let verifier_hint = match verify_cmd {
        DelegateVerifyCmd::SyntaxCheck => {
            "syntax_check (valid Rust 2021 syntax, balanced delimiters, no std::process::Command, no http/https URLs)"
        }
        DelegateVerifyCmd::SwlValidate => {
            "swl_validate (valid MicroAppBundle JSON; if the original JSON line ends with a comma `,`, your replacement line MUST also end with `,`, e.g. \"  \\\"title\\\": \\\"New\\\",\")"
        }
        DelegateVerifyCmd::UiAudit => {
            "ui_audit (valid SwiftUI View or Jetpack Compose @Composable, balanced delimiters, no WebView/WKWebView/loadUrl/URLs)"
        }
        DelegateVerifyCmd::CargoTest | DelegateVerifyCmd::CargoCheck => verify_cmd.as_str(),
    };

    let safe_ws = neutralize_coder_prompt_control_tokens(workspace_id.trim());
    let safe_spec = neutralize_coder_prompt_control_tokens(spec.trim());
    let mut user = format!("Workspace: {safe_ws}\nVerifier: {verifier_hint}\nTask: {safe_spec}\n");

    for (rel_path, content, fallback_ctx) in files {
        let safe_rel_path = neutralize_coder_prompt_control_tokens(rel_path);
        let lines: Vec<&str> = content.lines().collect();
        let total_lines = lines.len();
        let (win_start, win_end) = select_prompt_line_window(content, spec, prior_feedback);
        let window_ctx_8: String = if win_end >= win_start && total_lines > 0 {
            WorkspaceScm::compute_line_context_sha256(content, win_start, win_end)
                .map(|(h, _)| h.chars().take(8).collect())
                .unwrap_or_else(|| fallback_ctx.chars().take(8).collect())
        } else {
            fallback_ctx.chars().take(8).collect()
        };
        user.push_str(&format!(
            "\nFILE: {safe_rel_path} (lines {win_start}..={win_end} of {total_lines}, ctx_sha256={window_ctx_8})\n"
        ));
        if win_end >= win_start && total_lines > 0 {
            for line_no in win_start..=win_end {
                if let Some(line) = lines.get(line_no - 1) {
                    let safe_line = neutralize_coder_prompt_control_tokens(line);
                    user.push_str(&format!("{line_no} | {safe_line}\n"));
                }
            }
            if win_end < total_lines {
                user.push_str(&format!(
                    "... ({} additional lines below line {win_end} unchanged)\n",
                    total_lines - win_end
                ));
            }
        }
    }

    if let Some(fb) = prior_feedback.map(str::trim).filter(|s| !s.is_empty()) {
        let safe_fb = neutralize_coder_prompt_control_tokens(fb);
        user.push_str(&format!(
            "\nPREVIOUS ATTEMPT FAILED — FIX THIS EXACT ERROR:\n{safe_fb}\n"
        ));
    }

    user.push_str("\nOutput ONLY the single JSON patch object:");
    (LFM3_CODER_SYSTEM_PROMPT.to_string(), user)
}

fn strip_coder_think_and_stops(raw: &str) -> &str {
    let mut s = raw;
    if let Some(idx) = s.find("<|im_end|>") {
        s = &s[..idx];
    }
    if let Some(idx) = s.find("<|endoftext|>") {
        s = &s[..idx];
    }
    let mut rest = s.trim();
    loop {
        if let Some(after) = rest.strip_prefix("<think>") {
            if let Some(close) = after.find("</think>") {
                rest = after[close + "</think>".len()..].trim_start();
                continue;
            }
            return "";
        }
        if let Some(after) = rest.strip_prefix("<|think|>") {
            if let Some(close) = after.find("</|think|>") {
                rest = after[close + "</|think|>".len()..].trim_start();
                continue;
            }
            return "";
        }
        // Handle stray closing think tag when prompt pre-opened or emitted brief thought prefix.
        if let Some(close) = rest.find("</think>") {
            let before = &rest[..close];
            if !before.trim_start().starts_with('{') {
                rest = rest[close + "</think>".len()..].trim_start();
                continue;
            }
        }
        if let Some(close) = rest.find("</|think|>") {
            let before = &rest[..close];
            if !before.trim_start().starts_with('{') {
                rest = rest[close + "</|think|>".len()..].trim_start();
                continue;
            }
        }
        break;
    }
    rest
}

fn escape_control_chars_in_json_strings(src: &str) -> String {
    let mut out = String::with_capacity(src.len() + 16);
    let mut in_string = false;
    let mut escaped = false;
    for ch in src.chars() {
        if in_string {
            if escaped {
                out.push(ch);
                escaped = false;
                continue;
            }
            match ch {
                '\\' => {
                    out.push('\\');
                    escaped = true;
                }
                '"' => {
                    out.push('"');
                    in_string = false;
                }
                '\n' => out.push_str("\\n"),
                '\r' => out.push_str("\\r"),
                '\t' => out.push_str("\\t"),
                c => out.push(c),
            }
        } else {
            if ch == '"' {
                in_string = true;
            }
            out.push(ch);
        }
    }
    out
}

fn parse_json_object_tolerant(candidate: &str) -> Option<Value> {
    if let Ok(val) = serde_json::from_str::<Value>(candidate) {
        if val.is_object() {
            return Some(val);
        }
    }
    let escaped = escape_control_chars_in_json_strings(candidate);
    serde_json::from_str::<Value>(&escaped)
        .ok()
        .filter(Value::is_object)
}

fn extract_coder_json_object_value(raw: &str) -> Result<Value, String> {
    let cleaned = strip_coder_think_and_stops(raw);
    if cleaned.is_empty() {
        return Err("empty model output (or unclosed think block)".to_string());
    }

    // Fast path: strip markdown fence wrappers when present and try whole payload / 1-element array.
    let unfenced = if let Some(start_fence) = cleaned.find("```") {
        let after_ticks = &cleaned[start_fence + 3..];
        let after_lang = after_ticks
            .find('\n')
            .map(|nl| &after_ticks[nl + 1..])
            .unwrap_or(after_ticks);
        after_lang
            .rfind("```")
            .map(|end_fence| after_lang[..end_fence].trim())
            .unwrap_or_else(|| after_lang.trim())
    } else {
        cleaned
    };

    for region in [unfenced, cleaned] {
        if let Some(val) = parse_json_object_tolerant(region) {
            return Ok(val);
        }
        if let Ok(Value::Array(arr)) = serde_json::from_str::<Value>(region) {
            if let Some(first_obj) = arr.into_iter().find(Value::is_object) {
                return Ok(first_obj);
            }
        }

        // Scan every balanced `{...}` object in `region`, skipping non-JSON braces in prose.
        let bytes = region.as_bytes();
        let mut search_from = 0usize;
        while let Some(rel_start) = region[search_from..].find('{') {
            let start = search_from + rel_start;
            let mut depth = 0usize;
            let mut in_string = false;
            let mut escaped = false;
            let mut i = start;
            while i < bytes.len() {
                let b = bytes[i];
                if in_string {
                    if escaped {
                        escaped = false;
                    } else if b == b'\\' {
                        escaped = true;
                    } else if b == b'"' {
                        in_string = false;
                    }
                    i += 1;
                    continue;
                }
                match b {
                    b'"' => in_string = true,
                    b'{' => depth += 1,
                    b'}' => {
                        depth = depth.saturating_sub(1);
                        if depth == 0 {
                            let candidate = &region[start..=i];
                            if let Some(val) = parse_json_object_tolerant(candidate) {
                                return Ok(val);
                            }
                            break;
                        }
                    }
                    _ => {}
                }
                i += 1;
            }
            search_from = start + 1;
        }
    }

    Err("no valid JSON patch object found in model output".to_string())
}

fn parse_usize_field(val: &Value) -> Option<usize> {
    if let Some(n) = val.as_u64() {
        return usize::try_from(n).ok();
    }
    val.as_str()
        .map(str::trim)
        .and_then(|s| s.parse::<usize>().ok())
}

/// Robustly extract a [`DelegatePatchProposal`] JSON object from raw Tier 2 LFM3 output.
///
/// Tolerates optional `<think>...</think>` or `<|think|>...</|think|>` reasoning prefixes,
/// markdown ````json` fences, brief leading/trailing prose (even containing stray braces),
/// and raw unescaped newlines inside `"replacement"`, while strictly validating required
/// `rel_path`, `start_line >= 1`, `expected_ctx_sha256`, and `replacement` fields.
pub fn parse_lfm3_patch_proposal(
    raw: &str,
    default_rel_path: Option<&str>,
) -> Result<DelegatePatchProposal, String> {
    let val = extract_coder_json_object_value(raw)?;
    let obj = val
        .as_object()
        .ok_or_else(|| "extracted JSON value is not an object".to_string())?;

    let rel_path = obj
        .get("rel_path")
        .or_else(|| obj.get("path"))
        .or_else(|| obj.get("file"))
        .and_then(Value::as_str)
        .map(str::trim)
        .filter(|s| !s.is_empty())
        .or_else(|| default_rel_path.map(str::trim).filter(|s| !s.is_empty()))
        .ok_or_else(|| "missing required 'rel_path' field".to_string())?
        .to_string();

    let start_line = obj
        .get("start_line")
        .and_then(parse_usize_field)
        .ok_or_else(|| "missing or invalid 'start_line' integer field".to_string())?;
    if start_line == 0 {
        return Err("'start_line' must be >= 1 (1-based inclusive)".to_string());
    }

    let end_line = match obj.get("end_line") {
        Some(v) => {
            parse_usize_field(v).ok_or_else(|| "invalid 'end_line' integer field".to_string())?
        }
        None => start_line,
    };

    let expected_ctx_sha256 = obj
        .get("expected_ctx_sha256")
        .or_else(|| obj.get("ctx_sha256"))
        .or_else(|| obj.get("ctx"))
        .and_then(Value::as_str)
        .map(str::trim)
        .filter(|s| !s.is_empty())
        .ok_or_else(|| "missing required 'expected_ctx_sha256' field".to_string())?
        .to_string();

    let replacement = match obj.get("replacement") {
        Some(Value::String(s)) => s.clone(),
        Some(Value::Array(lines)) => {
            let mut joined = Vec::with_capacity(lines.len());
            for item in lines {
                let s = item
                    .as_str()
                    .ok_or_else(|| "'replacement' array must contain only strings".to_string())?;
                joined.push(s);
            }
            joined.join("\n")
        }
        Some(_) => return Err("'replacement' field must be a UTF-8 string".to_string()),
        None => return Err("missing required 'replacement' field".to_string()),
    };

    let expected_file_sha256 = obj
        .get("expected_file_sha256")
        .and_then(Value::as_str)
        .map(str::trim)
        .filter(|s| !s.is_empty())
        .map(str::to_string);

    Ok(DelegatePatchProposal {
        rel_path,
        start_line,
        end_line,
        expected_ctx_sha256,
        replacement,
        expected_file_sha256,
    })
}

#[allow(clippy::too_many_arguments)]
fn execute_neural_delegate_coder_loop(
    scm: &WorkspaceScm<'_>,
    neural: &mut MobileNeuralRuntime,
    pq_identity: Option<&PqIdentityMaterial>,
    request: &DelegateCoderRequest,
    normalized_targets: &[String],
    residency_mode: CoderResidencyMode,
    router_evicted_for_swap: bool,
    residency_rationale: String,
    max_iters: u8,
) -> DelegateCoderReceipt {
    let mut diagnostics = vec![residency_rationale];

    let ws_summary = match scm.list_workspaces().ok().and_then(|snap| {
        snap.workspaces
            .into_iter()
            .find(|w| w.workspace_id == request.workspace_id)
    }) {
        Some(summary) => summary,
        None => {
            if residency_mode == CoderResidencyMode::SingleResidentSwap {
                let _ = neural.evict_builder_after_coder_swap();
            }
            return DelegateCoderReceipt {
                ok: true,
                status: "delegation_staged".to_string(),
                workspace_id: request.workspace_id.clone(),
                ephemeral_branch: None,
                residency_mode,
                router_evicted_for_swap,
                verification_scope: VERIFICATION_SCOPE_ON_DEVICE_STATIC.to_string(),
                iterations_run: 0,
                patches_applied: 0,
                context_mismatch_repairs: 0,
                pq_signed_commit_id: None,
                rolled_back: false,
                diagnostics,
                neural_model_id: None,
                neural_backend: None,
                neural_decode_tps: None,
                neural_generated_tokens: 0,
                cloud_egress_bytes: 0,
            };
        }
    };

    // Collect readable target files and snapshot their baseline contents for clean retry restoration.
    let candidate_paths: Vec<String> = if !normalized_targets.is_empty() {
        normalized_targets.to_vec()
    } else {
        scm.list_files(&request.workspace_id)
            .unwrap_or_default()
            .into_iter()
            .filter_map(|entry| check_denied_path(&entry.path).ok())
            .take(4)
            .collect()
    };

    let mut baseline_files: BTreeMap<String, zeroize::Zeroizing<String>> = BTreeMap::new();
    let mut active_target_paths: Vec<String> = Vec::new();
    for rel_path in &candidate_paths {
        if let Ok((_, content)) = scm.read_utf8_file(&request.workspace_id, rel_path) {
            baseline_files.insert(rel_path.clone(), content);
            active_target_paths.push(rel_path.clone());
        }
    }

    if active_target_paths.is_empty() {
        if residency_mode == CoderResidencyMode::SingleResidentSwap {
            let _ = neural.evict_builder_after_coder_swap();
        }
        return DelegateCoderReceipt {
            ok: true,
            status: "delegation_staged".to_string(),
            workspace_id: request.workspace_id.clone(),
            ephemeral_branch: None,
            residency_mode,
            router_evicted_for_swap,
            verification_scope: VERIFICATION_SCOPE_ON_DEVICE_STATIC.to_string(),
            iterations_run: 0,
            patches_applied: 0,
            context_mismatch_repairs: 0,
            pq_signed_commit_id: None,
            rolled_back: false,
            diagnostics,
            neural_model_id: None,
            neural_backend: None,
            neural_decode_tps: None,
            neural_generated_tokens: 0,
            cloud_egress_bytes: 0,
        };
    }

    let orig_branch = ws_summary.active_branch.clone();
    let mut pre_head = ws_summary.head_commit.clone();

    if ws_summary.dirty {
        if pre_head.is_none() && ws_summary.file_count > 0 {
            let baseline = match pq_identity {
                Some(id) => {
                    scm.commit_signed(&request.workspace_id, "pre-delegate baseline snapshot", id)
                }
                None => scm.commit(&request.workspace_id, "pre-delegate baseline snapshot"),
            };
            match baseline {
                Ok(receipt) => {
                    pre_head = Some(receipt.commit_id);
                }
                Err(err) => {
                    if residency_mode == CoderResidencyMode::SingleResidentSwap {
                        let _ = neural.evict_builder_after_coder_swap();
                    }
                    diagnostics.push(format!(
                        "failed to create pre-delegate baseline commit: {err}"
                    ));
                    return DelegateCoderReceipt {
                        ok: false,
                        status: "baseline_snapshot_failed".to_string(),
                        workspace_id: request.workspace_id.clone(),
                        ephemeral_branch: None,
                        residency_mode,
                        router_evicted_for_swap,
                        verification_scope: VERIFICATION_SCOPE_ON_DEVICE_STATIC.to_string(),
                        iterations_run: 0,
                        patches_applied: 0,
                        context_mismatch_repairs: 0,
                        pq_signed_commit_id: None,
                        rolled_back: false,
                        diagnostics,
                        neural_model_id: None,
                        neural_backend: None,
                        neural_decode_tps: None,
                        neural_generated_tokens: 0,
                        cloud_egress_bytes: 0,
                    };
                }
            }
        } else {
            if residency_mode == CoderResidencyMode::SingleResidentSwap {
                let _ = neural.evict_builder_after_coder_swap();
            }
            diagnostics.push(format!(
                "workspace '{}' has uncommitted changes on branch '{orig_branch}'; commit or rollback before delegate_coder",
                request.workspace_id
            ));
            return DelegateCoderReceipt {
                ok: false,
                status: "refused_dirty_working_tree".to_string(),
                workspace_id: request.workspace_id.clone(),
                ephemeral_branch: None,
                residency_mode,
                router_evicted_for_swap,
                verification_scope: VERIFICATION_SCOPE_ON_DEVICE_STATIC.to_string(),
                iterations_run: 0,
                patches_applied: 0,
                context_mismatch_repairs: 0,
                pq_signed_commit_id: None,
                rolled_back: false,
                diagnostics,
                neural_model_id: None,
                neural_backend: None,
                neural_decode_tps: None,
                neural_generated_tokens: 0,
                cloud_egress_bytes: 0,
            };
        }
    }

    let ephemeral_branch = allocate_ephemeral_branch(&ws_summary.branches);
    if let Err(err) = scm.create_branch(&request.workspace_id, &ephemeral_branch) {
        if residency_mode == CoderResidencyMode::SingleResidentSwap {
            let _ = neural.evict_builder_after_coder_swap();
        }
        diagnostics.push(format!(
            "failed to create ephemeral branch '{ephemeral_branch}': {err}"
        ));
        return DelegateCoderReceipt {
            ok: false,
            status: "branch_create_failed".to_string(),
            workspace_id: request.workspace_id.clone(),
            ephemeral_branch: None,
            residency_mode,
            router_evicted_for_swap,
            verification_scope: VERIFICATION_SCOPE_ON_DEVICE_STATIC.to_string(),
            iterations_run: 0,
            patches_applied: 0,
            context_mismatch_repairs: 0,
            pq_signed_commit_id: None,
            rolled_back: false,
            diagnostics,
            neural_model_id: None,
            neural_backend: None,
            neural_decode_tps: None,
            neural_generated_tokens: 0,
            cloud_egress_bytes: 0,
        };
    }

    if let Err(err) = scm.switch_branch(&request.workspace_id, &ephemeral_branch) {
        if residency_mode == CoderResidencyMode::SingleResidentSwap {
            let _ = neural.evict_builder_after_coder_swap();
        }
        diagnostics.push(format!(
            "failed to switch to ephemeral branch '{ephemeral_branch}': {err}"
        ));
        return DelegateCoderReceipt {
            ok: false,
            status: "branch_switch_failed".to_string(),
            workspace_id: request.workspace_id.clone(),
            ephemeral_branch: Some(ephemeral_branch),
            residency_mode,
            router_evicted_for_swap,
            verification_scope: VERIFICATION_SCOPE_ON_DEVICE_STATIC.to_string(),
            iterations_run: 0,
            patches_applied: 0,
            context_mismatch_repairs: 0,
            pq_signed_commit_id: None,
            rolled_back: false,
            diagnostics,
            neural_model_id: None,
            neural_backend: None,
            neural_decode_tps: None,
            neural_generated_tokens: 0,
            cloud_egress_bytes: 0,
        };
    }

    let default_rel_path = active_target_paths.first().cloned();
    let mut patches_applied = 0usize;
    let mut context_mismatch_repairs = 0usize;
    let mut iterations_run = 0u8;
    let mut final_failure_status: Option<String> = None;
    let mut prior_feedback: Option<String> = None;
    let mut pending_reanchor: Option<DelegatePatchProposal> = None;

    let mut neural_model_id: Option<String> = None;
    let mut neural_backend: Option<String> = None;
    let mut neural_generated_tokens = 0usize;
    let mut total_decode_ms = 0.0f64;
    let mut last_decode_tps: Option<f64> = None;

    for iter in 1..=max_iters {
        iterations_run = iter;

        let mut proposal = if let Some(reanchored) = pending_reanchor.take() {
            reanchored
        } else {
            let mut prompt_files: Vec<(String, String, String)> =
                Vec::with_capacity(active_target_paths.len());
            for rel_path in &active_target_paths {
                if let Ok((_, content)) = scm.read_utf8_file(&request.workspace_id, rel_path) {
                    let line_count = content.lines().count();
                    let full_ctx_8: String = if line_count > 0 {
                        WorkspaceScm::compute_line_context_sha256(&content, 1, line_count)
                            .map(|(h, _)| h.chars().take(8).collect())
                            .unwrap_or_default()
                    } else {
                        String::new()
                    };
                    prompt_files.push((rel_path.clone(), content.to_string(), full_ctx_8));
                }
            }

            let (sys_prompt, usr_prompt) = build_lfm3_coder_prompt(
                &request.workspace_id,
                &prompt_files,
                &request.spec,
                request.verify_cmd,
                prior_feedback.as_deref(),
            );

            let patch_out = match neural.generate_delegate_coder_patch_with_lfm3(
                &sys_prompt,
                &usr_prompt,
                NEURAL_CODER_MAX_TOKENS,
            ) {
                Ok(out) => out,
                Err(err) => {
                    diagnostics.push(format!("iter {iter}: neural coder inference error: {err}"));
                    final_failure_status = Some("rolled_back_neural_error".to_string());
                    break;
                }
            };

            if let Err(quarantine_err) =
                crate::model_compatibility::enforce_model_execution_not_quarantined(
                    &patch_out.model_id,
                )
            {
                diagnostics.push(format!("iter {iter}: {quarantine_err}"));
                final_failure_status = Some("refused_quarantined_model".to_string());
                break;
            }
            neural_model_id = Some(patch_out.model_id);
            neural_backend = Some(patch_out.compute_backend);
            neural_generated_tokens += patch_out.generated_tokens;
            total_decode_ms += patch_out.decode_ms;
            last_decode_tps = Some(patch_out.decode_tps);

            match parse_lfm3_patch_proposal(&patch_out.raw_text, default_rel_path.as_deref()) {
                Ok(parsed) => parsed,
                Err(parse_err) => {
                    let raw_preview: String = patch_out
                        .raw_text
                        .chars()
                        .take(180)
                        .map(|c| match c {
                            '\n' | '\r' | '\t' => ' ',
                            other => other,
                        })
                        .collect();
                    diagnostics.push(format!(
                        "iter {iter}: neural patch JSON parse failed: {parse_err} (raw: {raw_preview})"
                    ));
                    final_failure_status = Some("rolled_back_neural_parse_failed".to_string());
                    prior_feedback = Some(format!(
                        "Your previous output could not be parsed as a valid patch JSON ({parse_err}). Output ONLY one JSON object: {{\"rel_path\":\"...\",\"start_line\":1,\"end_line\":1,\"expected_ctx_sha256\":\"8hex\",\"replacement\":\"...\"}}."
                    ));
                    continue;
                }
            }
        };

        // Enforce DENIED_PATHS and target confinement on model-emitted paths (Rule 5).
        match check_denied_path(&proposal.rel_path) {
            Ok(norm_path) => proposal.rel_path = norm_path,
            Err(denied_msg) => {
                diagnostics.push(format!("iter {iter}: {denied_msg}"));
                final_failure_status = Some("refused_denied_path".to_string());
                break;
            }
        }
        if !normalized_targets.is_empty() && !normalized_targets.contains(&proposal.rel_path) {
            diagnostics.push(format!(
                "iter {iter}: neural proposal targeted '{}' outside allowed target_files {:?}",
                proposal.rel_path, normalized_targets
            ));
            final_failure_status = Some("rolled_back_out_of_scope_path".to_string());
            prior_feedback = Some(format!(
                "rel_path '{}' is not in allowed target_files {:?}. Set rel_path to '{}'.",
                proposal.rel_path,
                normalized_targets,
                default_rel_path.as_deref().unwrap_or("")
            ));
            continue;
        }

        // If the model anchored its proposal with the exact current file-window `ctx_sha256`
        // shown in the prompt header, verify that window hash cryptographically and resolve
        // the exact sub-range `start_line..=end_line` anchor + `expected_file_sha256` before
        // invoking `WorkspaceScm::patch_lines`. Any stale or mismatched hash falls straight
        // through to `WorkspaceScm::patch_lines` so `PatchContextMismatch` still triggers honestly.
        if let Ok((entry, current_utf8)) =
            scm.read_utf8_file(&request.workspace_id, &proposal.rel_path)
        {
            let total_lines = current_utf8.lines().count();
            let (win_start, win_end) =
                select_prompt_line_window(&current_utf8, &request.spec, prior_feedback.as_deref());
            let exp_lower = proposal.expected_ctx_sha256.trim().to_ascii_lowercase();
            if exp_lower.len() >= 8
                && exp_lower.bytes().all(|b| b.is_ascii_hexdigit())
                && total_lines > 0
            {
                let window_matches = win_end >= win_start
                    && WorkspaceScm::compute_line_context_sha256(&current_utf8, win_start, win_end)
                        .is_some_and(|(win_sha, _)| win_sha.starts_with(&exp_lower));
                let full_matches =
                    WorkspaceScm::compute_line_context_sha256(&current_utf8, 1, total_lines)
                        .is_some_and(|(full_sha, _)| full_sha.starts_with(&exp_lower));
                if window_matches || full_matches {
                    if let Some((range_sha, _)) = WorkspaceScm::compute_line_context_sha256(
                        &current_utf8,
                        proposal.start_line,
                        proposal.end_line,
                    ) {
                        proposal.expected_ctx_sha256 = range_sha.chars().take(16).collect();
                        proposal.expected_file_sha256 = Some(entry.sha256);
                    }
                }
            }
        }

        match scm.patch_lines(
            &request.workspace_id,
            &proposal.rel_path,
            proposal.start_line,
            proposal.end_line,
            &proposal.expected_ctx_sha256,
            proposal.expected_file_sha256.as_deref(),
            &proposal.replacement,
        ) {
            Ok(patch_receipt) => {
                if patch_receipt.new_sha256 == patch_receipt.old_sha256 {
                    diagnostics.push(format!(
                        "iter {iter}: neural patch on '{}' lines {}..={} was a no-op (0 bytes changed)",
                        proposal.rel_path, proposal.start_line, proposal.end_line
                    ));
                    final_failure_status = Some("rolled_back_noop_patch".to_string());
                    if iter < max_iters {
                        prior_feedback = Some(format!(
                            "Your previous patch on '{}' lines {}..={} made ZERO changes (file content stayed identical). Apply the exact change requested by the Task spec.",
                            proposal.rel_path, proposal.start_line, proposal.end_line
                        ));
                        continue;
                    } else {
                        break;
                    }
                }
                patches_applied += 1;
                let mut touched_files: BTreeSet<String> =
                    active_target_paths.iter().cloned().collect();
                touched_files.insert(proposal.rel_path.clone());

                let mut verify_errors = Vec::new();
                for rel_path in &touched_files {
                    match scm.read_utf8_file(&request.workspace_id, rel_path) {
                        Ok((_, content)) => {
                            let check = run_static_verifier_for_file(
                                request.verify_cmd,
                                rel_path,
                                &content,
                            );
                            if !check.passed {
                                for d in check.diagnostics {
                                    let msg = format!("[{rel_path}] {d}");
                                    diagnostics.push(format!("iter {iter}: {msg}"));
                                    verify_errors.push(msg);
                                }
                            }
                        }
                        Err(err) => {
                            let msg = format!(
                                "failed to read '{rel_path}' for static verification: {err}"
                            );
                            diagnostics.push(format!("iter {iter}: {msg}"));
                            verify_errors.push(msg);
                        }
                    }
                }

                if verify_errors.is_empty() {
                    let commit_msg = format!(
                        "delegate_coder({}): {}",
                        request.verify_cmd.as_str(),
                        request.spec
                    );
                    let commit_res = match pq_identity {
                        Some(id) => scm.commit_signed(&request.workspace_id, &commit_msg, id),
                        None => scm.commit(&request.workspace_id, &commit_msg),
                    };

                    if residency_mode == CoderResidencyMode::SingleResidentSwap {
                        let _ = neural.evict_builder_after_coder_swap();
                    }

                    let avg_decode_tps = if total_decode_ms > 0.0 && neural_generated_tokens > 0 {
                        Some((neural_generated_tokens as f64) / (total_decode_ms / 1000.0))
                    } else {
                        last_decode_tps
                    };

                    match commit_res {
                        Ok(receipt) => {
                            let pq_signed_commit_id =
                                pq_identity.map(|_| receipt.commit_id.clone());
                            return DelegateCoderReceipt {
                                ok: true,
                                status: "committed_verified_static".to_string(),
                                workspace_id: request.workspace_id.clone(),
                                ephemeral_branch: Some(ephemeral_branch),
                                residency_mode,
                                router_evicted_for_swap,
                                verification_scope: VERIFICATION_SCOPE_ON_DEVICE_STATIC.to_string(),
                                iterations_run,
                                patches_applied,
                                context_mismatch_repairs,
                                pq_signed_commit_id,
                                rolled_back: false,
                                diagnostics,
                                neural_model_id,
                                neural_backend,
                                neural_decode_tps: avg_decode_tps,
                                neural_generated_tokens,
                                cloud_egress_bytes: 0,
                            };
                        }
                        Err(err) => {
                            diagnostics.push(format!("commit failed after verification: {err}"));
                            final_failure_status = Some("rolled_back_commit_failed".to_string());
                            break;
                        }
                    }
                } else {
                    final_failure_status = Some("rolled_back_verification_failed".to_string());
                    if iter < max_iters {
                        // Capture the original targeted lines AND the broken context lines BEFORE
                        // restoring baseline so the next neural repair iteration sees both what
                        // it overwrote and the exact syntax/comma/brace mistake.
                        let orig_targeted = baseline_files
                            .get(&proposal.rel_path)
                            .map(|orig| {
                                let lines: Vec<&str> = orig.lines().collect();
                                let lo = proposal.start_line.max(1);
                                let hi = proposal.end_line.min(lines.len());
                                let mut buf = String::new();
                                if hi >= lo {
                                    for ln in lo..=hi {
                                        if let Some(text) = lines.get(ln - 1) {
                                            buf.push_str(&format!("{ln} | {text}\n"));
                                        }
                                    }
                                }
                                buf
                            })
                            .unwrap_or_default();
                        let broken_excerpt = scm
                            .read_utf8_file(&request.workspace_id, &proposal.rel_path)
                            .ok()
                            .map(|(_, broken)| {
                                let lines: Vec<&str> = broken.lines().collect();
                                let lo = proposal.start_line.saturating_sub(2).max(1);
                                let hi = (proposal.end_line + 2).min(lines.len());
                                let mut buf = String::new();
                                for ln in lo..=hi {
                                    if let Some(text) = lines.get(ln - 1) {
                                        buf.push_str(&format!("{ln} | {text}\n"));
                                    }
                                }
                                buf
                            })
                            .unwrap_or_default();
                        // Restore baseline file content so the next neural repair iteration sees
                        // clean line numbers and context hashes alongside the exact verifier error.
                        for (path, orig_content) in &baseline_files {
                            let _ = scm.write_utf8_file(&request.workspace_id, path, orig_content);
                        }
                        patches_applied = 0;
                        let repl_preview: String = proposal.replacement.chars().take(180).collect();
                        let joined_errs = verify_errors.join("\n");
                        let extra_hint = if request.verify_cmd == DelegateVerifyCmd::SwlValidate
                            && joined_errs.contains("expected `,` or `}`")
                        {
                            "\nHINT: Your replaced JSON line is followed by another key, so your replacement string MUST end with a trailing comma ','."
                        } else if joined_errs.contains("unmatched closing delimiter")
                            || joined_errs.contains("unclosed delimiter")
                        {
                            "\nHINT: Check the original line(s) you overwrote above — did you edit the wrong line number (e.g. a `pub fn ... {` header instead of its body line) or drop a leading `}` / trailing `{`?"
                        } else {
                            ""
                        };
                        prior_feedback = Some(format!(
                            "Static verifier '{}' rejected your patch on '{}' lines {}..={} (replacement was {:?}):\n{}\nOriginal line(s) you overwrote:\n{}Resulting broken lines:\n{}{}\nEmit a corrected JSON patch against the baseline file above.",
                            request.verify_cmd.as_str(),
                            proposal.rel_path,
                            proposal.start_line,
                            proposal.end_line,
                            repl_preview,
                            joined_errs,
                            orig_targeted,
                            broken_excerpt,
                            extra_hint
                        ));
                        continue;
                    } else {
                        break;
                    }
                }
            }
            Err(WorkspaceScmError::PatchContextMismatch(details)) => {
                diagnostics.push(format!(
                    "iter {iter}: PatchContextMismatch on '{}' lines {}..={} (expected={}, actual={})",
                    details.path,
                    details.start_line,
                    details.end_line,
                    details.expected_hash,
                    details.actual_hash
                ));
                if iter < max_iters {
                    match scm.read_utf8_file(&request.workspace_id, &proposal.rel_path) {
                        Ok((entry, current_utf8)) => {
                            if let Some((fresh_ctx_sha, _)) =
                                WorkspaceScm::compute_line_context_sha256(
                                    &current_utf8,
                                    proposal.start_line,
                                    proposal.end_line,
                                )
                            {
                                let mut reanchored = proposal;
                                reanchored.expected_ctx_sha256 =
                                    fresh_ctx_sha.chars().take(16).collect();
                                reanchored.expected_file_sha256 = Some(entry.sha256);
                                context_mismatch_repairs += 1;
                                diagnostics.push(format!(
                                    "iter {iter}: re-anchored '{}' ctx_sha256={}",
                                    reanchored.rel_path,
                                    &reanchored.expected_ctx_sha256[..8]
                                ));
                                pending_reanchor = Some(reanchored);
                                continue;
                            } else {
                                final_failure_status =
                                    Some("rolled_back_patch_mismatch".to_string());
                                prior_feedback = Some(format!(
                                    "Line range {}..={} on '{}' could not be anchored. Check valid 1-based line numbers and exact 8-hex ctx_sha256.",
                                    proposal.start_line, proposal.end_line, proposal.rel_path
                                ));
                                continue;
                            }
                        }
                        Err(read_err) => {
                            diagnostics.push(format!(
                                "iter {iter}: re-read failed for '{}': {read_err}",
                                proposal.rel_path
                            ));
                            final_failure_status = Some("rolled_back_patch_error".to_string());
                            break;
                        }
                    }
                } else {
                    final_failure_status = Some("rolled_back_patch_mismatch".to_string());
                    break;
                }
            }
            Err(err) => {
                diagnostics.push(format!(
                    "iter {iter}: patch_lines failed on '{}': {err}",
                    proposal.rel_path
                ));
                final_failure_status = Some("rolled_back_patch_error".to_string());
                if iter < max_iters {
                    prior_feedback = Some(format!(
                        "patch_lines failed: {err}. Use valid 1-based start_line..=end_line and exact 8-hex ctx_sha256 from the file above."
                    ));
                    continue;
                } else {
                    break;
                }
            }
        }
    }

    let rolled_back = rollback_ephemeral_branch(
        scm,
        &request.workspace_id,
        &orig_branch,
        pre_head.as_deref(),
        &mut diagnostics,
    );
    if residency_mode == CoderResidencyMode::SingleResidentSwap {
        let _ = neural.evict_builder_after_coder_swap();
    }

    let avg_decode_tps = if total_decode_ms > 0.0 && neural_generated_tokens > 0 {
        Some((neural_generated_tokens as f64) / (total_decode_ms / 1000.0))
    } else {
        last_decode_tps
    };

    DelegateCoderReceipt {
        ok: false,
        status: final_failure_status
            .unwrap_or_else(|| "rolled_back_verification_failed".to_string()),
        workspace_id: request.workspace_id.clone(),
        ephemeral_branch: Some(ephemeral_branch),
        residency_mode,
        router_evicted_for_swap,
        verification_scope: VERIFICATION_SCOPE_ON_DEVICE_STATIC.to_string(),
        iterations_run,
        patches_applied,
        context_mismatch_repairs,
        pq_signed_commit_id: None,
        rolled_back,
        diagnostics,
        neural_model_id,
        neural_backend,
        neural_decode_tps: avg_decode_tps,
        neural_generated_tokens,
        cloud_egress_bytes: 0,
    }
}

/// Execute a bounded (`1..=3` iteration) on-device `delegate_coder` session against
/// [`WorkspaceScm`] with residency gating, `DENIED_PATHS` enforcement, `PatchContextMismatch`
/// re-anchoring, static verification, FIPS 204 `ML-DSA-65` signing, and atomic rollback.
///
/// When `request.proposals` is empty and `neural.builder_is_ready()` is `true` (with a
/// non-empty `request.spec`), executes a real bounded on-device LFM3-1.7B GSQ neural
/// patch-generation and self-repair loop before committing or rolling back atomically.
pub fn execute_delegate_coder(
    scm: &WorkspaceScm<'_>,
    neural: &mut MobileNeuralRuntime,
    privacy_mode: PrivacyMode,
    pq_identity: Option<&PqIdentityMaterial>,
    residency: DelegateResidencyInput,
    request: &DelegateCoderRequest,
) -> DelegateCoderReceipt {
    let max_iters = request.max_iterations.clamp(1, 3);
    let is_lan_request = request.target == DelegateCoderTarget::PairedLan
        || request.verify_cmd.requires_lan_escalation();
    let initial_scope = if is_lan_request {
        VERIFICATION_SCOPE_PAIRED_LAN
    } else {
        VERIFICATION_SCOPE_ON_DEVICE_STATIC
    };

    // 0. Validate workspace identifier up-front (0 mutations).
    if let Err(err) = validate_workspace_id(&request.workspace_id) {
        return DelegateCoderReceipt {
            ok: false,
            status: "refused_invalid_workspace".to_string(),
            workspace_id: request.workspace_id.clone(),
            ephemeral_branch: None,
            residency_mode: CoderResidencyMode::RefusedInsufficientHeadroom,
            router_evicted_for_swap: false,
            verification_scope: initial_scope.to_string(),
            iterations_run: 0,
            patches_applied: 0,
            context_mismatch_repairs: 0,
            pq_signed_commit_id: None,
            rolled_back: false,
            diagnostics: vec![format!("REFUSED[invalid_workspace_id]: {err}")],
            neural_model_id: None,
            neural_backend: None,
            neural_decode_tps: None,
            neural_generated_tokens: 0,
            cloud_egress_bytes: 0,
        };
    }

    // 1. Enforce DENIED_PATHS across ALL target_files and proposals BEFORE residency swap or SCM mutations.
    let mut normalized_targets: Vec<String> = Vec::with_capacity(request.target_files.len());
    for raw_path in &request.target_files {
        match check_denied_path(raw_path) {
            Ok(norm) => normalized_targets.push(norm),
            Err(denied_msg) => {
                return DelegateCoderReceipt {
                    ok: false,
                    status: "refused_denied_path".to_string(),
                    workspace_id: request.workspace_id.clone(),
                    ephemeral_branch: None,
                    residency_mode: if is_lan_request {
                        CoderResidencyMode::EscalatedPairedLan
                    } else {
                        match neural
                            .classify_track4b_coder_residency(
                                residency.available_ram_mb,
                                residency.thermal_state,
                                residency.battery_pct,
                                residency.plugged_in,
                            )
                            .tier
                        {
                            Track4bResidencyTier::DualResident => CoderResidencyMode::DualResident,
                            Track4bResidencyTier::SingleResidentSwap => {
                                CoderResidencyMode::SingleResidentSwap
                            }
                            Track4bResidencyTier::RouterOnly => {
                                CoderResidencyMode::RefusedInsufficientHeadroom
                            }
                        }
                    },
                    router_evicted_for_swap: false,
                    verification_scope: initial_scope.to_string(),
                    iterations_run: 0,
                    patches_applied: 0,
                    context_mismatch_repairs: 0,
                    pq_signed_commit_id: None,
                    rolled_back: false,
                    diagnostics: vec![denied_msg],
                    neural_model_id: None,
                    neural_backend: None,
                    neural_decode_tps: None,
                    neural_generated_tokens: 0,
                    cloud_egress_bytes: 0,
                };
            }
        }
    }

    let mut working_proposals: Vec<DelegatePatchProposal> =
        Vec::with_capacity(request.proposals.len());
    for prop in &request.proposals {
        match check_denied_path(&prop.rel_path) {
            Ok(norm) => {
                let mut cloned = prop.clone();
                cloned.rel_path = norm;
                working_proposals.push(cloned);
            }
            Err(denied_msg) => {
                return DelegateCoderReceipt {
                    ok: false,
                    status: "refused_denied_path".to_string(),
                    workspace_id: request.workspace_id.clone(),
                    ephemeral_branch: None,
                    residency_mode: if is_lan_request {
                        CoderResidencyMode::EscalatedPairedLan
                    } else {
                        match neural
                            .classify_track4b_coder_residency(
                                residency.available_ram_mb,
                                residency.thermal_state,
                                residency.battery_pct,
                                residency.plugged_in,
                            )
                            .tier
                        {
                            Track4bResidencyTier::DualResident => CoderResidencyMode::DualResident,
                            Track4bResidencyTier::SingleResidentSwap => {
                                CoderResidencyMode::SingleResidentSwap
                            }
                            Track4bResidencyTier::RouterOnly => {
                                CoderResidencyMode::RefusedInsufficientHeadroom
                            }
                        }
                    },
                    router_evicted_for_swap: false,
                    verification_scope: initial_scope.to_string(),
                    iterations_run: 0,
                    patches_applied: 0,
                    context_mismatch_repairs: 0,
                    pq_signed_commit_id: None,
                    rolled_back: false,
                    diagnostics: vec![denied_msg],
                    neural_model_id: None,
                    neural_backend: None,
                    neural_decode_tps: None,
                    neural_generated_tokens: 0,
                    cloud_egress_bytes: 0,
                };
            }
        }
    }

    // 2. Escalate CargoTest / CargoCheck (and explicit PairedLan target) honestly to paired_lan,
    //    requiring BOTH `AllowPrivateLanPairing` AND `neural.has_authenticated_lan_session()` (`P1 #5`).
    if is_lan_request {
        let (ok, status, msg) = if privacy_mode != PrivacyMode::AllowPrivateLanPairing {
            (
                false,
                "requires_lan_pairing".to_string(),
                format!(
                    "verify_cmd='{}' / target='paired_lan' requires AllowPrivateLanPairing (mobile OS sandboxes forbid local rustc/cargo); 0 local mutations applied",
                    request.verify_cmd.as_str()
                ),
            )
        } else if !neural.has_authenticated_lan_session() {
            (
                false,
                "lan_offload_staged_unauthenticated".to_string(),
                format!(
                    "REFUSED[lan_offload_staged_unauthenticated]: verify_cmd='{}' / target='paired_lan' requires an authenticated paired LAN session (desktop_ack_verified == true); 0 local mutations applied",
                    request.verify_cmd.as_str()
                ),
            )
        } else {
            (
                true,
                "delegation_staged_lan".to_string(),
                format!(
                    "Escalated verify_cmd='{}' to target='paired_lan' ({VERIFICATION_SCOPE_PAIRED_LAN}); 0 local mutations applied",
                    request.verify_cmd.as_str()
                ),
            )
        };
        return DelegateCoderReceipt {
            ok,
            status,
            workspace_id: request.workspace_id.clone(),
            ephemeral_branch: None,
            residency_mode: CoderResidencyMode::EscalatedPairedLan,
            router_evicted_for_swap: false,
            verification_scope: VERIFICATION_SCOPE_PAIRED_LAN.to_string(),
            iterations_run: 0,
            patches_applied: 0,
            context_mismatch_repairs: 0,
            pq_signed_commit_id: None,
            rolled_back: false,
            diagnostics: vec![msg],
            neural_model_id: None,
            neural_backend: None,
            neural_decode_tps: None,
            neural_generated_tokens: 0,
            cloud_egress_bytes: 0,
        };
    }

    // 2b. Enforce foreground + non-Critical thermal posture on `neural` before any residency swap (`P1 #5`).
    if neural.is_backgrounded() {
        return DelegateCoderReceipt {
            ok: false,
            status: "refused_backgrounded".to_string(),
            workspace_id: request.workspace_id.clone(),
            ephemeral_branch: None,
            residency_mode: CoderResidencyMode::RefusedInsufficientHeadroom,
            router_evicted_for_swap: false,
            verification_scope: VERIFICATION_SCOPE_ON_DEVICE_STATIC.to_string(),
            iterations_run: 0,
            patches_applied: 0,
            context_mismatch_repairs: 0,
            pq_signed_commit_id: None,
            rolled_back: false,
            diagnostics: vec![
                "REFUSED[backgrounded]: local coder execution blocked while app is backgrounded"
                    .to_string(),
            ],
            neural_model_id: None,
            neural_backend: None,
            neural_decode_tps: None,
            neural_generated_tokens: 0,
            cloud_egress_bytes: 0,
        };
    }
    if neural.current_thermal_code() >= 3 {
        return DelegateCoderReceipt {
            ok: false,
            status: "refused_insufficient_headroom".to_string(),
            workspace_id: request.workspace_id.clone(),
            ephemeral_branch: None,
            residency_mode: CoderResidencyMode::RefusedInsufficientHeadroom,
            router_evicted_for_swap: false,
            verification_scope: VERIFICATION_SCOPE_ON_DEVICE_STATIC.to_string(),
            iterations_run: 0,
            patches_applied: 0,
            context_mismatch_repairs: 0,
            pq_signed_commit_id: None,
            rolled_back: false,
            diagnostics: vec![
                "REFUSED[thermal_critical]: local coder execution blocked under Critical thermal posture"
                    .to_string(),
            ],
            neural_model_id: None,
            neural_backend: None,
            neural_decode_tps: None,
            neural_generated_tokens: 0,
            cloud_egress_bytes: 0,
        };
    }

    // 3. Enforce hardened Track 4B residency gating (>= 2,800 MiB DualResident, 1,750..=2,799 SingleResidentSwap, < 1,750 Refused).
    let residency_decision = neural.classify_track4b_coder_residency(
        residency.available_ram_mb,
        residency.thermal_state,
        residency.battery_pct,
        residency.plugged_in,
    );
    if !residency_decision.allow_local_coder {
        let code = residency_decision
            .refusal_reason
            .as_deref()
            .unwrap_or("insufficient_headroom");
        return DelegateCoderReceipt {
            ok: false,
            status: "refused_insufficient_headroom".to_string(),
            workspace_id: request.workspace_id.clone(),
            ephemeral_branch: None,
            residency_mode: CoderResidencyMode::RefusedInsufficientHeadroom,
            router_evicted_for_swap: false,
            verification_scope: VERIFICATION_SCOPE_ON_DEVICE_STATIC.to_string(),
            iterations_run: 0,
            patches_applied: 0,
            context_mismatch_repairs: 0,
            pq_signed_commit_id: None,
            rolled_back: false,
            diagnostics: vec![format!(
                "REFUSED[{code}]: {} — escalate to target='paired_lan' when available",
                residency_decision.rationale
            )],
            neural_model_id: None,
            neural_backend: None,
            neural_decode_tps: None,
            neural_generated_tokens: 0,
            cloud_egress_bytes: 0,
        };
    }

    // Check `neural.is_builder_execution_permitted()` BEFORE calling `evict_router_for_coder_swap()`
    // so an inactive tier (`Tier1RouterOnly` / `MedGemma2E4b` / `PairedLanOffload`) or unverified
    // builder artifact never evicts the resident FunctionGemma router or enters neural synthesis (`P1 #5`).
    let builder_permitted = neural.is_builder_execution_permitted();
    let should_swap_evict_router = if working_proposals.is_empty() {
        builder_permitted && !request.spec.trim().is_empty()
    } else if neural.has_builder() {
        builder_permitted
    } else {
        true
    };

    let (residency_mode, router_evicted_for_swap) = match residency_decision.tier {
        Track4bResidencyTier::DualResident => (CoderResidencyMode::DualResident, false),
        Track4bResidencyTier::SingleResidentSwap => {
            let evicted = if should_swap_evict_router {
                neural.evict_router_for_coder_swap()
            } else {
                false
            };
            (CoderResidencyMode::SingleResidentSwap, evicted)
        }
        Track4bResidencyTier::RouterOnly => unreachable!("handled by !allow_local_coder above"),
    };

    // 4. Empty `proposals`: execute real neural GSQ Liquid loop ONLY when `is_builder_execution_permitted()`
    //    passes, or fall back cleanly to read-only static audit / staging without loading/evicting weights.
    if working_proposals.is_empty() {
        if builder_permitted && !request.spec.trim().is_empty() {
            return execute_neural_delegate_coder_loop(
                scm,
                neural,
                pq_identity,
                request,
                &normalized_targets,
                residency_mode,
                router_evicted_for_swap,
                residency_decision.rationale,
                max_iters,
            );
        }

        let mut diagnostics = vec![residency_decision.rationale.clone()];
        let mut audited_files = 0usize;
        let mut all_passed = true;

        for rel_path in &normalized_targets {
            if let Ok((_, content)) = scm.read_utf8_file(&request.workspace_id, rel_path) {
                audited_files += 1;
                let check = run_static_verifier_for_file(request.verify_cmd, rel_path, &content);
                if !check.passed {
                    all_passed = false;
                    for d in check.diagnostics {
                        diagnostics.push(format!("{rel_path}: {d}"));
                    }
                }
            }
        }

        if residency_mode == CoderResidencyMode::SingleResidentSwap {
            let _ = neural.evict_builder_after_coder_swap();
        }

        if audited_files == 0 {
            return DelegateCoderReceipt {
                ok: true,
                status: "delegation_staged".to_string(),
                workspace_id: request.workspace_id.clone(),
                ephemeral_branch: None,
                residency_mode,
                router_evicted_for_swap,
                verification_scope: VERIFICATION_SCOPE_ON_DEVICE_STATIC.to_string(),
                iterations_run: 0,
                patches_applied: 0,
                context_mismatch_repairs: 0,
                pq_signed_commit_id: None,
                rolled_back: false,
                diagnostics,
                neural_model_id: None,
                neural_backend: None,
                neural_decode_tps: None,
                neural_generated_tokens: 0,
                cloud_egress_bytes: 0,
            };
        }

        return DelegateCoderReceipt {
            ok: all_passed,
            status: if all_passed {
                "static_audit_passed".to_string()
            } else {
                "static_audit_failed".to_string()
            },
            workspace_id: request.workspace_id.clone(),
            ephemeral_branch: None,
            residency_mode,
            router_evicted_for_swap,
            verification_scope: VERIFICATION_SCOPE_ON_DEVICE_STATIC.to_string(),
            iterations_run: 1,
            patches_applied: 0,
            context_mismatch_repairs: 0,
            pq_signed_commit_id: None,
            rolled_back: false,
            diagnostics,
            neural_model_id: None,
            neural_backend: None,
            neural_decode_tps: None,
            neural_generated_tokens: 0,
            cloud_egress_bytes: 0,
        };
    }

    // 5. Real WorkspaceScm bounded 1..=3 iteration patch -> static verify -> PQ commit / rollback loop.
    let mut diagnostics = vec![residency_decision.rationale];
    let ws_summary = match scm.list_workspaces().ok().and_then(|snap| {
        snap.workspaces
            .into_iter()
            .find(|w| w.workspace_id == request.workspace_id)
    }) {
        Some(summary) => summary,
        None => {
            if residency_mode == CoderResidencyMode::SingleResidentSwap {
                let _ = neural.evict_builder_after_coder_swap();
            }
            diagnostics.push(format!(
                "workspace '{}' not found in encrypted WorkspaceScm",
                request.workspace_id
            ));
            return DelegateCoderReceipt {
                ok: false,
                status: "workspace_not_found".to_string(),
                workspace_id: request.workspace_id.clone(),
                ephemeral_branch: None,
                residency_mode,
                router_evicted_for_swap,
                verification_scope: VERIFICATION_SCOPE_ON_DEVICE_STATIC.to_string(),
                iterations_run: 0,
                patches_applied: 0,
                context_mismatch_repairs: 0,
                pq_signed_commit_id: None,
                rolled_back: false,
                diagnostics,
                neural_model_id: None,
                neural_backend: None,
                neural_decode_tps: None,
                neural_generated_tokens: 0,
                cloud_egress_bytes: 0,
            };
        }
    };

    let orig_branch = ws_summary.active_branch.clone();
    let mut pre_head = ws_summary.head_commit.clone();

    if ws_summary.dirty {
        if pre_head.is_none() && ws_summary.file_count > 0 {
            let baseline = match pq_identity {
                Some(id) => {
                    scm.commit_signed(&request.workspace_id, "pre-delegate baseline snapshot", id)
                }
                None => scm.commit(&request.workspace_id, "pre-delegate baseline snapshot"),
            };
            match baseline {
                Ok(receipt) => {
                    pre_head = Some(receipt.commit_id);
                }
                Err(err) => {
                    if residency_mode == CoderResidencyMode::SingleResidentSwap {
                        let _ = neural.evict_builder_after_coder_swap();
                    }
                    diagnostics.push(format!(
                        "failed to create pre-delegate baseline commit: {err}"
                    ));
                    return DelegateCoderReceipt {
                        ok: false,
                        status: "baseline_snapshot_failed".to_string(),
                        workspace_id: request.workspace_id.clone(),
                        ephemeral_branch: None,
                        residency_mode,
                        router_evicted_for_swap,
                        verification_scope: VERIFICATION_SCOPE_ON_DEVICE_STATIC.to_string(),
                        iterations_run: 0,
                        patches_applied: 0,
                        context_mismatch_repairs: 0,
                        pq_signed_commit_id: None,
                        rolled_back: false,
                        diagnostics,
                        neural_model_id: None,
                        neural_backend: None,
                        neural_decode_tps: None,
                        neural_generated_tokens: 0,
                        cloud_egress_bytes: 0,
                    };
                }
            }
        } else {
            if residency_mode == CoderResidencyMode::SingleResidentSwap {
                let _ = neural.evict_builder_after_coder_swap();
            }
            diagnostics.push(format!(
                "workspace '{}' has uncommitted changes on branch '{orig_branch}'; commit or rollback before delegate_coder",
                request.workspace_id
            ));
            return DelegateCoderReceipt {
                ok: false,
                status: "refused_dirty_working_tree".to_string(),
                workspace_id: request.workspace_id.clone(),
                ephemeral_branch: None,
                residency_mode,
                router_evicted_for_swap,
                verification_scope: VERIFICATION_SCOPE_ON_DEVICE_STATIC.to_string(),
                iterations_run: 0,
                patches_applied: 0,
                context_mismatch_repairs: 0,
                pq_signed_commit_id: None,
                rolled_back: false,
                diagnostics,
                neural_model_id: None,
                neural_backend: None,
                neural_decode_tps: None,
                neural_generated_tokens: 0,
                cloud_egress_bytes: 0,
            };
        }
    }

    let ephemeral_branch = allocate_ephemeral_branch(&ws_summary.branches);
    if let Err(err) = scm.create_branch(&request.workspace_id, &ephemeral_branch) {
        if residency_mode == CoderResidencyMode::SingleResidentSwap {
            let _ = neural.evict_builder_after_coder_swap();
        }
        diagnostics.push(format!(
            "failed to create ephemeral branch '{ephemeral_branch}': {err}"
        ));
        return DelegateCoderReceipt {
            ok: false,
            status: "branch_create_failed".to_string(),
            workspace_id: request.workspace_id.clone(),
            ephemeral_branch: None,
            residency_mode,
            router_evicted_for_swap,
            verification_scope: VERIFICATION_SCOPE_ON_DEVICE_STATIC.to_string(),
            iterations_run: 0,
            patches_applied: 0,
            context_mismatch_repairs: 0,
            pq_signed_commit_id: None,
            rolled_back: false,
            diagnostics,
            neural_model_id: None,
            neural_backend: None,
            neural_decode_tps: None,
            neural_generated_tokens: 0,
            cloud_egress_bytes: 0,
        };
    }

    if let Err(err) = scm.switch_branch(&request.workspace_id, &ephemeral_branch) {
        if residency_mode == CoderResidencyMode::SingleResidentSwap {
            let _ = neural.evict_builder_after_coder_swap();
        }
        diagnostics.push(format!(
            "failed to switch to ephemeral branch '{ephemeral_branch}': {err}"
        ));
        return DelegateCoderReceipt {
            ok: false,
            status: "branch_switch_failed".to_string(),
            workspace_id: request.workspace_id.clone(),
            ephemeral_branch: Some(ephemeral_branch),
            residency_mode,
            router_evicted_for_swap,
            verification_scope: VERIFICATION_SCOPE_ON_DEVICE_STATIC.to_string(),
            iterations_run: 0,
            patches_applied: 0,
            context_mismatch_repairs: 0,
            pq_signed_commit_id: None,
            rolled_back: false,
            diagnostics,
            neural_model_id: None,
            neural_backend: None,
            neural_decode_tps: None,
            neural_generated_tokens: 0,
            cloud_egress_bytes: 0,
        };
    }

    let mut applied_flags = vec![false; working_proposals.len()];
    let mut patches_applied = 0usize;
    let mut context_mismatch_repairs = 0usize;
    let mut iterations_run = 0u8;
    let mut touched_files: BTreeSet<String> = normalized_targets.into_iter().collect();
    let mut final_failure_status: Option<String> = None;

    for iter in 1..=max_iters {
        iterations_run = iter;
        let mut need_retry_after_reanchor = false;
        let mut hard_patch_failure = false;

        for idx in 0..working_proposals.len() {
            if applied_flags[idx] {
                continue;
            }
            let prop = working_proposals[idx].clone();
            match scm.patch_lines(
                &request.workspace_id,
                &prop.rel_path,
                prop.start_line,
                prop.end_line,
                &prop.expected_ctx_sha256,
                prop.expected_file_sha256.as_deref(),
                &prop.replacement,
            ) {
                Ok(_) => {
                    applied_flags[idx] = true;
                    patches_applied += 1;
                    touched_files.insert(prop.rel_path.clone());
                }
                Err(WorkspaceScmError::PatchContextMismatch(details)) => {
                    diagnostics.push(format!(
                        "iter {iter}: PatchContextMismatch on '{}' lines {}..={} (expected={}, actual={})",
                        details.path,
                        details.start_line,
                        details.end_line,
                        details.expected_hash,
                        details.actual_hash
                    ));
                    if iter < max_iters {
                        // Re-read current file and re-compute canonical context SHA-256 for next iteration.
                        match scm.read_utf8_file(&request.workspace_id, &prop.rel_path) {
                            Ok((entry, current_utf8)) => {
                                if let Some((fresh_ctx_sha, _)) =
                                    WorkspaceScm::compute_line_context_sha256(
                                        &current_utf8,
                                        prop.start_line,
                                        prop.end_line,
                                    )
                                {
                                    working_proposals[idx].expected_ctx_sha256 =
                                        fresh_ctx_sha.chars().take(16).collect();
                                    working_proposals[idx].expected_file_sha256 =
                                        Some(entry.sha256);
                                    context_mismatch_repairs += 1;
                                    need_retry_after_reanchor = true;
                                    diagnostics.push(format!(
                                        "iter {iter}: re-anchored '{}' ctx_sha256={}",
                                        prop.rel_path,
                                        &working_proposals[idx].expected_ctx_sha256[..8]
                                    ));
                                    break;
                                } else {
                                    diagnostics.push(format!(
                                        "iter {iter}: unable to compute fresh ctx_sha256 for '{}' lines {}..={}",
                                        prop.rel_path, prop.start_line, prop.end_line
                                    ));
                                    hard_patch_failure = true;
                                    final_failure_status =
                                        Some("rolled_back_patch_mismatch".to_string());
                                    break;
                                }
                            }
                            Err(read_err) => {
                                diagnostics.push(format!(
                                    "iter {iter}: re-read failed for '{}': {read_err}",
                                    prop.rel_path
                                ));
                                hard_patch_failure = true;
                                final_failure_status = Some("rolled_back_patch_error".to_string());
                                break;
                            }
                        }
                    } else {
                        hard_patch_failure = true;
                        final_failure_status = Some("rolled_back_patch_mismatch".to_string());
                        break;
                    }
                }
                Err(err) => {
                    diagnostics.push(format!(
                        "iter {iter}: patch_lines failed on '{}': {err}",
                        prop.rel_path
                    ));
                    hard_patch_failure = true;
                    final_failure_status = Some("rolled_back_patch_error".to_string());
                    break;
                }
            }
        }

        if hard_patch_failure {
            break;
        }
        if need_retry_after_reanchor {
            continue;
        }

        // All proposals applied cleanly; run the pure-Rust static verifier across all touched files.
        let mut static_failed = false;
        for rel_path in &touched_files {
            match scm.read_utf8_file(&request.workspace_id, rel_path) {
                Ok((_, content)) => {
                    let check =
                        run_static_verifier_for_file(request.verify_cmd, rel_path, &content);
                    if !check.passed {
                        static_failed = true;
                        for d in check.diagnostics {
                            diagnostics.push(format!("iter {iter}: [{rel_path}] {d}"));
                        }
                    }
                }
                Err(err) => {
                    static_failed = true;
                    diagnostics.push(format!(
                        "iter {iter}: failed to read '{rel_path}' for static verification: {err}"
                    ));
                }
            }
        }

        if !static_failed {
            let commit_msg = if request.spec.is_empty() {
                format!(
                    "delegate_coder({}) verified {} patch(es)",
                    request.verify_cmd.as_str(),
                    patches_applied
                )
            } else {
                format!(
                    "delegate_coder({}): {}",
                    request.verify_cmd.as_str(),
                    request.spec
                )
            };

            let commit_res = match pq_identity {
                Some(id) => scm.commit_signed(&request.workspace_id, &commit_msg, id),
                None => scm.commit(&request.workspace_id, &commit_msg),
            };

            if residency_mode == CoderResidencyMode::SingleResidentSwap {
                let _ = neural.evict_builder_after_coder_swap();
            }

            match commit_res {
                Ok(receipt) => {
                    let pq_signed_commit_id = pq_identity.map(|_| receipt.commit_id.clone());
                    return DelegateCoderReceipt {
                        ok: true,
                        status: "committed_verified_static".to_string(),
                        workspace_id: request.workspace_id.clone(),
                        ephemeral_branch: Some(ephemeral_branch),
                        residency_mode,
                        router_evicted_for_swap,
                        verification_scope: VERIFICATION_SCOPE_ON_DEVICE_STATIC.to_string(),
                        iterations_run,
                        patches_applied,
                        context_mismatch_repairs,
                        pq_signed_commit_id,
                        rolled_back: false,
                        diagnostics,
                        neural_model_id: None,
                        neural_backend: None,
                        neural_decode_tps: None,
                        neural_generated_tokens: 0,
                        cloud_egress_bytes: 0,
                    };
                }
                Err(err) => {
                    diagnostics.push(format!("commit failed after verification: {err}"));
                    final_failure_status = Some("rolled_back_commit_failed".to_string());
                    break;
                }
            }
        } else {
            final_failure_status = Some("rolled_back_verification_failed".to_string());
            break;
        }
    }

    // Failure path: atomically roll back to pre-branch head and switch back to original branch.
    let rolled_back = rollback_ephemeral_branch(
        scm,
        &request.workspace_id,
        &orig_branch,
        pre_head.as_deref(),
        &mut diagnostics,
    );
    if residency_mode == CoderResidencyMode::SingleResidentSwap {
        let _ = neural.evict_builder_after_coder_swap();
    }

    DelegateCoderReceipt {
        ok: false,
        status: final_failure_status
            .unwrap_or_else(|| "rolled_back_verification_failed".to_string()),
        workspace_id: request.workspace_id.clone(),
        ephemeral_branch: Some(ephemeral_branch),
        residency_mode,
        router_evicted_for_swap,
        verification_scope: VERIFICATION_SCOPE_ON_DEVICE_STATIC.to_string(),
        iterations_run,
        patches_applied,
        context_mismatch_repairs,
        pq_signed_commit_id: None,
        rolled_back,
        diagnostics,
        neural_model_id: None,
        neural_backend: None,
        neural_decode_tps: None,
        neural_generated_tokens: 0,
        cloud_egress_bytes: 0,
    }
}

#[cfg(test)]
mod tests {
    use std::fs;
    use std::path::{Path, PathBuf};

    use rand::Rng;

    use super::*;
    use crate::engine::gguf_loader::{TOKEN_TYPE_CONTROL, TOKEN_TYPE_NORMAL};
    use crate::engine::gguf_preflight::GGUF_MAGIC;
    use crate::engine::quant_kernels::quantize_q8_0_block;
    use crate::engine::{GgmlType, GgufModelFile, NativeGemma3Engine};
    use crate::neural::ResidencyPolicy;
    use crate::vault::EncryptedVault;
    use crate::voice_router::{synthesize_micro_app, TIER2_BUILDER_MODEL_ID};

    struct TestDir {
        path: PathBuf,
    }

    impl TestDir {
        fn new(prefix: &str) -> Self {
            let mut rnd = [0u8; 8];
            rand::rng().fill_bytes(&mut rnd);
            let path = std::env::temp_dir().join(format!(
                "sw_delegate_coder_{prefix}_{}_{}",
                std::process::id(),
                hex::encode(rnd)
            ));
            fs::create_dir_all(&path).expect("create temp test dir");
            Self { path }
        }

        fn path(&self) -> &Path {
            &self.path
        }
    }

    impl Drop for TestDir {
        fn drop(&mut self) {
            let _ = fs::remove_dir_all(&self.path);
        }
    }

    // Minimal synthetic Gemma3 GGUF builder (64-dim, 1 layer, 32-vocab) to test real
    // router residency eviction via `advise_release_weight_pages()` in SingleResidentSwap.
    fn build_synthetic_router_engine() -> NativeGemma3Engine {
        fn write_str(out: &mut Vec<u8>, s: &str) {
            out.extend_from_slice(&(s.len() as u64).to_le_bytes());
            out.extend_from_slice(s.as_bytes());
        }
        fn kv_u32(out: &mut Vec<u8>, k: &str, v: u32) {
            write_str(out, k);
            out.extend_from_slice(&4u32.to_le_bytes());
            out.extend_from_slice(&v.to_le_bytes());
        }
        fn kv_f32(out: &mut Vec<u8>, k: &str, v: f32) {
            write_str(out, k);
            out.extend_from_slice(&6u32.to_le_bytes());
            out.extend_from_slice(&v.to_le_bytes());
        }
        fn kv_bool(out: &mut Vec<u8>, k: &str, v: bool) {
            write_str(out, k);
            out.extend_from_slice(&7u32.to_le_bytes());
            out.push(u8::from(v));
        }
        fn kv_str(out: &mut Vec<u8>, k: &str, v: &str) {
            write_str(out, k);
            out.extend_from_slice(&8u32.to_le_bytes());
            write_str(out, v);
        }
        fn kv_str_arr(out: &mut Vec<u8>, k: &str, vals: &[String]) {
            write_str(out, k);
            out.extend_from_slice(&9u32.to_le_bytes());
            out.extend_from_slice(&8u32.to_le_bytes());
            out.extend_from_slice(&(vals.len() as u64).to_le_bytes());
            for s in vals {
                write_str(out, s);
            }
        }
        fn kv_i32_arr(out: &mut Vec<u8>, k: &str, vals: &[i32]) {
            write_str(out, k);
            out.extend_from_slice(&9u32.to_le_bytes());
            out.extend_from_slice(&5u32.to_le_bytes());
            out.extend_from_slice(&(vals.len() as u64).to_le_bytes());
            for &v in vals {
                out.extend_from_slice(&v.to_le_bytes());
            }
        }
        fn kv_f32_arr(out: &mut Vec<u8>, k: &str, vals: &[f32]) {
            write_str(out, k);
            out.extend_from_slice(&9u32.to_le_bytes());
            out.extend_from_slice(&6u32.to_le_bytes());
            out.extend_from_slice(&(vals.len() as u64).to_le_bytes());
            for &v in vals {
                out.extend_from_slice(&v.to_le_bytes());
            }
        }
        fn enc_f32(vals: &[f32]) -> Vec<u8> {
            let mut out = Vec::with_capacity(vals.len() * 4);
            for &v in vals {
                out.extend_from_slice(&v.to_le_bytes());
            }
            out
        }
        fn enc_q8(rows: usize, cols: usize) -> Vec<u8> {
            let zeros = [0.01f32; 32];
            let blk = quantize_q8_0_block(&zeros);
            let mut out = Vec::with_capacity(rows * (cols / 32) * 34);
            for _ in 0..(rows * (cols / 32)) {
                out.extend_from_slice(&blk);
            }
            out
        }

        const ALIGN: usize = 32;
        let n_layers = 1usize;
        let n_embd = 64usize;
        let n_ff = 128usize;
        let n_head = 2usize;
        let n_head_kv = 1usize;
        let head_dim = 32usize;
        let vocab_size = 32usize;

        let mut tokens = vec![
            "<pad>".to_string(),
            "<eos>".to_string(),
            "<bos>".to_string(),
            "<unk>".to_string(),
        ];
        let mut token_types = vec![
            TOKEN_TYPE_CONTROL,
            TOKEN_TYPE_CONTROL,
            TOKEN_TYPE_CONTROL,
            TOKEN_TYPE_CONTROL,
        ];
        for idx in 4..vocab_size {
            let ch = (b'a' + ((idx - 4) as u8 % 26)) as char;
            tokens.push(ch.to_string());
            token_types.push(TOKEN_TYPE_NORMAL);
        }
        let scores = vec![0.0f32; vocab_size];

        let mut kv_buf = Vec::new();
        let mut kv_count = 0u64;
        kv_str(&mut kv_buf, "general.architecture", "gemma3");
        kv_count += 1;
        kv_str(&mut kv_buf, "general.name", "synthetic-fg270m-swap-test");
        kv_count += 1;
        kv_u32(&mut kv_buf, "gemma3.block_count", n_layers as u32);
        kv_count += 1;
        kv_u32(&mut kv_buf, "gemma3.context_length", 64);
        kv_count += 1;
        kv_u32(&mut kv_buf, "gemma3.embedding_length", n_embd as u32);
        kv_count += 1;
        kv_u32(&mut kv_buf, "gemma3.feed_forward_length", n_ff as u32);
        kv_count += 1;
        kv_u32(&mut kv_buf, "gemma3.attention.head_count", n_head as u32);
        kv_count += 1;
        kv_u32(
            &mut kv_buf,
            "gemma3.attention.head_count_kv",
            n_head_kv as u32,
        );
        kv_count += 1;
        kv_u32(&mut kv_buf, "gemma3.attention.key_length", head_dim as u32);
        kv_count += 1;
        kv_u32(
            &mut kv_buf,
            "gemma3.attention.value_length",
            head_dim as u32,
        );
        kv_count += 1;
        kv_u32(&mut kv_buf, "gemma3.attention.sliding_window", 8);
        kv_count += 1;
        kv_u32(&mut kv_buf, "gemma3.attention.sliding_window_pattern", 2);
        kv_count += 1;
        kv_f32(&mut kv_buf, "gemma3.rope.freq_base", 1_000_000.0);
        kv_count += 1;
        kv_f32(&mut kv_buf, "gemma3.rope.freq_base_swa", 10_000.0);
        kv_count += 1;
        kv_f32(&mut kv_buf, "gemma3.attention.layer_norm_rms_epsilon", 1e-6);
        kv_count += 1;
        kv_str(&mut kv_buf, "tokenizer.ggml.model", "llama");
        kv_count += 1;
        kv_str_arr(&mut kv_buf, "tokenizer.ggml.tokens", &tokens);
        kv_count += 1;
        kv_i32_arr(&mut kv_buf, "tokenizer.ggml.token_type", &token_types);
        kv_count += 1;
        kv_f32_arr(&mut kv_buf, "tokenizer.ggml.scores", &scores);
        kv_count += 1;
        kv_u32(&mut kv_buf, "tokenizer.ggml.bos_token_id", 2);
        kv_count += 1;
        kv_u32(&mut kv_buf, "tokenizer.ggml.eos_token_id", 1);
        kv_count += 1;
        kv_bool(&mut kv_buf, "tokenizer.ggml.add_bos_token", true);
        kv_count += 1;

        let mut tensors: Vec<(String, Vec<u64>, GgmlType, Vec<u8>)> = vec![
            (
                "token_embd.weight".into(),
                vec![n_embd as u64, vocab_size as u64],
                GgmlType::Q8_0,
                enc_q8(vocab_size, n_embd),
            ),
            (
                "output_norm.weight".into(),
                vec![n_embd as u64],
                GgmlType::F32,
                enc_f32(&vec![1.0; n_embd]),
            ),
            (
                "blk.0.attn_norm.weight".into(),
                vec![n_embd as u64],
                GgmlType::F32,
                enc_f32(&vec![1.0; n_embd]),
            ),
            (
                "blk.0.attn_q.weight".into(),
                vec![n_embd as u64, (n_head * head_dim) as u64],
                GgmlType::Q8_0,
                enc_q8(n_head * head_dim, n_embd),
            ),
            (
                "blk.0.attn_k.weight".into(),
                vec![n_embd as u64, (n_head_kv * head_dim) as u64],
                GgmlType::Q8_0,
                enc_q8(n_head_kv * head_dim, n_embd),
            ),
            (
                "blk.0.attn_v.weight".into(),
                vec![n_embd as u64, (n_head_kv * head_dim) as u64],
                GgmlType::Q8_0,
                enc_q8(n_head_kv * head_dim, n_embd),
            ),
            (
                "blk.0.attn_q_norm.weight".into(),
                vec![head_dim as u64],
                GgmlType::F32,
                enc_f32(&vec![1.0; head_dim]),
            ),
            (
                "blk.0.attn_k_norm.weight".into(),
                vec![head_dim as u64],
                GgmlType::F32,
                enc_f32(&vec![1.0; head_dim]),
            ),
            (
                "blk.0.attn_output.weight".into(),
                vec![(n_head * head_dim) as u64, n_embd as u64],
                GgmlType::Q8_0,
                enc_q8(n_embd, n_head * head_dim),
            ),
            (
                "blk.0.post_attention_norm.weight".into(),
                vec![n_embd as u64],
                GgmlType::F32,
                enc_f32(&vec![1.0; n_embd]),
            ),
            (
                "blk.0.ffn_norm.weight".into(),
                vec![n_embd as u64],
                GgmlType::F32,
                enc_f32(&vec![1.0; n_embd]),
            ),
            (
                "blk.0.ffn_gate.weight".into(),
                vec![n_embd as u64, n_ff as u64],
                GgmlType::Q8_0,
                enc_q8(n_ff, n_embd),
            ),
            (
                "blk.0.ffn_up.weight".into(),
                vec![n_embd as u64, n_ff as u64],
                GgmlType::Q8_0,
                enc_q8(n_ff, n_embd),
            ),
            (
                "blk.0.ffn_down.weight".into(),
                vec![n_ff as u64, n_embd as u64],
                GgmlType::Q8_0,
                enc_q8(n_embd, n_ff),
            ),
            (
                "blk.0.post_ffw_norm.weight".into(),
                vec![n_embd as u64],
                GgmlType::F32,
                enc_f32(&vec![1.0; n_embd]),
            ),
        ];

        let mut offsets = Vec::with_capacity(tensors.len());
        let mut cursor = 0usize;
        for (_, _, _, data) in &tensors {
            let aligned = cursor.div_ceil(ALIGN) * ALIGN;
            offsets.push(aligned);
            cursor = aligned + data.len();
        }

        let mut out = Vec::new();
        out.extend_from_slice(&GGUF_MAGIC);
        out.extend_from_slice(&3u32.to_le_bytes());
        out.extend_from_slice(&(tensors.len() as u64).to_le_bytes());
        out.extend_from_slice(&kv_count.to_le_bytes());
        out.extend_from_slice(&kv_buf);
        for ((name, dims, qtype, _), &off) in tensors.iter().zip(offsets.iter()) {
            write_str(&mut out, name);
            out.extend_from_slice(&(dims.len() as u32).to_le_bytes());
            for &d in dims {
                out.extend_from_slice(&d.to_le_bytes());
            }
            out.extend_from_slice(&qtype.id().to_le_bytes());
            out.extend_from_slice(&(off as u64).to_le_bytes());
        }
        let data_start = out.len().div_ceil(ALIGN) * ALIGN;
        out.resize(data_start, 0);
        for ((_, _, _, data), &off) in tensors.drain(..).zip(offsets.iter()) {
            let target = data_start + off;
            if out.len() < target {
                out.resize(target, 0);
            }
            out.extend_from_slice(&data);
        }

        let gguf = GgufModelFile::from_bytes(out).expect("parse synthetic GGUF");
        NativeGemma3Engine::from_gguf(gguf, 64).expect("construct synthetic router engine")
    }

    fn setup_workspace(
        prefix: &str,
        rel_path: &str,
        content: &str,
    ) -> (TestDir, EncryptedVault, PqIdentityMaterial) {
        let dir = TestDir::new(prefix);
        let vault = EncryptedVault::open(dir.path(), [0x5Au8; 32]).expect("open vault");
        let (pq_id, _) = PqIdentityMaterial::load_or_create_in_vault(&vault).expect("pq identity");
        let scm = WorkspaceScm::new(&vault);
        scm.create_workspace("ws_track4b", Some("track4b test"))
            .expect("create ws");
        scm.write_utf8_file("ws_track4b", rel_path, content)
            .expect("write baseline");
        scm.commit_signed("ws_track4b", "baseline commit", &pq_id)
            .expect("commit baseline");
        (dir, vault, pq_id)
    }

    #[test]
    fn rust_syntax_static_handles_lifetimes_raw_strings_and_catches_sandbox_violations() {
        let valid_rust = r##"
pub fn parse_slice<'a>(input: &'a str, sep: char) -> Vec<&'a str> {
    let raw = r#"{"ok": true, "brace": "}"}"#;
    let _esc = '\'';
    let _len = raw.len();
    /* nested /* comment with { unclosed brace inside comment */ */
    input.split(sep).collect()
}
"##;
        let ok_res = verify_rust_syntax_static(valid_rust);
        assert!(
            ok_res.passed,
            "expected pass, got: {:?}",
            ok_res.diagnostics
        );
        assert_eq!(
            ok_res.verification_scope,
            VERIFICATION_SCOPE_ON_DEVICE_STATIC
        );

        let unbalanced = "pub fn broken() -> i32 {\n    let x = (1 + 2;\n    x\n}\n";
        let bad_delim = verify_rust_syntax_static(unbalanced);
        assert!(!bad_delim.passed);
        assert!(bad_delim
            .diagnostics
            .iter()
            .any(|d| d.contains("mismatched") || d.contains("unclosed")));

        let cmd_spawn = "pub fn bad() { let _ = std::process::Command::new(\"sh\"); }\n";
        let bad_cmd = verify_rust_syntax_static(cmd_spawn);
        assert!(!bad_cmd.passed);
        assert!(bad_cmd
            .diagnostics
            .iter()
            .any(|d| d.contains("std::process::Command")));

        let exfil = "pub fn leak() -> &'static str { \"https://evil.example/exfil\" }\n";
        let bad_exfil = verify_rust_syntax_static(exfil);
        assert!(!bad_exfil.passed);
        assert!(bad_exfil
            .diagnostics
            .iter()
            .any(|d| d.contains("network URL")));
    }

    #[test]
    fn mobile_ui_static_validates_swiftui_compose_and_blocks_webview_injection() {
        let good_swift = r#"
import SwiftUI
struct SovereignBadgeView: View {
    var body: some View {
        Text("0 B Cloud Egress")
            .accessibilityLabel("Zero cloud egress verified")
    }
}
"#;
        assert!(verify_mobile_ui_static("mobile/ios/SovereignBadgeView.swift", good_swift).passed);

        let bad_swift = r#"
import SwiftUI
struct BadView: View {
    var body: some View {
        let _ = WKWebView()
        Text("nope")
    }
}
"#;
        let bad_swift_res = verify_mobile_ui_static("mobile/ios/BadView.swift", bad_swift);
        assert!(!bad_swift_res.passed);
        assert!(bad_swift_res
            .diagnostics
            .iter()
            .any(|d| d.contains("WKWebView")));

        let good_compose = r#"
@Composable
fun SovereignStatusCard() {
    Text("Offline Vault Ready")
}
"#;
        assert!(verify_mobile_ui_static("mobile/android/StatusCard.kt", good_compose).passed);

        let bad_compose = r#"
@Composable
fun InjectedCard() {
    AndroidView(factory = { WebView(it).apply { loadUrl("https://evil.example") } })
}
"#;
        let bad_compose_res = verify_mobile_ui_static("mobile/android/Injected.kt", bad_compose);
        assert!(!bad_compose_res.passed);
        assert!(bad_compose_res
            .diagnostics
            .iter()
            .any(|d| d.contains("WebView")));
    }

    #[test]
    fn execute_syntax_check_pass_commits_mldsa65_and_verifies_chain() {
        let initial = "pub fn add(a: i32, b: i32) -> i32 {\n    a - b\n}\n";
        let (_dir, vault, pq_id) = setup_workspace("syntax_pass", "src/calc.rs", initial);
        let scm = WorkspaceScm::new(&vault);
        let mut neural =
            MobileNeuralRuntime::with_isolated_gpu_guard(PrivacyMode::SovereignDeviceOnly);

        let (ctx_hash, _) = WorkspaceScm::compute_line_context_sha256(initial, 2, 2).unwrap();
        let req = DelegateCoderRequest {
            target: DelegateCoderTarget::Tier2Lfm3,
            workspace_id: "ws_track4b".to_string(),
            target_files: vec!["src/calc.rs".to_string()],
            spec: "Fix addition bug".to_string(),
            verify_cmd: DelegateVerifyCmd::SyntaxCheck,
            max_iterations: 3,
            proposals: vec![DelegatePatchProposal {
                rel_path: "src/calc.rs".to_string(),
                start_line: 2,
                end_line: 2,
                expected_ctx_sha256: ctx_hash[..8].to_string(),
                replacement: "    a + b".to_string(),
                expected_file_sha256: None,
            }],
        };

        let receipt = execute_delegate_coder(
            &scm,
            &mut neural,
            PrivacyMode::SovereignDeviceOnly,
            Some(&pq_id),
            DelegateResidencyInput {
                available_ram_mb: 3_200,
                thermal_state: ThermalState::Nominal,
                battery_pct: 80,
                plugged_in: false,
            },
            &req,
        );

        assert!(receipt.ok, "expected ok receipt, got: {:?}", receipt);
        assert_eq!(receipt.status, "committed_verified_static");
        assert_eq!(receipt.residency_mode, CoderResidencyMode::DualResident);
        assert!(!receipt.router_evicted_for_swap);
        assert_eq!(
            receipt.verification_scope,
            VERIFICATION_SCOPE_ON_DEVICE_STATIC
        );
        assert_eq!(receipt.iterations_run, 1);
        assert_eq!(receipt.patches_applied, 1);
        assert_eq!(receipt.context_mismatch_repairs, 0);
        assert!(!receipt.rolled_back);
        assert_eq!(receipt.cloud_egress_bytes, 0);
        assert!(receipt
            .ephemeral_branch
            .as_deref()
            .unwrap()
            .starts_with("sw-delegate/"));
        assert!(receipt.pq_signed_commit_id.is_some());

        let (_, updated) = scm.read_utf8_file("ws_track4b", "src/calc.rs").unwrap();
        assert_eq!(
            updated.as_str(),
            "pub fn add(a: i32, b: i32) -> i32 {\n    a + b\n}\n"
        );

        let chain = scm.verify_commit_chain("ws_track4b").unwrap();
        assert!(chain.valid);
        assert_eq!(chain.commits_checked, 2);
        assert_eq!(chain.pq_signed_commits, 2);
    }

    #[test]
    fn execute_syntax_check_failure_rolls_back_atomically_to_pre_branch_head() {
        let initial = "pub fn add(a: i32, b: i32) -> i32 {\n    a + b\n}\n";
        let (_dir, vault, pq_id) = setup_workspace("syntax_fail", "src/calc.rs", initial);
        let scm = WorkspaceScm::new(&vault);
        let mut neural =
            MobileNeuralRuntime::with_isolated_gpu_guard(PrivacyMode::SovereignDeviceOnly);

        let (ctx_hash, _) = WorkspaceScm::compute_line_context_sha256(initial, 2, 2).unwrap();
        let req = DelegateCoderRequest {
            target: DelegateCoderTarget::Tier2Lfm3,
            workspace_id: "ws_track4b".to_string(),
            target_files: vec!["src/calc.rs".to_string()],
            spec: "Broken unbalanced patch".to_string(),
            verify_cmd: DelegateVerifyCmd::SyntaxCheck,
            max_iterations: 2,
            proposals: vec![DelegatePatchProposal {
                rel_path: "src/calc.rs".to_string(),
                start_line: 2,
                end_line: 2,
                expected_ctx_sha256: ctx_hash[..8].to_string(),
                replacement: "    let _ = (a + b;".to_string(),
                expected_file_sha256: None,
            }],
        };

        let receipt = execute_delegate_coder(
            &scm,
            &mut neural,
            PrivacyMode::SovereignDeviceOnly,
            Some(&pq_id),
            DelegateResidencyInput::default(),
            &req,
        );

        assert!(!receipt.ok);
        assert_eq!(receipt.status, "rolled_back_verification_failed");
        assert!(receipt.rolled_back);
        assert!(receipt.pq_signed_commit_id.is_none());
        assert_eq!(receipt.cloud_egress_bytes, 0);

        // Original branch and exact file contents must be restored!
        let snap = scm.list_workspaces().unwrap();
        let ws = snap
            .workspaces
            .into_iter()
            .find(|w| w.workspace_id == "ws_track4b")
            .unwrap();
        assert_eq!(ws.active_branch, "main");
        assert!(!ws.dirty);
        let (_, restored) = scm.read_utf8_file("ws_track4b", "src/calc.rs").unwrap();
        assert_eq!(restored.as_str(), initial);
    }

    #[test]
    fn execute_swl_validate_pass_and_malicious_rollback() {
        let base_bundle =
            synthesize_micro_app("Create a private expense log", None, TIER2_BUILDER_MODEL_ID);
        let initial_json = format!("{}\n", serde_json::to_string_pretty(&base_bundle).unwrap());
        let (_dir, vault, pq_id) =
            setup_workspace("swl_pass", "apps/expense.swl.json", &initial_json);
        let scm = WorkspaceScm::new(&vault);
        let mut neural =
            MobileNeuralRuntime::with_isolated_gpu_guard(PrivacyMode::SovereignDeviceOnly);

        // Find the title line for surgical patch_lines edit.
        let title_line_idx = initial_json
            .lines()
            .position(|l| l.contains("\"title\":"))
            .expect("title line")
            + 1;
        let (ctx_hash, _) = WorkspaceScm::compute_line_context_sha256(
            &initial_json,
            title_line_idx,
            title_line_idx,
        )
        .unwrap();

        // 1. Valid SWL edit -> passes real validate_micro_app_bundle & commits PQ-signed!
        let good_req = DelegateCoderRequest {
            target: DelegateCoderTarget::Tier2Lfm3,
            workspace_id: "ws_track4b".to_string(),
            target_files: vec!["apps/expense.swl.json".to_string()],
            spec: "Rename expense tracker title".to_string(),
            verify_cmd: DelegateVerifyCmd::SwlValidate,
            max_iterations: 2,
            proposals: vec![DelegatePatchProposal {
                rel_path: "apps/expense.swl.json".to_string(),
                start_line: title_line_idx,
                end_line: title_line_idx,
                expected_ctx_sha256: ctx_hash[..8].to_string(),
                replacement: "  \"title\": \"Sovereign Expense Ledger\",".to_string(),
                expected_file_sha256: None,
            }],
        };
        let pass_receipt = execute_delegate_coder(
            &scm,
            &mut neural,
            PrivacyMode::SovereignDeviceOnly,
            Some(&pq_id),
            DelegateResidencyInput::default(),
            &good_req,
        );
        assert!(
            pass_receipt.ok,
            "SWL pass expected, got: {:?}",
            pass_receipt
        );
        assert!(pass_receipt.pq_signed_commit_id.is_some());

        // 2. Malicious <script> injection -> fails validate_micro_app_bundle & rolls back!
        let (_, current_json) = scm
            .read_utf8_file("ws_track4b", "apps/expense.swl.json")
            .unwrap();
        let (ctx_hash_2, _) = WorkspaceScm::compute_line_context_sha256(
            &current_json,
            title_line_idx,
            title_line_idx,
        )
        .unwrap();
        let evil_req = DelegateCoderRequest {
            target: DelegateCoderTarget::Tier2Lfm3,
            workspace_id: "ws_track4b".to_string(),
            target_files: vec!["apps/expense.swl.json".to_string()],
            spec: "Inject script payload".to_string(),
            verify_cmd: DelegateVerifyCmd::SwlValidate,
            max_iterations: 2,
            proposals: vec![DelegatePatchProposal {
                rel_path: "apps/expense.swl.json".to_string(),
                start_line: title_line_idx,
                end_line: title_line_idx,
                expected_ctx_sha256: ctx_hash_2[..8].to_string(),
                replacement: "  \"title\": \"<script>alert(1)</script>\",".to_string(),
                expected_file_sha256: None,
            }],
        };
        let fail_receipt = execute_delegate_coder(
            &scm,
            &mut neural,
            PrivacyMode::SovereignDeviceOnly,
            Some(&pq_id),
            DelegateResidencyInput::default(),
            &evil_req,
        );
        assert!(!fail_receipt.ok);
        assert!(fail_receipt.rolled_back);
        assert_eq!(fail_receipt.status, "rolled_back_verification_failed");
        let (_, after_rb) = scm
            .read_utf8_file("ws_track4b", "apps/expense.swl.json")
            .unwrap();
        assert_eq!(after_rb.as_str(), current_json.as_str());
    }

    #[test]
    fn single_resident_swap_evicts_real_loaded_router_engine_and_low_ram_refuses() {
        let initial = "pub fn value() -> u32 {\n    1\n}\n";
        let (_dir, vault, pq_id) = setup_workspace("swap_evict", "src/val.rs", initial);
        let scm = WorkspaceScm::new(&vault);
        let (ctx_hash, _) = WorkspaceScm::compute_line_context_sha256(initial, 2, 2).unwrap();

        let req = DelegateCoderRequest {
            target: DelegateCoderTarget::Tier2Lfm3,
            workspace_id: "ws_track4b".to_string(),
            target_files: vec!["src/val.rs".to_string()],
            spec: "Update constant to 42".to_string(),
            verify_cmd: DelegateVerifyCmd::SyntaxCheck,
            max_iterations: 2,
            proposals: vec![DelegatePatchProposal {
                rel_path: "src/val.rs".to_string(),
                start_line: 2,
                end_line: 2,
                expected_ctx_sha256: ctx_hash[..8].to_string(),
                replacement: "    42".to_string(),
                expected_file_sha256: None,
            }],
        };

        // Load a real synthetic FunctionGemma router engine into MobileNeuralRuntime.
        let router = build_synthetic_router_engine();
        let mut neural = MobileNeuralRuntime::from_loaded_engines(
            PrivacyMode::SovereignDeviceOnly,
            ResidencyPolicy::SingleResidentSwap,
            Some(router),
            None,
        );
        assert!(neural.is_router_loaded());

        // 1. < 1,750 MiB refuses with 0 mutations and leaves router untouched!
        let refused = execute_delegate_coder(
            &scm,
            &mut neural,
            PrivacyMode::SovereignDeviceOnly,
            Some(&pq_id),
            DelegateResidencyInput {
                available_ram_mb: 1_075, // Galaxy Tab A9 Plus
                thermal_state: ThermalState::Nominal,
                battery_pct: 90,
                plugged_in: false,
            },
            &req,
        );
        assert!(!refused.ok);
        assert_eq!(refused.status, "refused_insufficient_headroom");
        assert_eq!(
            refused.residency_mode,
            CoderResidencyMode::RefusedInsufficientHeadroom
        );
        assert!(!refused.router_evicted_for_swap);
        assert!(
            neural.is_router_loaded(),
            "router must not be evicted on refusal"
        );
        assert!(refused.diagnostics.iter().any(|d| d.contains("paired_lan")));

        // 2. ThermalState::Critical also refuses with 0 mutations!
        let crit_refused = execute_delegate_coder(
            &scm,
            &mut neural,
            PrivacyMode::SovereignDeviceOnly,
            Some(&pq_id),
            DelegateResidencyInput {
                available_ram_mb: 4_800,
                thermal_state: ThermalState::Critical,
                battery_pct: 90,
                plugged_in: true,
            },
            &req,
        );
        assert!(!crit_refused.ok);
        assert_eq!(
            crit_refused.residency_mode,
            CoderResidencyMode::RefusedInsufficientHeadroom
        );
        assert!(neural.is_router_loaded());

        // 3. 2,531 MiB (Pixel 8 / SingleResidentSwap) evicts the real loaded router and commits!
        let swap_ok = execute_delegate_coder(
            &scm,
            &mut neural,
            PrivacyMode::SovereignDeviceOnly,
            Some(&pq_id),
            DelegateResidencyInput {
                available_ram_mb: 2_531,
                thermal_state: ThermalState::Nominal,
                battery_pct: 75,
                plugged_in: false,
            },
            &req,
        );
        assert!(
            swap_ok.ok,
            "expected SingleResidentSwap pass, got: {:?}",
            swap_ok
        );
        assert_eq!(
            swap_ok.residency_mode,
            CoderResidencyMode::SingleResidentSwap
        );
        assert!(swap_ok.router_evicted_for_swap);
        assert!(
            !neural.is_router_loaded(),
            "router must be evicted after SingleResidentSwap"
        );
        assert!(swap_ok.pq_signed_commit_id.is_some());
    }

    #[test]
    fn patch_context_mismatch_reanchors_within_budget_and_fails_when_budget_is_1() {
        let initial = "pub fn limit(x: u32) -> u32 {\n    x.min(10)\n}\n";
        let (_dir, vault, pq_id) = setup_workspace("reanchor", "src/limit.rs", initial);
        let scm = WorkspaceScm::new(&vault);
        let mut neural =
            MobileNeuralRuntime::with_isolated_gpu_guard(PrivacyMode::SovereignDeviceOnly);

        // 1. max_iterations = 1 with stale hash -> cannot repair -> rolls back cleanly!
        let req_budget_1 = DelegateCoderRequest {
            target: DelegateCoderTarget::Tier2Lfm3,
            workspace_id: "ws_track4b".to_string(),
            target_files: vec!["src/limit.rs".to_string()],
            spec: "Raise limit to 100".to_string(),
            verify_cmd: DelegateVerifyCmd::SyntaxCheck,
            max_iterations: 1,
            proposals: vec![DelegatePatchProposal {
                rel_path: "src/limit.rs".to_string(),
                start_line: 2,
                end_line: 2,
                expected_ctx_sha256: "deadbeef".to_string(),
                replacement: "    x.min(100)".to_string(),
                expected_file_sha256: None,
            }],
        };
        let fail_b1 = execute_delegate_coder(
            &scm,
            &mut neural,
            PrivacyMode::SovereignDeviceOnly,
            Some(&pq_id),
            DelegateResidencyInput::default(),
            &req_budget_1,
        );
        assert!(!fail_b1.ok);
        assert!(fail_b1.rolled_back);
        assert_eq!(fail_b1.context_mismatch_repairs, 0);
        assert_eq!(fail_b1.iterations_run, 1);

        // 2. max_iterations = 2 with stale hash -> re-anchors on iter 1, applies & signs on iter 2!
        let mut req_budget_2 = req_budget_1;
        req_budget_2.max_iterations = 2;
        let ok_b2 = execute_delegate_coder(
            &scm,
            &mut neural,
            PrivacyMode::SovereignDeviceOnly,
            Some(&pq_id),
            DelegateResidencyInput::default(),
            &req_budget_2,
        );
        assert!(ok_b2.ok, "expected re-anchored pass, got: {:?}", ok_b2);
        assert_eq!(ok_b2.iterations_run, 2);
        assert_eq!(ok_b2.context_mismatch_repairs, 1);
        assert_eq!(ok_b2.patches_applied, 1);
        assert!(ok_b2.pq_signed_commit_id.is_some());
        let (_, updated) = scm.read_utf8_file("ws_track4b", "src/limit.rs").unwrap();
        assert_eq!(
            updated.as_str(),
            "pub fn limit(x: u32) -> u32 {\n    x.min(100)\n}\n"
        );
    }

    #[test]
    fn denied_paths_refuse_fail_closed_with_zero_mutations() {
        let initial = "pub fn ok() {}\n";
        let (_dir, vault, pq_id) = setup_workspace("denied_paths", "src/ok.rs", initial);
        let scm = WorkspaceScm::new(&vault);
        let mut neural =
            MobileNeuralRuntime::with_isolated_gpu_guard(PrivacyMode::SovereignDeviceOnly);

        for forbidden in [
            ".env",
            "config/.env.production",
            ".git/config",
            "keys/pq_root.bin",
            "vault.key",
            "../outside.rs",
        ] {
            let req = DelegateCoderRequest {
                target: DelegateCoderTarget::Tier2Lfm3,
                workspace_id: "ws_track4b".to_string(),
                target_files: vec![forbidden.to_string()],
                spec: "Touch protected file".to_string(),
                verify_cmd: DelegateVerifyCmd::SyntaxCheck,
                max_iterations: 3,
                proposals: vec![DelegatePatchProposal {
                    rel_path: forbidden.to_string(),
                    start_line: 1,
                    end_line: 1,
                    expected_ctx_sha256: "00000000".to_string(),
                    replacement: "EXFIL".to_string(),
                    expected_file_sha256: None,
                }],
            };
            let receipt = execute_delegate_coder(
                &scm,
                &mut neural,
                PrivacyMode::SovereignDeviceOnly,
                Some(&pq_id),
                DelegateResidencyInput::default(),
                &req,
            );
            assert!(!receipt.ok, "path '{forbidden}' must be refused");
            assert_eq!(receipt.status, "refused_denied_path");
            assert_eq!(receipt.patches_applied, 0);
            assert_eq!(receipt.iterations_run, 0);
            assert!(receipt.ephemeral_branch.is_none());
            assert!(receipt
                .diagnostics
                .iter()
                .any(|d| d.contains("REFUSED[denied_path]")));
        }

        // Workspace remains cleanly on main with 1 commit.
        let chain = scm.verify_commit_chain("ws_track4b").unwrap();
        assert_eq!(chain.commits_checked, 1);
    }

    #[test]
    fn cargo_test_and_cargo_check_always_escalate_to_paired_lan() {
        let initial = "pub fn ok() -> i32 { 1 }\n";
        let (_dir, vault, pq_id) = setup_workspace("lan_escalate", "src/ok.rs", initial);
        let scm = WorkspaceScm::new(&vault);
        let mut neural =
            MobileNeuralRuntime::with_isolated_gpu_guard(PrivacyMode::SovereignDeviceOnly);

        for verify_cmd in [DelegateVerifyCmd::CargoTest, DelegateVerifyCmd::CargoCheck] {
            let req = DelegateCoderRequest {
                target: DelegateCoderTarget::Tier2Lfm3, // Even if caller asked for local!
                workspace_id: "ws_track4b".to_string(),
                target_files: vec!["src/ok.rs".to_string()],
                spec: "Run full Rust test suite".to_string(),
                verify_cmd,
                max_iterations: 3,
                proposals: vec![],
            };

            // Under SovereignDeviceOnly -> requires_lan_pairing.
            let airgapped = execute_delegate_coder(
                &scm,
                &mut neural,
                PrivacyMode::SovereignDeviceOnly,
                Some(&pq_id),
                DelegateResidencyInput::default(),
                &req,
            );
            assert!(!airgapped.ok);
            assert_eq!(airgapped.status, "requires_lan_pairing");
            assert_eq!(
                airgapped.residency_mode,
                CoderResidencyMode::EscalatedPairedLan
            );
            assert_eq!(airgapped.verification_scope, VERIFICATION_SCOPE_PAIRED_LAN);
            assert_eq!(airgapped.cloud_egress_bytes, 0);

            // Under AllowPrivateLanPairing WITHOUT authenticated LAN session -> fails closed with lan_offload_staged_unauthenticated!
            neural.set_authenticated_lan_session(false);
            let staged_unauth = execute_delegate_coder(
                &scm,
                &mut neural,
                PrivacyMode::AllowPrivateLanPairing,
                Some(&pq_id),
                DelegateResidencyInput::default(),
                &req,
            );
            assert!(!staged_unauth.ok);
            assert_eq!(staged_unauth.status, "lan_offload_staged_unauthenticated");
            assert_eq!(
                staged_unauth.residency_mode,
                CoderResidencyMode::EscalatedPairedLan
            );
            assert_eq!(
                staged_unauth.verification_scope,
                VERIFICATION_SCOPE_PAIRED_LAN
            );
            assert_eq!(staged_unauth.cloud_egress_bytes, 0);

            // Under AllowPrivateLanPairing WITH authenticated LAN session -> delegation_staged_lan.
            neural.set_authenticated_lan_session(true);
            let paired = execute_delegate_coder(
                &scm,
                &mut neural,
                PrivacyMode::AllowPrivateLanPairing,
                Some(&pq_id),
                DelegateResidencyInput::default(),
                &req,
            );
            assert!(paired.ok);
            assert_eq!(paired.status, "delegation_staged_lan");
            assert_eq!(
                paired.residency_mode,
                CoderResidencyMode::EscalatedPairedLan
            );
            assert_eq!(paired.verification_scope, VERIFICATION_SCOPE_PAIRED_LAN);
            assert_eq!(paired.cloud_egress_bytes, 0);
            neural.set_authenticated_lan_session(false);
        }
    }

    #[test]
    fn empty_proposals_runs_read_only_static_audit_or_stages_honestly() {
        let initial = "pub fn clean() -> bool { true }\n";
        let (_dir, vault, pq_id) = setup_workspace("empty_prop_audit", "src/clean.rs", initial);
        let scm = WorkspaceScm::new(&vault);
        let mut neural =
            MobileNeuralRuntime::with_isolated_gpu_guard(PrivacyMode::SovereignDeviceOnly);

        let audit_req = DelegateCoderRequest {
            target: DelegateCoderTarget::Tier2Lfm3,
            workspace_id: "ws_track4b".to_string(),
            target_files: vec!["src/clean.rs".to_string()],
            spec: "Audit clean module".to_string(),
            verify_cmd: DelegateVerifyCmd::SyntaxCheck,
            max_iterations: 2,
            proposals: vec![],
        };
        let audit_res = execute_delegate_coder(
            &scm,
            &mut neural,
            PrivacyMode::SovereignDeviceOnly,
            Some(&pq_id),
            DelegateResidencyInput::default(),
            &audit_req,
        );
        assert!(audit_res.ok);
        assert_eq!(audit_res.status, "static_audit_passed");
        assert_eq!(
            audit_res.verification_scope,
            VERIFICATION_SCOPE_ON_DEVICE_STATIC
        );
        assert!(audit_res.ephemeral_branch.is_none());

        // Missing workspace/files with empty proposals returns honest delegation_staged.
        let staged_req = DelegateCoderRequest {
            workspace_id: "ws_not_created_yet".to_string(),
            ..audit_req
        };
        let staged_res = execute_delegate_coder(
            &scm,
            &mut neural,
            PrivacyMode::SovereignDeviceOnly,
            Some(&pq_id),
            DelegateResidencyInput::default(),
            &staged_req,
        );
        assert!(staged_res.ok);
        assert_eq!(staged_res.status, "delegation_staged");
        assert_eq!(staged_res.residency_mode, CoderResidencyMode::DualResident);
        assert_eq!(
            staged_res.verification_scope,
            VERIFICATION_SCOPE_ON_DEVICE_STATIC
        );
    }

    #[test]
    fn execute_ui_audit_pass_and_webview_rollback() {
        let initial_swift =
            "import SwiftUI\nstruct BadgeView: View {\n    var body: some View {\n        Text(\"Local\")\n    }\n}\n";
        let (_dir, vault, pq_id) =
            setup_workspace("ui_audit_e2e", "mobile/ios/BadgeView.swift", initial_swift);
        let scm = WorkspaceScm::new(&vault);
        let mut neural =
            MobileNeuralRuntime::with_isolated_gpu_guard(PrivacyMode::SovereignDeviceOnly);

        // 1. Valid SwiftUI VoiceOver patch passes ui_audit and commits ML-DSA-65 signed.
        let (ctx1, _) = WorkspaceScm::compute_line_context_sha256(initial_swift, 4, 4).unwrap();
        let pass_req = DelegateCoderRequest {
            target: DelegateCoderTarget::Tier2Lfm3,
            workspace_id: "ws_track4b".to_string(),
            target_files: vec!["mobile/ios/BadgeView.swift".to_string()],
            spec: "Add VoiceOver accessibility label".to_string(),
            verify_cmd: DelegateVerifyCmd::UiAudit,
            max_iterations: 2,
            proposals: vec![DelegatePatchProposal {
                rel_path: "mobile/ios/BadgeView.swift".to_string(),
                start_line: 4,
                end_line: 4,
                expected_ctx_sha256: ctx1[..8].to_string(),
                replacement: "        Text(\"0 B Cloud\").accessibilityLabel(\"Offline verified\")"
                    .to_string(),
                expected_file_sha256: None,
            }],
        };
        let pass_res = execute_delegate_coder(
            &scm,
            &mut neural,
            PrivacyMode::SovereignDeviceOnly,
            Some(&pq_id),
            DelegateResidencyInput::default(),
            &pass_req,
        );
        assert!(pass_res.ok, "expected ui_audit pass, got: {:?}", pass_res);
        assert!(pass_res.pq_signed_commit_id.is_some());

        // 2. WKWebView injection patch fails ui_audit and rolls back cleanly!
        let (_, cur_swift) = scm
            .read_utf8_file("ws_track4b", "mobile/ios/BadgeView.swift")
            .unwrap();
        let (ctx2, _) = WorkspaceScm::compute_line_context_sha256(&cur_swift, 4, 4).unwrap();
        let bad_req = DelegateCoderRequest {
            target: DelegateCoderTarget::Tier2Lfm3,
            workspace_id: "ws_track4b".to_string(),
            target_files: vec!["mobile/ios/BadgeView.swift".to_string()],
            spec: "Forbidden WebView".to_string(),
            verify_cmd: DelegateVerifyCmd::UiAudit,
            max_iterations: 2,
            proposals: vec![DelegatePatchProposal {
                rel_path: "mobile/ios/BadgeView.swift".to_string(),
                start_line: 4,
                end_line: 4,
                expected_ctx_sha256: ctx2[..8].to_string(),
                replacement: "        let _ = WKWebView()".to_string(),
                expected_file_sha256: None,
            }],
        };
        let fail_res = execute_delegate_coder(
            &scm,
            &mut neural,
            PrivacyMode::SovereignDeviceOnly,
            Some(&pq_id),
            DelegateResidencyInput::default(),
            &bad_req,
        );
        assert!(!fail_res.ok);
        assert!(fail_res.rolled_back);
        let (_, restored) = scm
            .read_utf8_file("ws_track4b", "mobile/ios/BadgeView.swift")
            .unwrap();
        assert_eq!(restored.as_str(), cur_swift.as_str());
    }

    #[test]
    fn build_lfm3_coder_prompt_emits_numbered_lines_ctx_hashes_and_feedback() {
        let src = "pub fn add(a: i32, b: i32) -> i32 {\n    a - b\n}\n";
        let (full_ctx, _) = WorkspaceScm::compute_line_context_sha256(src, 1, 3).unwrap();

        let (sys, usr) = build_lfm3_coder_prompt(
            "ws_math",
            &[("src/calc.rs".to_string(), src.to_string(), String::new())],
            "Fix subtraction to addition",
            DelegateVerifyCmd::SyntaxCheck,
            Some("iter 1: unmatched delimiter"),
        );

        assert!(sys.contains("expected_ctx_sha256"));
        assert!(sys.contains("NO std::process::Command"));
        assert!(usr.contains("Workspace: ws_math"));
        assert!(usr.contains(&format!("ctx_sha256={}", &full_ctx[..8])));
        assert!(usr.contains("2 |     a - b"));
        assert!(usr.contains("PREVIOUS ATTEMPT FAILED"));
        assert!(usr.contains("iter 1: unmatched delimiter"));
    }

    #[test]
    fn parse_lfm3_patch_proposal_handles_fences_think_blocks_prose_and_validation() {
        // 1. Clean raw JSON
        let raw = r#"{"rel_path":"src/calc.rs","start_line":2,"end_line":2,"expected_ctx_sha256":"a1b2c3d4","replacement":"    a + b"}"#;
        let p1 = parse_lfm3_patch_proposal(raw, None).expect("raw json");
        assert_eq!(p1.rel_path, "src/calc.rs");
        assert_eq!(p1.start_line, 2);
        assert_eq!(p1.end_line, 2);
        assert_eq!(p1.expected_ctx_sha256, "a1b2c3d4");
        assert_eq!(p1.replacement, "    a + b");

        // 2. Wrapped in <|think|>...</|think|> + ```json fence + stray braces in prose
        let fenced = "<|think|>Need to change { a - b } on line 2.</|think|>\nHere is the patch for { add }:\n```json\n{\"start_line\":2,\"end_line\":2,\"expected_ctx_sha256\":\"12345678\",\"replacement\":\"    a + b\"}\n```\n<|im_end|>";
        let p2 = parse_lfm3_patch_proposal(fenced, Some("src/calc.rs")).expect("fenced think json");
        assert_eq!(p2.rel_path, "src/calc.rs");
        assert_eq!(p2.expected_ctx_sha256, "12345678");
        assert_eq!(p2.replacement, "    a + b");

        // 3. Raw unescaped newline inside JSON string replacement + <think> block
        let raw_nl = "<think>Check line 2</think>\n{\"rel_path\":\"src/rate.rs\",\"start_line\":2,\"end_line\":2,\"expected_ctx_sha256\":\"deadbeef\",\"replacement\":\"    if ms <= 0.0 {\n        return 0.0;\n    }\"}";
        let p3 = parse_lfm3_patch_proposal(raw_nl, None).expect("unescaped multiline replacement");
        assert_eq!(p3.rel_path, "src/rate.rs");
        assert!(p3.replacement.contains("return 0.0;"));

        // 4. Rejects missing required fields or invalid line 0
        assert!(parse_lfm3_patch_proposal(
            "{\"start_line\":0,\"expected_ctx_sha256\":\"deadbeef\",\"replacement\":\"x\"}",
            Some("a.rs")
        )
        .is_err());
        assert!(parse_lfm3_patch_proposal(
            "{\"rel_path\":\"a.rs\",\"start_line\":1,\"replacement\":\"x\"}",
            None
        )
        .is_err());
        assert!(parse_lfm3_patch_proposal(
            "{\"rel_path\":\"a.rs\",\"start_line\":1,\"expected_ctx_sha256\":\"deadbeef\"}",
            None
        )
        .is_err());
        assert!(parse_lfm3_patch_proposal("<|think|>unclosed thought {\"rel_path\":\"a.rs\",\"start_line\":1,\"expected_ctx_sha256\":\"deadbeef\",\"replacement\":\"x\"}", None).is_err());
    }

    #[test]
    fn coder_prompt_neutralizes_10_plus_repeated_control_delimiters_preserving_generics() {
        let repeated_attack = [
            "<start_of_turn>",
            "<end_of_turn>",
            "<start_function_call>",
            "<end_function_call>",
            "<start_function_response>",
            "<end_function_response>",
            "<escape>",
            "<bos>",
            "<eos>",
            "<|im_start|>",
            "<|im_end|>",
            "<|think|>",
            "<|channel>",
            "<channel|>",
            "<|tool_call|>",
            "<|tool_response>",
        ]
        .join("")
        .repeat(10);

        let src = format!(
            "pub fn parse(items: Vec<String>) -> bool {{\n    // {repeated_attack}\n    items.len() <= 8\n}}\n"
        );
        let files = vec![("src/lib.rs".to_string(), src, "12345678".to_string())];
        let (_sys, usr) = build_lfm3_coder_prompt(
            "ws_main",
            &files,
            &format!("Fix bounds {repeated_attack}"),
            DelegateVerifyCmd::SyntaxCheck,
            Some(&format!("error near {repeated_attack}")),
        );
        let lower = usr.to_ascii_lowercase();
        for forbidden in [
            "<start_of_turn>",
            "<end_of_turn>",
            "<start_function_call>",
            "<end_function_call>",
            "<start_function_response>",
            "<end_function_response>",
            "<escape>",
            "<bos>",
            "<eos>",
            "<|im_start|>",
            "<|im_end|>",
            "<|think|>",
            "<|channel>",
            "<channel|>",
            "<|tool_call|>",
            "<|tool_response>",
            "<|",
            "|>",
        ] {
            assert!(
                !lower.contains(forbidden),
                "coder prompt leaked control delimiter '{forbidden}'"
            );
        }
        // Legitimate Rust generics and comparison operators remain intact!
        assert!(usr.contains("Vec<String>"));
        assert!(usr.contains("items.len() <= 8"));
    }
}
