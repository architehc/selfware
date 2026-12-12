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

use std::collections::BTreeSet;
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
#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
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

/// Execute a bounded (`1..=3` iteration) on-device `delegate_coder` session against
/// [`WorkspaceScm`] with residency gating, `DENIED_PATHS` enforcement, `PatchContextMismatch`
/// re-anchoring, static verification, FIPS 204 `ML-DSA-65` signing, and atomic rollback.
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
                    cloud_egress_bytes: 0,
                };
            }
        }
    }

    // 2. Escalate CargoTest / CargoCheck (and explicit PairedLan target) honestly to paired_lan.
    if is_lan_request {
        let lan_allowed = privacy_mode == PrivacyMode::AllowPrivateLanPairing;
        let (ok, status, msg) = if lan_allowed {
            (
                true,
                "delegation_staged_lan".to_string(),
                format!(
                    "Escalated verify_cmd='{}' to target='paired_lan' ({VERIFICATION_SCOPE_PAIRED_LAN}); 0 local mutations applied",
                    request.verify_cmd.as_str()
                ),
            )
        } else {
            (
                false,
                "requires_lan_pairing".to_string(),
                format!(
                    "verify_cmd='{}' / target='paired_lan' requires AllowPrivateLanPairing (mobile OS sandboxes forbid local rustc/cargo); 0 local mutations applied",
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
            cloud_egress_bytes: 0,
        };
    }

    let (residency_mode, router_evicted_for_swap) = match residency_decision.tier {
        Track4bResidencyTier::DualResident => (CoderResidencyMode::DualResident, false),
        Track4bResidencyTier::SingleResidentSwap => {
            let evicted = neural.evict_router_for_coder_swap();
            (CoderResidencyMode::SingleResidentSwap, evicted)
        }
        Track4bResidencyTier::RouterOnly => unreachable!("handled by !allow_local_coder above"),
    };

    // 4. Backward-compatible read-only audit / staging when `proposals` is empty.
    if working_proposals.is_empty() {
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

            // Under AllowPrivateLanPairing -> delegation_staged_lan.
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
}
