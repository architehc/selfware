//! P0.1 — Deterministic Backend Parity Matrix & Runtime Output Validity Fence.
//!
//! Cryptographically binds every runtime inference lane across:
//! 1. [`BackendParityLane::SelfwareCpu`] (`EngineKind::InProcessRust` CPU SIMD)
//! 2. [`BackendParityLane::SelfwareCuda`] (`EngineKind::InProcessRust` NVIDIA CUDA)
//! 3. [`BackendParityLane::SelfwareVulkan`] (`EngineKind::InProcessRust` Vulkan 1.1+ SPIR-V)
//! 4. [`BackendParityLane::UpstreamCpuOrCuda`] (`llama-server` `b12859+`)
//! 5. [`BackendParityLane::PrismRuntime`] (`PrismML-Eng/llama.cpp` for `PTQ1_0` `Ternary-Bonsai-2.5-27B`)
//!
//! Enforces `AGENTS.md` Rule 3 (Honest Status over Optimistic Success):
//! - Physical hardware verification status explicitly distinguishes
//!   [`HardwareVerificationStatus::MeasuredOnHost`] from
//!   [`HardwareVerificationStatus::UnprobedOnCurrentHost`] so physical GPU
//!   (e.g., Windows/Linux RTX 5090) status is never fabricated on macOS/CPU CI
//!   or under `SELFWARE_SIMULATE_HARDWARE_JSON`.
//! - [`validate_generation_output`] classifies zero-token / empty completions,
//!   malformed tool calls (or `"HTTP 422"` echoed as content), leaked reasoning
//!   markup (`<think>`, `</think>`, `<|thought|>`, `<|content_thought|>`,
//!   `<|channel>thought`), and corrupted token output (`\u{FFFD}`, NUL/control
//!   bytes, `"单纯"`, or degenerate repetition collapse) as typed
//!   [`GenerationValidityError`] runtime failures even when HTTP status is `200 OK`
//!   or subprocess exit code is `0`.

use std::fmt;
use std::io::Read;
use std::path::Path;

use anyhow::{bail, ensure, Result};
use serde::{Deserialize, Serialize};
use sha2::{Digest, Sha256};

use super::compute_backend::{
    probe_all_compute_backends, BackendAvailability, ComputeBackendKind, ComputeBackendReport,
    ComputeDevicePreference,
};
use super::gpu_vulkan::verify_canonical_cpu_vulkan_smoke_vector;
use super::hardware_probe::{try_probe_hardware, AcceleratorBackend, HardwareProfile};
use super::runtime_catalog::{RuntimeFamily, RUNTIME_PACKS};
use super::EngineKind;

/// Canonical Windows 0.9.24 CUDA decode-corruption CJK token marker observed
/// when Stream-0 / PTX decode buffers desynchronized.
pub const KNOWN_CUDA_DECODE_CORRUPTION_MARKER: &str = "单纯";

/// Canonical prompt used for deterministic host parity receipts when no custom
/// prompt is supplied.
pub const DEFAULT_PARITY_SMOKE_PROMPT: &str = "Reply with only the integer 17 * 23.";

/// Honest marker recorded on in-process kernel-only (`Q8_0`/`Q4_0`/SPIR-V/PTX) smoke
/// vector samples when `gguf_path.is_none()` (never synthesizing `"391"` or `HTTP 200`
/// as if a full GGUF HTTP chat completion had executed).
pub const CANONICAL_KERNEL_SMOKE_MARKER: &str = "SELFWARE_SMOKE_OK";

/// Canonical JSON tool schema bound in the default parity matrix probe.
pub const DEFAULT_PARITY_TOOL_SCHEMA_JSON: &str = r#"[{"type":"function","function":{"name":"file_read","description":"Read UTF-8 contents of a workspace file.","parameters":{"type":"object","properties":{"path":{"type":"string"}},"required":["path"]}}}]"#;

/// Canonical tokenizer + chat-template revision descriptor for default parity binding.
pub const DEFAULT_TOKENIZER_TEMPLATE_SPEC: &str =
    "selfware-v0.9.26-chatml-functiongemma-inkling2-separated-reasoning-v1";

/// Compute lowercase 64-character hex SHA-256 over `bytes`.
pub fn sha256_hex(bytes: &[u8]) -> String {
    let digest = Sha256::digest(bytes);
    let mut out = String::with_capacity(64);
    for b in digest {
        use std::fmt::Write as _;
        let _ = write!(&mut out, "{b:02x}");
    }
    out
}

/// Compute lowercase 64-character hex SHA-256 of a file on disk in streaming 64 KiB chunks.
pub fn sha256_file_hex(path: &Path) -> Result<String> {
    let mut file = std::fs::File::open(path)?;
    let mut hasher = Sha256::new();
    let mut buf = [0u8; 64 * 1024];
    loop {
        let n = file.read(&mut buf)?;
        if n == 0 {
            break;
        }
        hasher.update(&buf[..n]);
    }
    let digest = hasher.finalize();
    let mut out = String::with_capacity(64);
    for b in digest {
        use std::fmt::Write as _;
        let _ = write!(&mut out, "{b:02x}");
    }
    Ok(out)
}

/// Returns `true` iff `s` is a canonical 64-character lowercase/uppercase ASCII hex SHA-256 digest.
pub fn is_valid_sha256_hex(s: &str) -> bool {
    s.len() == 64 && s.bytes().all(|b| b.is_ascii_hexdigit())
}

/// The 5 deterministic runtime inference lanes tracked by Selfware's backend parity matrix.
#[derive(Debug, Clone, Copy, PartialEq, Eq, Hash, Serialize, Deserialize)]
#[serde(rename_all = "kebab-case")]
pub enum BackendParityLane {
    /// Pure-Rust in-process CPU SIMD execution (`Scalar`, `NEON`/`sdot`/`i8mm`/`SME2`, `AVX2`, `AVX-512VNNI`).
    SelfwareCpu,
    /// Pure-Rust in-process NVIDIA CUDA driver + PTX/NVRTC execution (`gpu_cuda`).
    SelfwareCuda,
    /// Pure-Rust in-process Vulkan 1.1+ SPIR-V 1.3 compute execution (`gpu_vulkan`).
    SelfwareVulkan,
    /// Pinned upstream `ggml-org/llama.cpp` `llama-server` (`b12859+`) on CPU or CUDA.
    UpstreamCpuOrCuda,
    /// Pinned `PrismML-Eng/llama.cpp` runtime (`prism-b12232-f702476`) for `PTQ1_0` `Ternary-Bonsai-2.5-27B`.
    PrismRuntime,
}

impl BackendParityLane {
    /// Ordered 5-lane parity matrix roster.
    pub const ALL: [Self; 5] = [
        Self::SelfwareCpu,
        Self::SelfwareCuda,
        Self::SelfwareVulkan,
        Self::UpstreamCpuOrCuda,
        Self::PrismRuntime,
    ];

    /// Canonical kebab-case lane identifier.
    pub const fn as_str(self) -> &'static str {
        match self {
            Self::SelfwareCpu => "selfware-cpu",
            Self::SelfwareCuda => "selfware-cuda",
            Self::SelfwareVulkan => "selfware-vulkan",
            Self::UpstreamCpuOrCuda => "upstream-cpu-or-cuda",
            Self::PrismRuntime => "prism-runtime",
        }
    }

    /// Human-readable lane label for CLI tables.
    pub const fn display_label(self) -> &'static str {
        match self {
            Self::SelfwareCpu => "Selfware Native CPU SIMD",
            Self::SelfwareCuda => "Selfware Native CUDA",
            Self::SelfwareVulkan => "Selfware Native Vulkan",
            Self::UpstreamCpuOrCuda => "Upstream llama-server (CPU/CUDA)",
            Self::PrismRuntime => "PrismML Runtime (PTQ1_0 Bonsai-27B)",
        }
    }

    /// Underlying [`EngineKind`] associated with this lane.
    pub const fn engine_kind(self) -> EngineKind {
        match self {
            Self::SelfwareCpu | Self::SelfwareCuda | Self::SelfwareVulkan => {
                EngineKind::InProcessRust
            }
            Self::UpstreamCpuOrCuda => EngineKind::ManagedLlamaUpstream,
            Self::PrismRuntime => EngineKind::ManagedLlamaPrism,
        }
    }
}

impl fmt::Display for BackendParityLane {
    fn fmt(&self, f: &mut fmt::Formatter<'_>) -> fmt::Result {
        f.write_str(self.as_str())
    }
}

/// KV prefix-cache residency state bound into a [`BackendParityReceipt`].
#[derive(Debug, Clone, Copy, PartialEq, Eq, Hash, Serialize, Deserialize)]
#[serde(tag = "mode", content = "reused_tokens", rename_all = "snake_case")]
pub enum PrefixCacheState {
    /// Cold / stateless KV state with zero retained prefix tokens.
    StatelessCold,
    /// Warm KV prefix cache reusing an exact count of prefilled leading tokens.
    WarmReusedTokens(usize),
}

/// Exact decoding hyperparameters bound into every [`BackendParityReceipt`].
#[derive(Debug, Clone, Copy, PartialEq, Serialize, Deserialize)]
pub struct ParityDecodingParams {
    /// Sampling temperature (`0.0` for deterministic greedy decoding).
    pub temperature: f32,
    /// Nucleus sampling `top_p` threshold in `(0.0, 1.0]`.
    pub top_p: f32,
    /// Minimum relative probability `min_p` threshold in `[0.0, 1.0]`.
    pub min_p: f32,
    /// Maximum completion tokens permitted for this generation.
    pub max_tokens: usize,
    /// Deterministic PRNG seed.
    pub seed: u64,
}

impl Default for ParityDecodingParams {
    fn default() -> Self {
        Self {
            temperature: 0.0,
            top_p: 1.0,
            min_p: 0.0,
            max_tokens: 64,
            seed: 42,
        }
    }
}

impl ParityDecodingParams {
    /// Validate that all decoding parameters are finite and within legal bounds.
    pub fn validate(&self) -> Result<()> {
        ensure!(
            self.temperature.is_finite() && self.temperature >= 0.0,
            "decoding_params.temperature must be finite and >= 0.0 (got {})",
            self.temperature
        );
        ensure!(
            self.top_p.is_finite() && self.top_p > 0.0 && self.top_p <= 1.0,
            "decoding_params.top_p must be in (0.0, 1.0] (got {})",
            self.top_p
        );
        ensure!(
            self.min_p.is_finite() && self.min_p >= 0.0 && self.min_p <= 1.0,
            "decoding_params.min_p must be in [0.0, 1.0] (got {})",
            self.min_p
        );
        ensure!(
            self.max_tokens > 0,
            "decoding_params.max_tokens must be > 0"
        );
        Ok(())
    }
}

/// Honest host hardware verification provenance (`AGENTS.md` Rule 3).
#[derive(Debug, Clone, Copy, PartialEq, Eq, Hash, Serialize, Deserialize)]
#[serde(rename_all = "snake_case")]
pub enum HardwareVerificationStatus {
    /// Physically probed and measured in-process on the current running host.
    MeasuredOnHost,
    /// Not physically probed on the current host (e.g. CUDA on macOS/Linux CPU CI,
    /// simulated hardware JSON, or external binary not installed locally). Physical
    /// GPU verification (such as RTX 5090 parity) is never fabricated from source checks.
    UnprobedOnCurrentHost,
}

impl HardwareVerificationStatus {
    /// Canonical snake_case status label.
    pub const fn as_str(self) -> &'static str {
        match self {
            Self::MeasuredOnHost => "measured_on_host",
            Self::UnprobedOnCurrentHost => "unprobed_on_current_host",
        }
    }
}

impl fmt::Display for HardwareVerificationStatus {
    fn fmt(&self, f: &mut fmt::Formatter<'_>) -> fmt::Result {
        f.write_str(self.as_str())
    }
}

/// Typed prompt UTF-8 / mojibake validation failure raised when binding a prompt
/// into a [`BackendParityReceipt`].
#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
#[serde(tag = "kind", rename_all = "snake_case")]
pub enum PromptEncodingError {
    /// Prompt byte slice was empty.
    EmptyPrompt,
    /// Raw prompt bytes were not valid UTF-8.
    InvalidUtf8 { valid_up_to: usize, detail: String },
    /// Prompt contained UTF-8 replacement character `\u{FFFD}` or disallowed control bytes.
    ReplacementOrControlChar { detail: String },
    /// Prompt contained classic UTF-8 -> Latin-1 / Windows-1252 double-encoded mojibake
    /// (such as `"Ã©"`, `"â€”"`, `"â€œ"`, `"Ã¢â‚¬"`, `"ï»¿"`).
    Utf8MojibakeDetected { pattern: String, detail: String },
}

impl fmt::Display for PromptEncodingError {
    fn fmt(&self, f: &mut fmt::Formatter<'_>) -> fmt::Result {
        match self {
            Self::EmptyPrompt => f.write_str("prompt UTF-8 byte payload must not be empty"),
            Self::InvalidUtf8 {
                valid_up_to,
                detail,
            } => write!(f, "invalid UTF-8 in prompt at byte {valid_up_to}: {detail}"),
            Self::ReplacementOrControlChar { detail } => {
                write!(
                    f,
                    "prompt contains corrupted character/control byte: {detail}"
                )
            }
            Self::Utf8MojibakeDetected { pattern, detail } => {
                write!(
                    f,
                    "prompt contains UTF-8 mojibake sequence `{pattern}`: {detail}"
                )
            }
        }
    }
}

impl std::error::Error for PromptEncodingError {}

/// Known Latin-1 / Windows-1252 double-encoded UTF-8 mojibake sequences observed
/// when UTF-8 prompts pass through misconfigured console/PowerShell codepages.
const KNOWN_UTF8_MOJIBAKE_PATTERNS: &[&str] = &[
    "Ã©",
    "Ã¨",
    "Ãª",
    "Ã«",
    "Ã¡",
    "Ã¢",
    "Ã¤",
    "Ã¶",
    "Ã¼",
    "Ã±",
    "Ã§",
    "Ã‰",
    "Ã€",
    "Ã¢â‚¬",
    "â€”",
    "â€“",
    "â€™",
    "â€˜",
    "â€œ",
    "â€\u{9d}",
    "â€¦",
    "â€¢",
    "ï»¿",
    "Â\u{a0}",
];

/// Validate raw prompt bytes for strict UTF-8 validity and absence of replacement
/// characters, NUL/C0/C1 control corruption, or CP1252/Latin-1 UTF-8 mojibake,
/// returning `(prompt_utf8_sha256, prompt_utf8_byte_len)`.
pub fn bind_prompt_utf8_bytes(
    raw_bytes: &[u8],
) -> std::result::Result<(String, usize), PromptEncodingError> {
    if raw_bytes.is_empty() {
        return Err(PromptEncodingError::EmptyPrompt);
    }
    let text = std::str::from_utf8(raw_bytes).map_err(|err| PromptEncodingError::InvalidUtf8 {
        valid_up_to: err.valid_up_to(),
        detail: err.to_string(),
    })?;
    bind_prompt_utf8(text)
}

/// Validate a UTF-8 prompt `&str` against `\u{FFFD}`, NUL/C0/C1 control corruption,
/// and CP1252/Latin-1 UTF-8 mojibake, returning `(prompt_utf8_sha256, exact_utf8_byte_len)`.
pub fn bind_prompt_utf8(prompt: &str) -> std::result::Result<(String, usize), PromptEncodingError> {
    if prompt.is_empty() {
        return Err(PromptEncodingError::EmptyPrompt);
    }
    for (byte_idx, ch) in prompt.char_indices() {
        if ch == '\u{FFFD}' {
            return Err(PromptEncodingError::ReplacementOrControlChar {
                detail: format!("UTF-8 replacement character U+FFFD at byte {byte_idx}"),
            });
        }
        let cp = ch as u32;
        if (cp < 0x20 && !matches!(ch, '\n' | '\r' | '\t')) || (0x80..=0x9F).contains(&cp) {
            return Err(PromptEncodingError::ReplacementOrControlChar {
                detail: format!(
                    "disallowed control codepoint U+{cp:04X} at byte {byte_idx} (indicative of binary/Latin-1 corruption)"
                ),
            });
        }
    }
    for &pat in KNOWN_UTF8_MOJIBAKE_PATTERNS {
        if prompt.contains(pat) {
            return Err(PromptEncodingError::Utf8MojibakeDetected {
                pattern: pat.to_string(),
                detail: "double-encoded CP1252/Latin-1 UTF-8 mojibake rejected".to_string(),
            });
        }
    }
    Ok((sha256_hex(prompt.as_bytes()), prompt.len()))
}

// ============================================================================
// Output Validity Classification Fence (`validate_generation_output`)
// ============================================================================

/// Simplified tool-call view passed to [`validate_generation_output`].
#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
pub struct GenerationOutputToolCall {
    /// Extracted function/tool name.
    pub name: String,
    /// Raw serialized JSON argument payload.
    pub arguments: String,
}

/// Complete generation payload inspected by [`validate_generation_output`],
/// independent of HTTP `200 OK` or subprocess exit code `0`.
#[derive(Debug, Clone, Default, PartialEq, Eq, Serialize, Deserialize)]
pub struct GenerationOutputSample {
    /// HTTP status code returned by the endpoint (e.g. `Some(200)`), if applicable.
    pub http_status: Option<u16>,
    /// Subprocess exit status code (e.g. `Some(0)`), if applicable.
    pub exit_code: Option<i32>,
    /// Reported completion token count from `usage.completion_tokens`, if present.
    pub completion_tokens: Option<usize>,
    /// Final user-facing assistant `content` after reasoning/tool separation.
    pub content: String,
    /// Optional separated `reasoning_content` trace.
    pub reasoning_content: Option<String>,
    /// Extracted structured tool calls.
    pub tool_calls: Vec<GenerationOutputToolCall>,
}

/// Typed runtime output validity failures caught by [`validate_generation_output`]
/// even when HTTP status is `200 OK` or subprocess exit code is `0`.
#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
#[serde(tag = "error_kind", rename_all = "snake_case")]
pub enum GenerationValidityError {
    /// 1. Zero-token / empty generation (`completion_tokens == Some(0)` or both
    ///    `content.trim().is_empty()` and `tool_calls.is_empty()`), matching the
    ///    Windows 0.9.24 CUDA failure (`completion_tokens: 0, content: ""` on HTTP 200).
    ZeroTokenGeneration {
        http_status: Option<u16>,
        exit_code: Option<i32>,
        completion_tokens: Option<usize>,
        detail: String,
    },
    /// 2. Malformed tool call: unclosed `<tool_call>` / `<start_function_call>` /
    ///    `<function=...>` / `<tool>` / `<|content_invoke_tool_json|>` tags,
    ///    truncated/non-object JSON arguments, redacted `<redacted>` schema types,
    ///    or `"HTTP 422"` echoed as assistant content.
    MalformedToolCall { detail: String },
    /// 3. Exposed reasoning markup leaked into final `content` or tool arguments:
    ///    `<think>`, `</think>` (e.g. `"17 * 23 = 391</think>391"`), `<|thought|>`,
    ///    `<|content_thought|>`, or `<|channel>thought`.
    ExposedReasoningMarkup {
        marker: String,
        location: String,
        detail: String,
    },
    /// 4. Corrupted token output: `\u{FFFD}`, NUL/control-byte corruption,
    ///    known CUDA decode-corruption marker (`"单纯"`), leaked `<|latent_`
    ///    register tokens, or degenerate repetition collapse.
    CorruptedTokenOutput { detail: String },
}

impl GenerationValidityError {
    /// Canonical machine-readable error code.
    pub const fn code(&self) -> &'static str {
        match self {
            Self::ZeroTokenGeneration { .. } => "zero_token_generation",
            Self::MalformedToolCall { .. } => "malformed_tool_call",
            Self::ExposedReasoningMarkup { .. } => "exposed_reasoning_markup",
            Self::CorruptedTokenOutput { .. } => "corrupted_token_output",
        }
    }
}

impl fmt::Display for GenerationValidityError {
    fn fmt(&self, f: &mut fmt::Formatter<'_>) -> fmt::Result {
        match self {
            Self::ZeroTokenGeneration {
                http_status,
                exit_code,
                completion_tokens,
                detail,
            } => write!(
                f,
                "zero-token / empty generation (http_status={http_status:?}, exit_code={exit_code:?}, completion_tokens={completion_tokens:?}): {detail}"
            ),
            Self::MalformedToolCall { detail } => {
                write!(f, "malformed tool call in generation output: {detail}")
            }
            Self::ExposedReasoningMarkup {
                marker,
                location,
                detail,
            } => write!(
                f,
                "exposed reasoning markup `{marker}` in {location}: {detail}"
            ),
            Self::CorruptedTokenOutput { detail } => {
                write!(f, "corrupted token output detected: {detail}")
            }
        }
    }
}

impl std::error::Error for GenerationValidityError {}

const EXPOSED_REASONING_MARKERS: &[&str] = &[
    "<think>",
    "</think>",
    "<|thought|>",
    "</|thought|>",
    "<|end_thought|>",
    "<|content_thinking|>",
    "<|content_thought|>",
    "<|channel>thought",
    "<channel|>",
];

fn check_corrupted_text(
    label: &str,
    text: &str,
) -> std::result::Result<(), GenerationValidityError> {
    for (byte_idx, ch) in text.char_indices() {
        if ch == '\u{FFFD}' {
            return Err(GenerationValidityError::CorruptedTokenOutput {
                detail: format!(
                    "{label} contains UTF-8 replacement character U+FFFD at byte {byte_idx}"
                ),
            });
        }
        let cp = ch as u32;
        if (cp < 0x20 && !matches!(ch, '\n' | '\r' | '\t')) || (0x80..=0x9F).contains(&cp) {
            return Err(GenerationValidityError::CorruptedTokenOutput {
                detail: format!(
                    "{label} contains corrupted control byte/codepoint U+{cp:04X} at byte {byte_idx}"
                ),
            });
        }
    }
    if text.contains(KNOWN_CUDA_DECODE_CORRUPTION_MARKER) {
        return Err(GenerationValidityError::CorruptedTokenOutput {
            detail: format!(
                "{label} contains known CUDA decode-corruption marker `{KNOWN_CUDA_DECODE_CORRUPTION_MARKER}`"
            ),
        });
    }
    if text.contains("<|latent_") {
        return Err(GenerationValidityError::CorruptedTokenOutput {
            detail: format!("{label} contains unstripped LFM3 `<|latent_*|>` register token"),
        });
    }
    if let Some(rep_desc) = detect_degenerate_repetition_collapse(text) {
        return Err(GenerationValidityError::CorruptedTokenOutput {
            detail: format!("{label} exhibits degenerate repetition collapse ({rep_desc})"),
        });
    }
    Ok(())
}

/// Detect degenerate token-decode repetition collapse (e.g. a single word/token
/// repeated >= 16 times consecutively, or a short 1..=12 char motif repeated >= 20
/// times back-to-back without progress).
pub fn detect_degenerate_repetition_collapse(text: &str) -> Option<String> {
    let trimmed = text.trim();
    if trimmed.len() < 32 {
        return None;
    }

    // 1. Consecutive identical whitespace-delimited token collapse (>= 16 repeats).
    let mut prev_word = "";
    let mut run_len = 0usize;
    for word in trimmed.split_whitespace() {
        if !word.is_empty() && word == prev_word {
            run_len += 1;
            if run_len >= 16 {
                return Some(format!(
                    "token `{word}` repeated {}+ times consecutively",
                    run_len
                ));
            }
        } else {
            prev_word = word;
            run_len = 1;
        }
    }

    // 2. Contiguous character/short-phrase collapse without spaces (e.g. "abababab..." or "391391391...").
    let chars: Vec<char> = trimmed.chars().collect();
    if chars.len() >= 48 {
        for period in 1..=8 {
            if chars.len() < period * 24 {
                continue;
            }
            let mut max_repeats = 1usize;
            let mut cur_repeats = 1usize;
            let mut best_start = 0usize;
            let mut idx = period;
            while idx + period <= chars.len() {
                if chars[idx..idx + period] == chars[idx - period..idx] {
                    // Ignore legitimate Markdown divider / formatting runs (`---`, `===`, `***`, spaces).
                    let motif_all_punct = chars[idx..idx + period]
                        .iter()
                        .all(|c| c.is_whitespace() || matches!(c, '-' | '=' | '*' | '_' | '#'));
                    if !motif_all_punct {
                        cur_repeats += 1;
                        if cur_repeats > max_repeats {
                            max_repeats = cur_repeats;
                            best_start = idx + period - cur_repeats * period;
                        }
                    } else {
                        cur_repeats = 1;
                    }
                } else {
                    cur_repeats = 1;
                }
                idx += period;
            }
            let threshold = if period == 1 { 32 } else { 20 };
            if max_repeats >= threshold {
                let motif: String = chars[best_start..best_start + period].iter().collect();
                return Some(format!(
                    "motif `{motif}` repeated {max_repeats} times contiguously"
                ));
            }
        }
    }

    None
}

fn check_exposed_reasoning(
    location: &str,
    text: &str,
) -> std::result::Result<(), GenerationValidityError> {
    for &marker in EXPOSED_REASONING_MARKERS {
        if text.contains(marker) {
            return Err(GenerationValidityError::ExposedReasoningMarkup {
                marker: marker.to_string(),
                location: location.to_string(),
                detail: format!(
                    "unseparated `{marker}` leaked into {location} (reasoning must be cleanly isolated in `reasoning_content`)"
                ),
            });
        }
    }
    Ok(())
}

fn count_tag_pairs(text: &str, open: &str, close: &str) -> (usize, usize) {
    (text.matches(open).count(), text.matches(close).count())
}

fn has_unclosed_function_eq_tag(text: &str) -> bool {
    let opens = text.matches("<function=").count();
    let closes = text.matches("</function>").count();
    opens != closes || opens > 0
}

/// Classify a model generation output across all 4 runtime validity fences,
/// returning `Err(GenerationValidityError)` even when HTTP status is `200 OK`
/// or subprocess exit code is `0`.
pub fn validate_generation_output(
    sample: &GenerationOutputSample,
) -> std::result::Result<(), GenerationValidityError> {
    // 1. Corrupted token output check first (catches NUL/\u{FFFD}/"单纯" even inside malformed text).
    check_corrupted_text("content", &sample.content)?;
    if let Some(ref reasoning) = sample.reasoning_content {
        check_corrupted_text("reasoning_content", reasoning)?;
    }
    for (idx, tc) in sample.tool_calls.iter().enumerate() {
        check_corrupted_text(&format!("tool_calls[{idx}].name"), &tc.name)?;
        check_corrupted_text(&format!("tool_calls[{idx}].arguments"), &tc.arguments)?;
    }

    // 2. Zero-token / empty generation fence (Windows 0.9.24 CUDA HTTP 200 `completion_tokens: 0, content: ""`).
    if sample.completion_tokens == Some(0) {
        return Err(GenerationValidityError::ZeroTokenGeneration {
            http_status: sample.http_status,
            exit_code: sample.exit_code,
            completion_tokens: sample.completion_tokens,
            detail: "reported completion_tokens == 0".to_string(),
        });
    }
    if sample.content.trim().is_empty() && sample.tool_calls.is_empty() {
        return Err(GenerationValidityError::ZeroTokenGeneration {
            http_status: sample.http_status,
            exit_code: sample.exit_code,
            completion_tokens: sample.completion_tokens,
            detail: "both final content and tool_calls are empty".to_string(),
        });
    }

    // 3. Exposed reasoning markup in final `content` or tool call fields
    //    (e.g. Windows LFM3 `17 * 23 = 391</think>391` or leaked `<|thought|>`).
    check_exposed_reasoning("content", &sample.content)?;
    for (idx, tc) in sample.tool_calls.iter().enumerate() {
        check_exposed_reasoning(&format!("tool_calls[{idx}].name"), &tc.name)?;
        check_exposed_reasoning(&format!("tool_calls[{idx}].arguments"), &tc.arguments)?;
    }

    // 4. Malformed tool calls & echoed HTTP 422 error payloads.
    let trimmed = sample.content.trim();
    if trimmed == "HTTP 422"
        || trimmed.starts_with("HTTP 422 ")
        || trimmed.starts_with("HTTP 422:")
        || trimmed.starts_with("HTTP 422(")
        || sample.content.contains("HTTP 422 (")
    {
        return Err(GenerationValidityError::MalformedToolCall {
            detail: format!("`HTTP 422` error status echoed as assistant content: `{trimmed}`"),
        });
    }

    for (open, close, label) in [
        ("<tool_call>", "</tool_call>", "<tool_call>"),
        (
            "<start_function_call>",
            "<end_function_call>",
            "<start_function_call>",
        ),
        ("<tool>", "</tool>", "<tool>"),
    ] {
        let (o, c) = count_tag_pairs(&sample.content, open, close);
        if o != c {
            return Err(GenerationValidityError::MalformedToolCall {
                detail: format!("unbalanced `{label}` markup in content (open={o}, close={c})"),
            });
        }
        if o > 0 {
            return Err(GenerationValidityError::MalformedToolCall {
                detail: format!(
                    "unparsed `{label}` markup remained in final content ({o} block(s); truncated or invalid tool arguments)"
                ),
            });
        }
    }
    if has_unclosed_function_eq_tag(&sample.content) {
        return Err(GenerationValidityError::MalformedToolCall {
            detail: "unclosed or unextracted `<function=...>` tag remained in final content"
                .to_string(),
        });
    }
    if sample.content.contains("<|content_invoke_tool_json|>") {
        return Err(GenerationValidityError::MalformedToolCall {
            detail:
                "unextracted `<|content_invoke_tool_json|>` marker remained in final content (truncated JSON arguments)"
                    .to_string(),
        });
    }

    for (idx, tc) in sample.tool_calls.iter().enumerate() {
        let name = tc.name.trim();
        if name.is_empty() || name.chars().any(|c| c.is_whitespace() || c.is_control()) {
            return Err(GenerationValidityError::MalformedToolCall {
                detail: format!(
                    "tool_calls[{idx}] has invalid or empty function name `{}`",
                    tc.name
                ),
            });
        }
        if tc.arguments.contains("<redacted>") {
            return Err(GenerationValidityError::MalformedToolCall {
                detail: format!(
                    "tool_calls[{idx}] (`{name}`) contains `<redacted>` placeholder in arguments"
                ),
            });
        }
        match serde_json::from_str::<serde_json::Value>(&tc.arguments) {
            Ok(val) if val.is_object() => {}
            Ok(_) => {
                return Err(GenerationValidityError::MalformedToolCall {
                    detail: format!(
                        "tool_calls[{idx}] (`{name}`) arguments must deserialize to a JSON object, got `{}`",
                        tc.arguments
                    ),
                });
            }
            Err(err) => {
                return Err(GenerationValidityError::MalformedToolCall {
                    detail: format!(
                        "tool_calls[{idx}] (`{name}`) has truncated/invalid JSON arguments ({err}): `{}`",
                        tc.arguments
                    ),
                });
            }
        }
    }

    Ok(())
}

// ============================================================================
// Cryptographically Bound Backend Parity Receipt & 5-Lane Matrix
// ============================================================================

/// Raw inputs required to construct a cryptographically bound [`BackendParityReceipt`].
#[derive(Debug, Clone)]
pub struct BackendParityReceiptInput {
    pub lane: BackendParityLane,
    pub gguf_sha256: String,
    pub served_model_id: String,
    pub tokenizer_chat_template_revision: String,
    pub prompt_utf8: String,
    pub tool_schema_json: String,
    pub context_length: usize,
    pub kv_precision: String,
    pub prefix_cache_state: PrefixCacheState,
    pub decoding_params: ParityDecodingParams,
    pub runtime_binary_sha256: String,
    pub hardware_verification_status: HardwareVerificationStatus,
    pub availability: BackendAvailability,
    pub device_summary: String,
    pub cuda_device_ordinal: Option<u32>,
    pub cuda_device_name: Option<String>,
    pub smoke_vector_verified: bool,
    pub output_sample: Option<GenerationOutputSample>,
    pub notes: Vec<String>,
}

/// Cryptographically bound parity matrix row for one [`BackendParityLane`].
#[derive(Debug, Clone, PartialEq, Serialize, Deserialize)]
pub struct BackendParityReceipt {
    /// Runtime execution lane (`SelfwareCpu`, `SelfwareCuda`, `SelfwareVulkan`, `UpstreamCpuOrCuda`, `PrismRuntime`).
    pub lane: BackendParityLane,
    /// Lowercase 64-hex SHA-256 of the exact GGUF weight artifact.
    pub gguf_sha256: String,
    /// Canonical served model ID.
    pub served_model_id: String,
    /// Lowercase 64-hex SHA-256 of the active tokenizer + chat template specification.
    pub tokenizer_chat_template_revision: String,
    /// Lowercase 64-hex SHA-256 of the validated UTF-8 prompt bytes.
    pub prompt_utf8_sha256: String,
    /// Exact validated UTF-8 byte length of the prompt (mojibake rejected).
    pub prompt_utf8_byte_len: usize,
    /// Lowercase 64-hex SHA-256 of the serialized JSON tool schema.
    pub tool_schema_sha256: String,
    /// Active KV-cache context window in tokens.
    pub context_length: usize,
    /// Active KV-cache storage precision label (e.g. `"q8_0"`, `"f16"`, `"gsq_q4_0"`).
    pub kv_precision: String,
    /// Bound KV prefix-cache state (`StatelessCold` or `WarmReusedTokens(usize)`).
    pub prefix_cache_state: PrefixCacheState,
    /// Bound decoding parameters (`temperature`, `top_p`, `min_p`, `max_tokens`, `seed`).
    pub decoding_params: ParityDecodingParams,
    /// Lowercase 64-hex SHA-256 of the active runtime binary (`selfware`, `llama-server`, or Prism `llama-server`).
    pub runtime_binary_sha256: String,
    /// Whether this lane was physically probed on the current host (`MeasuredOnHost`)
    /// or remains unprobed (`UnprobedOnCurrentHost`).
    pub hardware_verification_status: HardwareVerificationStatus,
    /// Honest 3-state backend availability (`Ready`, `Degraded`, or `Unavailable`).
    pub availability: BackendAvailability,
    /// Probed device / runtime summary.
    pub device_summary: String,
    /// Selected zero-based NVIDIA CUDA device ordinal when applicable (`Some(0)`, `Some(1)`, ...),
    /// or `None` on non-CUDA lanes / unprobed hosts.
    #[serde(default)]
    pub cuda_device_ordinal: Option<u32>,
    /// Selected NVIDIA CUDA hardware device name when applicable, or `None` on non-CUDA lanes / unprobed hosts.
    #[serde(default)]
    pub cuda_device_name: Option<String>,
    /// `true` iff a deterministic smoke vector executed and verified on this host for this lane.
    pub smoke_vector_verified: bool,
    /// `Some(true)` if an observed generation output passed [`validate_generation_output`],
    /// `Some(false)` if it failed, or `None` if no live generation was run on this host.
    pub output_valid: Option<bool>,
    /// Typed [`GenerationValidityError`] when `output_valid == Some(false)`.
    #[serde(skip_serializing_if = "Option::is_none")]
    pub output_validity_error: Option<GenerationValidityError>,
    /// Domain-separated SHA-256 over all bound model/prompt/template/schema/KV/decode/runtime fields.
    pub receipt_binding_sha256: String,
    /// Diagnostic provenance notes.
    pub notes: Vec<String>,
}

impl BackendParityReceipt {
    /// Validate all inputs (including UTF-8 mojibake rejection and SHA-256 format
    /// verification) and build a cryptographically bound [`BackendParityReceipt`].
    pub fn try_build(input: BackendParityReceiptInput) -> Result<Self> {
        ensure!(
            is_valid_sha256_hex(&input.gguf_sha256),
            "gguf_sha256 must be a 64-character hex SHA-256 digest (got `{}`)",
            input.gguf_sha256
        );
        ensure!(
            !input.served_model_id.trim().is_empty(),
            "served_model_id must not be empty"
        );
        ensure!(
            is_valid_sha256_hex(&input.tokenizer_chat_template_revision),
            "tokenizer_chat_template_revision must be a 64-character hex SHA-256 digest (got `{}`)",
            input.tokenizer_chat_template_revision
        );
        ensure!(
            is_valid_sha256_hex(&input.runtime_binary_sha256),
            "runtime_binary_sha256 must be a 64-character hex SHA-256 digest (got `{}`)",
            input.runtime_binary_sha256
        );
        ensure!(
            input.context_length > 0,
            "context_length must be > 0 (got 0)"
        );
        ensure!(
            !input.kv_precision.trim().is_empty(),
            "kv_precision must not be empty"
        );
        input.decoding_params.validate()?;

        let (prompt_utf8_sha256, prompt_utf8_byte_len) =
            bind_prompt_utf8(&input.prompt_utf8).map_err(|e| anyhow::anyhow!(e))?;
        let tool_schema_sha256 = sha256_hex(input.tool_schema_json.as_bytes());

        // Honest status invariant (AGENTS.md Rule 3):
        // - `smoke_vector_verified` can never be true when `hardware_verification_status == UnprobedOnCurrentHost`
        //   or when `availability != Ready`.
        // - `availability == Ready` requires live host measurement AND `smoke_vector_verified == true`.
        if input.smoke_vector_verified
            && (input.hardware_verification_status
                == HardwareVerificationStatus::UnprobedOnCurrentHost
                || !input.availability.is_ready())
        {
            bail!(
                "honest-status violation on lane `{}`: smoke_vector_verified cannot be true when hardware_verification_status={:?} or availability={:?}",
                input.lane,
                input.hardware_verification_status,
                input.availability
            );
        }
        if input.availability.is_ready()
            && (!input.smoke_vector_verified
                || input.hardware_verification_status != HardwareVerificationStatus::MeasuredOnHost)
        {
            bail!(
                "honest-status violation on lane `{}`: BackendAvailability::Ready requires MeasuredOnHost and smoke_vector_verified=true (got hardware_verification_status={:?}, smoke_vector_verified={})",
                input.lane,
                input.hardware_verification_status,
                input.smoke_vector_verified
            );
        }

        let (output_valid, output_validity_error) = match input.output_sample {
            Some(ref sample) => match validate_generation_output(sample) {
                Ok(()) => (Some(true), None),
                Err(err) => (Some(false), Some(err)),
            },
            None => (None, None),
        };
        if input.availability.is_ready() && output_valid == Some(false) {
            bail!(
                "honest-status violation on lane `{}`: BackendAvailability::Ready cannot carry an invalid generation sample (`output_valid == Some(false)`)",
                input.lane
            );
        }

        let gguf_sha256 = input.gguf_sha256.to_ascii_lowercase();
        let tokenizer_chat_template_revision =
            input.tokenizer_chat_template_revision.to_ascii_lowercase();
        let runtime_binary_sha256 = input.runtime_binary_sha256.to_ascii_lowercase();
        let served_model_id = input.served_model_id.trim().to_string();
        let kv_precision = input.kv_precision.trim().to_string();

        let prefix_tag = match input.prefix_cache_state {
            PrefixCacheState::StatelessCold => "stateless_cold".to_string(),
            PrefixCacheState::WarmReusedTokens(n) => format!("warm_reused:{n}"),
        };
        let canonical_binding_payload = format!(
            "selfware-parity-v1|lane={}|gguf={}|model={}|tpl={}|prompt_sha={}|prompt_len={}|tools_sha={}|ctx={}|kv={}|prefix={}|temp={:08x}|top_p={:08x}|min_p={:08x}|max_tok={}|seed={}|bin_sha={}|hw_status={}",
            input.lane.as_str(),
            gguf_sha256,
            served_model_id,
            tokenizer_chat_template_revision,
            prompt_utf8_sha256,
            prompt_utf8_byte_len,
            tool_schema_sha256,
            input.context_length,
            kv_precision,
            prefix_tag,
            input.decoding_params.temperature.to_bits(),
            input.decoding_params.top_p.to_bits(),
            input.decoding_params.min_p.to_bits(),
            input.decoding_params.max_tokens,
            input.decoding_params.seed,
            runtime_binary_sha256,
            input.hardware_verification_status.as_str(),
        );
        let receipt_binding_sha256 = sha256_hex(canonical_binding_payload.as_bytes());

        Ok(Self {
            lane: input.lane,
            gguf_sha256,
            served_model_id,
            tokenizer_chat_template_revision,
            prompt_utf8_sha256,
            prompt_utf8_byte_len,
            tool_schema_sha256,
            context_length: input.context_length,
            kv_precision,
            prefix_cache_state: input.prefix_cache_state,
            decoding_params: input.decoding_params,
            runtime_binary_sha256,
            hardware_verification_status: input.hardware_verification_status,
            availability: input.availability,
            device_summary: input.device_summary,
            cuda_device_ordinal: input.cuda_device_ordinal,
            cuda_device_name: input.cuda_device_name,
            smoke_vector_verified: input.smoke_vector_verified,
            output_valid,
            output_validity_error,
            receipt_binding_sha256,
            notes: input.notes,
        })
    }

    /// Verify that two parity receipts share bit-identical bound model, template,
    /// prompt, tool-schema, context/KV, prefix-cache, and decoding inputs so any
    /// output discrepancy isolates purely to backend execution.
    pub fn verify_input_equivalence(&self, other: &Self) -> std::result::Result<(), String> {
        if self.gguf_sha256 != other.gguf_sha256 {
            return Err(format!(
                "gguf_sha256 mismatch ({} vs {})",
                self.gguf_sha256, other.gguf_sha256
            ));
        }
        if self.served_model_id != other.served_model_id {
            return Err(format!(
                "served_model_id mismatch (`{}` vs `{}`)",
                self.served_model_id, other.served_model_id
            ));
        }
        if self.tokenizer_chat_template_revision != other.tokenizer_chat_template_revision {
            return Err(format!(
                "tokenizer_chat_template_revision mismatch ({} vs {})",
                self.tokenizer_chat_template_revision, other.tokenizer_chat_template_revision
            ));
        }
        if self.prompt_utf8_sha256 != other.prompt_utf8_sha256
            || self.prompt_utf8_byte_len != other.prompt_utf8_byte_len
        {
            return Err(format!(
                "prompt UTF-8 binding mismatch ({}:{}B vs {}:{}B)",
                self.prompt_utf8_sha256,
                self.prompt_utf8_byte_len,
                other.prompt_utf8_sha256,
                other.prompt_utf8_byte_len
            ));
        }
        if self.tool_schema_sha256 != other.tool_schema_sha256 {
            return Err(format!(
                "tool_schema_sha256 mismatch ({} vs {})",
                self.tool_schema_sha256, other.tool_schema_sha256
            ));
        }
        if self.context_length != other.context_length || self.kv_precision != other.kv_precision {
            return Err(format!(
                "KV context/precision mismatch ({}@{} vs {}@{})",
                self.kv_precision, self.context_length, other.kv_precision, other.context_length
            ));
        }
        if self.prefix_cache_state != other.prefix_cache_state {
            return Err(format!(
                "prefix_cache_state mismatch ({:?} vs {:?})",
                self.prefix_cache_state, other.prefix_cache_state
            ));
        }
        if self.decoding_params != other.decoding_params {
            return Err(format!(
                "decoding_params mismatch ({:?} vs {:?})",
                self.decoding_params, other.decoding_params
            ));
        }
        Ok(())
    }
}

/// Complete 5-lane backend parity matrix report produced by `selfware engine parity`.
#[derive(Debug, Clone, PartialEq, Serialize, Deserialize)]
pub struct BackendParityMatrixReport {
    /// Schema revision identifier (`"selfware.backend_parity_matrix.v1"`).
    pub schema_version: String,
    /// Host OS (`macos`, `linux`, `windows`, `android`).
    pub host_os: String,
    /// Host CPU architecture (`aarch64`, `x86_64`).
    pub host_arch: String,
    /// `true` when `SELFWARE_SIMULATE_HARDWARE_JSON` was active (forces `UnprobedOnCurrentHost`).
    pub simulated_hardware: bool,
    /// Measured SHA-256 of the running `selfware` executable.
    pub selfware_binary_sha256: String,
    /// Count of lanes physically measured on this host (`MeasuredOnHost`).
    pub measured_lanes_count: usize,
    /// Count of lanes ready and smoke-verified on this host.
    pub ready_verified_lanes_count: usize,
    /// Count of lanes marked `Degraded` on this host.
    pub degraded_lanes_count: usize,
    /// Ordered receipts covering all 5 [`BackendParityLane`]s.
    pub receipts: Vec<BackendParityReceipt>,
}

fn measure_running_selfware_binary_sha256() -> (String, bool) {
    if let Ok(exe) = std::env::current_exe() {
        if let Ok(sha) = sha256_file_hex(&exe) {
            return (sha, true);
        }
    }
    (
        sha256_hex(
            format!(
                "selfware-unmeasured-exe-{}-{}-{}",
                env!("CARGO_PKG_VERSION"),
                std::env::consts::OS,
                std::env::consts::ARCH
            )
            .as_bytes(),
        ),
        false,
    )
}

fn resolve_catalog_or_installed_pack_sha256(
    family: RuntimeFamily,
    hw: &HardwareProfile,
    installed_bin: Option<&Path>,
) -> (String, bool, String) {
    if !hw.simulated {
        if let Some(bin_path) = installed_bin.filter(|p| p.is_file()) {
            if let Ok(sha) = sha256_file_hex(bin_path) {
                return (
                    sha,
                    true,
                    format!("installed binary `{}`", bin_path.display()),
                );
            }
        }
    }
    let os = std::env::consts::OS;
    let arch = std::env::consts::ARCH;
    let preferred_pack = RUNTIME_PACKS
        .iter()
        .find(|p| {
            p.family == family
                && p.os == os
                && p.arch == arch
                && p.backend == AcceleratorBackend::NvidiaCuda
        })
        .or_else(|| {
            RUNTIME_PACKS
                .iter()
                .find(|p| p.family == family && p.os == os && p.arch == arch)
        })
        .or_else(|| RUNTIME_PACKS.iter().find(|p| p.family == family));
    if let Some(pack) = preferred_pack {
        (
            pack.sha256.to_string(),
            false,
            format!(
                "catalog pack `{}` ({} {}, not executed on current host)",
                pack.archive_name,
                pack.version,
                pack.backend.as_str()
            ),
        )
    } else {
        (
            sha256_hex(family.as_str().as_bytes()),
            false,
            format!("catalog family `{}` (unprobed)", family.as_str()),
        )
    }
}

/// Live in-process GGUF model smoke-evaluation verdict for a [`BackendParityLane`]
/// when `gguf_path == Some(path)` is supplied to [`build_host_backend_parity_matrix`].
#[derive(Debug, Clone)]
pub enum ModelSmokeEvalOutcome {
    /// GGUF model loaded on the target accelerator, generated a deterministic
    /// completion for [`DEFAULT_PARITY_SMOKE_PROMPT`], remained on the target
    /// backend without fallback, and passed [`validate_generation_output`].
    Passed {
        sample: GenerationOutputSample,
        cuda_device_ordinal: Option<u32>,
        cuda_device_name: Option<String>,
        note: String,
    },
    /// GGUF model failed preflight/load, fell back off the target accelerator,
    /// or its completion failed [`validate_generation_output`].
    Failed {
        reason: String,
        failed_sample: Option<GenerationOutputSample>,
        cuda_device_ordinal: Option<u32>,
        cuda_device_name: Option<String>,
    },
}

struct ScopedParityDeviceEnvGuard {
    previous: Option<std::ffi::OsString>,
}

impl ScopedParityDeviceEnvGuard {
    fn set(pref: ComputeDevicePreference) -> Self {
        let previous = std::env::var_os("SELFWARE_ENGINE_DEVICE");
        std::env::set_var("SELFWARE_ENGINE_DEVICE", pref.to_string());
        Self { previous }
    }
}

impl Drop for ScopedParityDeviceEnvGuard {
    fn drop(&mut self) {
        match &self.previous {
            Some(v) => std::env::set_var("SELFWARE_ENGINE_DEVICE", v),
            None => std::env::remove_var("SELFWARE_ENGINE_DEVICE"),
        }
    }
}

fn run_inprocess_gguf_lane_smoke_eval(
    gguf_path: &Path,
    pref: ComputeDevicePreference,
    expected_backend: ComputeBackendKind,
) -> ModelSmokeEvalOutcome {
    static PARITY_MODEL_EVAL_LOCK: std::sync::Mutex<()> = std::sync::Mutex::new(());

    let preflight = match super::gguf_preflight::inspect_gguf_file(gguf_path) {
        Ok(pf) => pf,
        Err(err) => {
            return ModelSmokeEvalOutcome::Failed {
                reason: format!("GGUF model smoke evaluation failed preflight: {err:#}"),
                failed_sample: None,
                cuda_device_ordinal: None,
                cuda_device_name: None,
            };
        }
    };
    let smoke_ctx = if preflight.context_length > 0 {
        (preflight.context_length as usize).clamp(64, 2048)
    } else {
        2048
    };

    let _serial_guard = PARITY_MODEL_EVAL_LOCK
        .lock()
        .unwrap_or_else(|p| p.into_inner());
    let _dev_guard = ScopedParityDeviceEnvGuard::set(pref);

    let mut engine = match crate::cli::engine_cmd::open_native_model_with_provenance(
        gguf_path,
        smoke_ctx,
        Some(super::kv_cache::KvPrecision::Q8_0),
        false,
    ) {
        Ok(eng) => eng,
        Err(err) => {
            return ModelSmokeEvalOutcome::Failed {
                reason: format!("GGUF model smoke evaluation failed to load model: {err:#}"),
                failed_sample: None,
                cuda_device_ordinal: None,
                cuda_device_name: None,
            };
        }
    };

    if let Err(err) =
        super::native_server::validate_server_startup_device_preference(engine.as_ref(), Some(pref))
    {
        return ModelSmokeEvalOutcome::Failed {
            reason: format!(
                "GGUF model smoke evaluation backend mismatch before generation: {err:#}"
            ),
            failed_sample: None,
            cuda_device_ordinal: engine.cuda_device_ordinal(),
            cuda_device_name: engine.cuda_device_name(),
        };
    }

    let stream_res = match engine.generate_streaming(
        DEFAULT_PARITY_SMOKE_PROMPT,
        16,
        0.0,
        1,
        1.0,
        42,
        &mut |_| true,
    ) {
        Ok(res) => res,
        Err(err) => {
            return ModelSmokeEvalOutcome::Failed {
                reason: format!("GGUF model smoke generation failed: {err:#}"),
                failed_sample: None,
                cuda_device_ordinal: engine.cuda_device_ordinal(),
                cuda_device_name: engine.cuda_device_name(),
            };
        }
    };

    let post_backend = engine.compute_backend();
    let cuda_ord = engine.cuda_device_ordinal();
    let cuda_name = engine.cuda_device_name();
    if post_backend != expected_backend {
        return ModelSmokeEvalOutcome::Failed {
            reason: format!(
                "GGUF model smoke generation fell back from `{}` to `{}` during execution",
                expected_backend.as_str(),
                post_backend.as_str()
            ),
            failed_sample: None,
            cuda_device_ordinal: cuda_ord,
            cuda_device_name: cuda_name,
        };
    }
    if let Err(err) =
        super::native_server::validate_server_startup_device_preference(engine.as_ref(), Some(pref))
    {
        return ModelSmokeEvalOutcome::Failed {
            reason: format!(
                "GGUF model smoke evaluation backend drifted during generation: {err:#}"
            ),
            failed_sample: None,
            cuda_device_ordinal: cuda_ord,
            cuda_device_name: cuda_name,
        };
    }

    let sample = GenerationOutputSample {
        http_status: None,
        exit_code: None,
        completion_tokens: Some(stream_res.token_ids.len()),
        content: stream_res.text,
        reasoning_content: None,
        tool_calls: Vec::new(),
    };
    match validate_generation_output(&sample) {
        Ok(()) => ModelSmokeEvalOutcome::Passed {
            note: format!(
                "executed live 16-token greedy GGUF smoke eval on `{}` ({} completion token(s))",
                post_backend.as_str(),
                stream_res.token_ids.len()
            ),
            sample,
            cuda_device_ordinal: cuda_ord,
            cuda_device_name: cuda_name,
        },
        Err(val_err) => ModelSmokeEvalOutcome::Failed {
            reason: format!("GGUF model smoke generation failed output validity fence: {val_err}"),
            failed_sample: Some(sample),
            cuda_device_ordinal: cuda_ord,
            cuda_device_name: cuda_name,
        },
    }
}

/// Build the 5-lane [`BackendParityMatrixReport`] on the current host, probing
/// live backends honestly and running either the canonical kernel smoke vector
/// (`gguf_path == None`) or a real in-process GGUF model smoke generation
/// (`gguf_path == Some(p)`) without ever fabricating physical CUDA/RTX 5090
/// or unevaluated GGUF readiness (`AGENTS.md` Rule 3).
pub fn build_host_backend_parity_matrix(
    gguf_path: Option<&Path>,
    installed_upstream_llama: Option<&Path>,
    installed_prism_llama: Option<&Path>,
) -> Result<BackendParityMatrixReport> {
    let hw = try_probe_hardware()?;
    let compute_reports = if hw.simulated {
        Vec::new()
    } else {
        probe_all_compute_backends()
    };

    let mut model_smoke_evals = std::collections::HashMap::new();
    if let Some(p) = gguf_path {
        // Ensure missing/unreadable GGUF paths propagate I/O errors immediately.
        let _ = sha256_file_hex(p)?;
        if !hw.simulated {
            if compute_reports
                .iter()
                .any(|r| r.kind == ComputeBackendKind::CpuSimd && r.available)
            {
                model_smoke_evals.insert(
                    BackendParityLane::SelfwareCpu,
                    run_inprocess_gguf_lane_smoke_eval(
                        p,
                        ComputeDevicePreference::Cpu,
                        ComputeBackendKind::CpuSimd,
                    ),
                );
            }

            let cuda_skip_parity_env = std::env::var("SELFWARE_CUDA_SKIP_PARITY")
                .map(|v| v == "1" || v.eq_ignore_ascii_case("true"))
                .unwrap_or(false);
            if !cuda_skip_parity_env {
                let cuda_reports: Vec<&ComputeBackendReport> = compute_reports
                    .iter()
                    .filter(|r| r.kind == ComputeBackendKind::NvidiaCuda)
                    .collect();
                let target_cuda = match ComputeDevicePreference::try_resolve(None) {
                    Ok(ComputeDevicePreference::CudaOrdinal(ord)) => {
                        let req_u32 = u32::try_from(ord).ok();
                        cuda_reports
                            .iter()
                            .copied()
                            .find(|r| r.device_ordinal == req_u32)
                    }
                    Ok(_) => cuda_reports.iter().copied().max_by_key(|r| {
                        (
                            r.available && r.parity_verified && !r.is_parity_skipped(),
                            r.available,
                            r.memory_bytes,
                            std::cmp::Reverse(r.device_ordinal.unwrap_or(0)),
                        )
                    }),
                    Err(_) => None,
                };
                if let Some(rep) = target_cuda
                    .filter(|r| r.available && r.parity_verified && !r.is_parity_skipped())
                {
                    let pref = rep
                        .device_ordinal
                        .map(|o| ComputeDevicePreference::CudaOrdinal(o as usize))
                        .unwrap_or(ComputeDevicePreference::Cuda);
                    model_smoke_evals.insert(
                        BackendParityLane::SelfwareCuda,
                        run_inprocess_gguf_lane_smoke_eval(p, pref, ComputeBackendKind::NvidiaCuda),
                    );
                }
            }

            let vk_skip_parity_env = std::env::var("SELFWARE_VULKAN_SKIP_PARITY")
                .map(|v| v == "1" || v.eq_ignore_ascii_case("true"))
                .unwrap_or(false);
            if !vk_skip_parity_env {
                if let Some(rep) = compute_reports.iter().find(|r| {
                    r.kind == ComputeBackendKind::Vulkan
                        && r.available
                        && r.parity_verified
                        && !r.is_parity_skipped()
                }) {
                    let pref = rep
                        .device_ordinal
                        .map(|o| ComputeDevicePreference::VulkanOrdinal(o as usize))
                        .unwrap_or(ComputeDevicePreference::Vulkan);
                    model_smoke_evals.insert(
                        BackendParityLane::SelfwareVulkan,
                        run_inprocess_gguf_lane_smoke_eval(p, pref, ComputeBackendKind::Vulkan),
                    );
                }
            }
        }
    }

    build_backend_parity_matrix_from_probes_with_model_evals(
        &hw,
        &compute_reports,
        gguf_path,
        installed_upstream_llama,
        installed_prism_llama,
        &model_smoke_evals,
    )
}

/// Deterministic 5-lane matrix constructor given an explicit [`HardwareProfile`]
/// and probed [`ComputeBackendReport`] slice (enabling hermetic CI tests across
/// macOS, Linux, and simulated Windows/CUDA hardware profiles).
///
/// When `gguf_path` is `Some(_)`, no model smoke evaluation has been executed in
/// this probe-only builder, so every lane reports `smoke_vector_verified = false`
/// and `BackendAvailability::Unavailable` (never claiming `Ready` for an unevaluated GGUF).
pub fn build_backend_parity_matrix_from_probes(
    hw: &HardwareProfile,
    compute_reports: &[ComputeBackendReport],
    gguf_path: Option<&Path>,
    installed_upstream_llama: Option<&Path>,
    installed_prism_llama: Option<&Path>,
) -> Result<BackendParityMatrixReport> {
    build_backend_parity_matrix_from_probes_with_model_evals(
        hw,
        compute_reports,
        gguf_path,
        installed_upstream_llama,
        installed_prism_llama,
        &std::collections::HashMap::new(),
    )
}

/// Like [`build_backend_parity_matrix_from_probes`], accepting pre-executed
/// per-lane [`ModelSmokeEvalOutcome`] results when `gguf_path` is `Some(_)`.
pub fn build_backend_parity_matrix_from_probes_with_model_evals(
    hw: &HardwareProfile,
    compute_reports: &[ComputeBackendReport],
    gguf_path: Option<&Path>,
    installed_upstream_llama: Option<&Path>,
    installed_prism_llama: Option<&Path>,
    model_smoke_evals: &std::collections::HashMap<BackendParityLane, ModelSmokeEvalOutcome>,
) -> Result<BackendParityMatrixReport> {
    let (selfware_bin_sha, exe_measured) = measure_running_selfware_binary_sha256();
    let template_rev = sha256_hex(DEFAULT_TOKENIZER_TEMPLATE_SPEC.as_bytes());
    let decoding_params = ParityDecodingParams::default();

    let (bound_gguf_sha, bound_model_id, gguf_note) = match gguf_path {
        Some(p) => {
            let sha = sha256_file_hex(p)?;
            let stem = p
                .file_stem()
                .and_then(|s| s.to_str())
                .unwrap_or("local-gguf-model")
                .to_string();
            (
                sha,
                stem,
                format!("cryptographically bound to local GGUF `{}`", p.display()),
            )
        }
        None => (
            sha256_hex(b"selfware-canonical-smoke-vector-q8_0-q4_0-v1"),
            "selfware-canonical-smoke-vector-v1".to_string(),
            "bound to built-in deterministic Q8_0/Q4_0 smoke vector (pass a GGUF path to bind model file weights)"
                .to_string(),
        ),
    };

    let smoke_res = if hw.simulated || gguf_path.is_some() {
        None
    } else {
        Some(verify_canonical_cpu_vulkan_smoke_vector())
    };

    let mut receipts = Vec::with_capacity(BackendParityLane::ALL.len());

    // Lane 1: SelfwareCpu
    {
        let cpu_rep = compute_reports
            .iter()
            .find(|r| r.kind == ComputeBackendKind::CpuSimd);
        let (hw_status, avail, summary, smoke_ok, sample, mut notes) = if hw.simulated {
            (
                HardwareVerificationStatus::UnprobedOnCurrentHost,
                BackendAvailability::Unavailable {
                    reason:
                        "simulated hardware profile active; live host CPU execution not claimed"
                            .to_string(),
                },
                format!("CPU ({}) [simulated]", hw.cpu_isa.label()),
                false,
                None,
                vec![
                    "SELFWARE_SIMULATE_HARDWARE_JSON active: marked UnprobedOnCurrentHost"
                        .to_string(),
                ],
            )
        } else if gguf_path.is_some() {
            match (
                cpu_rep,
                model_smoke_evals.get(&BackendParityLane::SelfwareCpu),
            ) {
                (Some(rep), Some(ModelSmokeEvalOutcome::Passed { sample, note, .. }))
                    if rep.available =>
                {
                    (
                        HardwareVerificationStatus::MeasuredOnHost,
                        BackendAvailability::Ready,
                        format!("{} ({})", rep.device_name, rep.compiler_pipeline),
                        true,
                        Some(sample.clone()),
                        vec![gguf_note.clone(), note.clone()],
                    )
                }
                (
                    Some(rep),
                    Some(ModelSmokeEvalOutcome::Failed {
                        reason,
                        failed_sample,
                        ..
                    }),
                ) => (
                    HardwareVerificationStatus::MeasuredOnHost,
                    BackendAvailability::Degraded {
                        reason: reason.clone(),
                    },
                    format!("{} ({})", rep.device_name, rep.compiler_pipeline),
                    false,
                    failed_sample.clone(),
                    vec![gguf_note.clone(), reason.clone()],
                ),
                (Some(rep), None) if rep.available => (
                    HardwareVerificationStatus::UnprobedOnCurrentHost,
                    BackendAvailability::Unavailable {
                        reason: "GGUF model smoke evaluation did not run on current host"
                            .to_string(),
                    },
                    format!("{} ({})", rep.device_name, rep.compiler_pipeline),
                    false,
                    None,
                    vec![
                        gguf_note.clone(),
                        "GGUF model smoke evaluation did not run on current host".to_string(),
                    ],
                ),
                (Some(rep), _) => (
                    HardwareVerificationStatus::MeasuredOnHost,
                    rep.availability(),
                    rep.device_name.clone(),
                    false,
                    None,
                    vec![rep.detail.clone()],
                ),
                (None, _) => (
                    HardwareVerificationStatus::UnprobedOnCurrentHost,
                    BackendAvailability::Unavailable {
                        reason: "CPU SIMD backend report not provided".to_string(),
                    },
                    "unprobed".to_string(),
                    false,
                    None,
                    Vec::new(),
                ),
            }
        } else {
            match (cpu_rep, &smoke_res) {
                (Some(rep), Some(Ok(smoke))) if rep.available => (
                    HardwareVerificationStatus::MeasuredOnHost,
                    BackendAvailability::Ready,
                    format!("{} ({})", rep.device_name, rep.compiler_pipeline),
                    true,
                    Some(GenerationOutputSample {
                        http_status: None,
                        exit_code: None,
                        completion_tokens: Some(smoke.token_ids.len()),
                        content: CANONICAL_KERNEL_SMOKE_MARKER.to_string(),
                        reasoning_content: None,
                        tool_calls: Vec::new(),
                    }),
                    vec![
                        gguf_note.clone(),
                        format!(
                            "verified deterministic in-process CPU kernel smoke vector token_ids={:?} marker={CANONICAL_KERNEL_SMOKE_MARKER:?}",
                            smoke.token_ids
                        ),
                    ],
                ),
                (Some(rep), Some(Err(err))) => (
                    HardwareVerificationStatus::MeasuredOnHost,
                    BackendAvailability::Degraded {
                        reason: format!("CPU smoke vector failed: {err}"),
                    },
                    rep.device_name.clone(),
                    false,
                    None,
                    vec![format!("CPU smoke parity failed: {err}")],
                ),
                (Some(rep), _) => (
                    HardwareVerificationStatus::MeasuredOnHost,
                    rep.availability(),
                    rep.device_name.clone(),
                    false,
                    None,
                    vec![rep.detail.clone()],
                ),
                (None, _) => (
                    HardwareVerificationStatus::UnprobedOnCurrentHost,
                    BackendAvailability::Unavailable {
                        reason: "CPU SIMD backend report not provided".to_string(),
                    },
                    "unprobed".to_string(),
                    false,
                    None,
                    Vec::new(),
                ),
            }
        };
        if !exe_measured {
            notes.push("current_exe SHA-256 fallback digest used".to_string());
        }
        receipts.push(BackendParityReceipt::try_build(
            BackendParityReceiptInput {
                lane: BackendParityLane::SelfwareCpu,
                gguf_sha256: bound_gguf_sha.clone(),
                served_model_id: bound_model_id.clone(),
                tokenizer_chat_template_revision: template_rev.clone(),
                prompt_utf8: DEFAULT_PARITY_SMOKE_PROMPT.to_string(),
                tool_schema_json: DEFAULT_PARITY_TOOL_SCHEMA_JSON.to_string(),
                context_length: 32_768,
                kv_precision: "q8_0".to_string(),
                prefix_cache_state: PrefixCacheState::StatelessCold,
                decoding_params,
                runtime_binary_sha256: selfware_bin_sha.clone(),
                hardware_verification_status: hw_status,
                availability: avail,
                device_summary: summary,
                cuda_device_ordinal: None,
                cuda_device_name: None,
                smoke_vector_verified: smoke_ok,
                output_sample: sample,
                notes,
            },
        )?);
    }

    // Lane 2: SelfwareCuda (NEVER fabricates physical RTX 5090 status on macOS/CPU hosts)
    {
        let cuda_reports: Vec<&ComputeBackendReport> = compute_reports
            .iter()
            .filter(|r| r.kind == ComputeBackendKind::NvidiaCuda)
            .collect();
        let requested_cuda_ord = match ComputeDevicePreference::try_resolve(None) {
            Ok(ComputeDevicePreference::CudaOrdinal(ord)) => Some(Ok(ord)),
            Ok(_) => None,
            Err(err) => Some(Err(err.to_string())),
        };
        let cuda_rep = match &requested_cuda_ord {
            Some(Ok(req_ord)) => {
                let req_u32 = u32::try_from(*req_ord).ok();
                if cuda_reports.iter().any(|r| r.device_ordinal.is_some()) {
                    cuda_reports
                        .iter()
                        .copied()
                        .find(|r| r.device_ordinal == req_u32)
                } else {
                    cuda_reports.get(*req_ord).copied()
                }
            }
            Some(Err(_)) => None,
            None => cuda_reports.iter().copied().max_by_key(|r| {
                (
                    r.available && r.parity_verified && !r.is_parity_skipped(),
                    r.available,
                    r.memory_bytes,
                    std::cmp::Reverse(r.device_ordinal.unwrap_or(0)),
                )
            }),
        };
        let cuda_skip_parity_env = std::env::var("SELFWARE_CUDA_SKIP_PARITY")
            .map(|v| v == "1" || v.eq_ignore_ascii_case("true"))
            .unwrap_or(false);
        let (hw_status, avail, summary, cuda_ord, cuda_name, smoke_ok, sample, notes) = if hw
            .simulated
        {
            (
                HardwareVerificationStatus::UnprobedOnCurrentHost,
                BackendAvailability::Unavailable {
                    reason:
                        "simulated hardware profile active; physical NVIDIA CUDA GPU was not probed on this host"
                            .to_string(),
                },
                "unprobed (simulated profile)".to_string(),
                None,
                None,
                false,
                None,
                vec![
                    "Physical CUDA / RTX 5090 verification cannot be claimed under simulation"
                        .to_string(),
                ],
            )
        } else if let Some(Err(bad_pref)) = requested_cuda_ord {
            (
                HardwareVerificationStatus::UnprobedOnCurrentHost,
                BackendAvailability::Unavailable {
                    reason: format!("invalid SELFWARE_ENGINE_DEVICE override: {bad_pref}"),
                },
                "invalid-device-override".to_string(),
                None,
                None,
                false,
                None,
                vec![bad_pref],
            )
        } else if let Some(req_ord) = requested_cuda_ord
            .as_ref()
            .and_then(|r| r.as_ref().ok().copied())
            .filter(|_| cuda_rep.is_none() && !cuda_reports.is_empty())
        {
            (
                HardwareVerificationStatus::MeasuredOnHost,
                BackendAvailability::Unavailable {
                    reason: format!(
                        "requested CUDA device ordinal {req_ord} (`cuda:{req_ord}`) is out of range ({} CUDA report(s) probed)",
                        cuda_reports.len()
                    ),
                },
                format!("cuda:{req_ord} (out of range)"),
                None,
                None,
                false,
                None,
                vec![format!(
                    "requested `cuda:{req_ord}` failed closed rather than falling back to `cuda:0`"
                )],
            )
        } else {
            match cuda_rep {
                Some(rep) => {
                    let ord = rep.device_ordinal.or_else(|| {
                        (rep.available || rep.availability().is_degraded()).then_some(0)
                    });
                    let dev_name = rep.hardware_device_name().map(str::to_string);
                    if rep.available
                        && (cuda_skip_parity_env || rep.is_parity_skipped() || !rep.parity_verified)
                    {
                        let reason = if cuda_skip_parity_env || rep.is_parity_skipped() {
                            "CUDA smoke parity gate bypassed via SELFWARE_CUDA_SKIP_PARITY=1; smoke vector not verified"
                                .to_string()
                        } else {
                            "CUDA numeric smoke parity not verified on current host (parity_verified=false)"
                                .to_string()
                        };
                        (
                            HardwareVerificationStatus::MeasuredOnHost,
                            BackendAvailability::Degraded { reason },
                            format!("{} ({})", rep.device_name, rep.compiler_pipeline),
                            ord,
                            dev_name,
                            false,
                            None,
                            vec![
                                rep.detail.clone(),
                                "CUDA smoke vector was skipped or unverified and cannot be reported Ready"
                                    .to_string(),
                            ],
                        )
                    } else if rep.available && rep.parity_verified {
                        if gguf_path.is_some() {
                            match model_smoke_evals.get(&BackendParityLane::SelfwareCuda) {
                                Some(ModelSmokeEvalOutcome::Passed {
                                    sample,
                                    cuda_device_ordinal,
                                    cuda_device_name,
                                    note,
                                }) => (
                                    HardwareVerificationStatus::MeasuredOnHost,
                                    BackendAvailability::Ready,
                                    format!("{} ({})", rep.device_name, rep.compiler_pipeline),
                                    cuda_device_ordinal.or(ord),
                                    cuda_device_name.clone().or(dev_name),
                                    true,
                                    Some(sample.clone()),
                                    vec![gguf_note.clone(), note.clone()],
                                ),
                                Some(ModelSmokeEvalOutcome::Failed {
                                    reason,
                                    failed_sample,
                                    cuda_device_ordinal,
                                    cuda_device_name,
                                }) => (
                                    HardwareVerificationStatus::MeasuredOnHost,
                                    BackendAvailability::Degraded {
                                        reason: reason.clone(),
                                    },
                                    format!("{} ({})", rep.device_name, rep.compiler_pipeline),
                                    cuda_device_ordinal.or(ord),
                                    cuda_device_name.clone().or(dev_name),
                                    false,
                                    failed_sample.clone(),
                                    vec![gguf_note.clone(), reason.clone()],
                                ),
                                None => (
                                    HardwareVerificationStatus::UnprobedOnCurrentHost,
                                    BackendAvailability::Unavailable {
                                        reason:
                                            "GGUF model smoke evaluation did not run on current host"
                                                .to_string(),
                                    },
                                    format!("{} ({})", rep.device_name, rep.compiler_pipeline),
                                    ord,
                                    dev_name,
                                    false,
                                    None,
                                    vec![
                                        gguf_note.clone(),
                                        "GGUF model smoke evaluation did not run on current host"
                                            .to_string(),
                                    ],
                                ),
                            }
                        } else {
                            (
                                HardwareVerificationStatus::MeasuredOnHost,
                                BackendAvailability::Degraded {
                                    reason: "CUDA kernel DMA parity probe passed, but no GGUF token-generation smoke vector ran on CUDA (pass --gguf to verify CUDA model generation)"
                                        .to_string(),
                                },
                                format!("{} ({})", rep.device_name, rep.compiler_pipeline),
                                ord,
                                dev_name,
                                false,
                                None,
                                vec![
                                    gguf_note.clone(),
                                    "Stream-0 DMA ordering and in-process CPU-vs-CUDA kernel parity gate passed on host, but no token-generation smoke vector ran without --gguf"
                                        .to_string(),
                                ],
                            )
                        }
                    } else {
                        let av = rep.availability();
                        let status = if av.is_degraded() {
                            HardwareVerificationStatus::MeasuredOnHost
                        } else {
                            HardwareVerificationStatus::UnprobedOnCurrentHost
                        };
                        (
                            status,
                            av,
                            rep.device_name.clone(),
                            if status == HardwareVerificationStatus::MeasuredOnHost {
                                ord
                            } else {
                                None
                            },
                            if status == HardwareVerificationStatus::MeasuredOnHost {
                                dev_name
                            } else {
                                None
                            },
                            false,
                            None,
                            vec![
                                rep.detail.clone(),
                                "Physical NVIDIA CUDA hardware verification requires live CUDA GPU execution on host"
                                    .to_string(),
                            ],
                        )
                    }
                }
                None => (
                    HardwareVerificationStatus::UnprobedOnCurrentHost,
                    BackendAvailability::Unavailable {
                        reason: "NVIDIA CUDA backend was not probed on current host".to_string(),
                    },
                    "unprobed".to_string(),
                    None,
                    None,
                    false,
                    None,
                    vec![
                        "Physical NVIDIA CUDA hardware verification requires live CUDA GPU execution on host"
                            .to_string(),
                    ],
                ),
            }
        };
        receipts.push(BackendParityReceipt::try_build(
            BackendParityReceiptInput {
                lane: BackendParityLane::SelfwareCuda,
                gguf_sha256: bound_gguf_sha.clone(),
                served_model_id: bound_model_id.clone(),
                tokenizer_chat_template_revision: template_rev.clone(),
                prompt_utf8: DEFAULT_PARITY_SMOKE_PROMPT.to_string(),
                tool_schema_json: DEFAULT_PARITY_TOOL_SCHEMA_JSON.to_string(),
                context_length: 32_768,
                kv_precision: "q8_0".to_string(),
                prefix_cache_state: PrefixCacheState::StatelessCold,
                decoding_params,
                runtime_binary_sha256: selfware_bin_sha.clone(),
                hardware_verification_status: hw_status,
                availability: avail,
                device_summary: summary,
                cuda_device_ordinal: cuda_ord,
                cuda_device_name: cuda_name,
                smoke_vector_verified: smoke_ok,
                output_sample: sample,
                notes,
            },
        )?);
    }

    // Lane 3: SelfwareVulkan
    {
        let vk_rep = compute_reports
            .iter()
            .find(|r| r.kind == ComputeBackendKind::Vulkan);
        let vk_skip_parity_env = std::env::var("SELFWARE_VULKAN_SKIP_PARITY")
            .map(|v| v == "1" || v.eq_ignore_ascii_case("true"))
            .unwrap_or(false);
        let vk_live_smoke = !vk_skip_parity_env
            && smoke_res
                .as_ref()
                .and_then(|r| r.as_ref().ok())
                .is_some_and(|s| s.vulkan_live_matched);
        let (hw_status, avail, summary, smoke_ok, sample, notes) = if hw.simulated {
            (
                HardwareVerificationStatus::UnprobedOnCurrentHost,
                BackendAvailability::Unavailable {
                    reason:
                        "simulated hardware profile active; physical Vulkan 1.1+ GPU was not probed"
                            .to_string(),
                },
                "unprobed (simulated profile)".to_string(),
                false,
                None,
                Vec::new(),
            )
        } else if gguf_path.is_some() {
            match (
                vk_rep,
                model_smoke_evals.get(&BackendParityLane::SelfwareVulkan),
            ) {
                (Some(rep), _) if rep.available && (vk_skip_parity_env || rep.is_parity_skipped()) => (
                    HardwareVerificationStatus::MeasuredOnHost,
                    BackendAvailability::Degraded {
                        reason:
                            "Vulkan SPIR-V parity gate bypassed; GGUF smoke evaluation not verified"
                                .to_string(),
                    },
                    format!("{} ({})", rep.device_name, rep.compiler_pipeline),
                    false,
                    None,
                    vec![rep.detail.clone()],
                ),
                (Some(rep), Some(ModelSmokeEvalOutcome::Passed { sample, note, .. }))
                    if rep.available && rep.parity_verified =>
                {
                    (
                        HardwareVerificationStatus::MeasuredOnHost,
                        BackendAvailability::Ready,
                        format!("{} ({})", rep.device_name, rep.compiler_pipeline),
                        true,
                        Some(sample.clone()),
                        vec![gguf_note.clone(), note.clone()],
                    )
                }
                (
                    Some(rep),
                    Some(ModelSmokeEvalOutcome::Failed {
                        reason,
                        failed_sample,
                        ..
                    }),
                ) => (
                    HardwareVerificationStatus::MeasuredOnHost,
                    BackendAvailability::Degraded {
                        reason: reason.clone(),
                    },
                    format!("{} ({})", rep.device_name, rep.compiler_pipeline),
                    false,
                    failed_sample.clone(),
                    vec![gguf_note.clone(), reason.clone()],
                ),
                (Some(rep), None) if rep.available => (
                    HardwareVerificationStatus::UnprobedOnCurrentHost,
                    BackendAvailability::Unavailable {
                        reason: "GGUF model smoke evaluation did not run on current host"
                            .to_string(),
                    },
                    format!("{} ({})", rep.device_name, rep.compiler_pipeline),
                    false,
                    None,
                    vec![
                        gguf_note.clone(),
                        "GGUF model smoke evaluation did not run on current host".to_string(),
                    ],
                ),
                (Some(rep), _) => {
                    let av = rep.availability();
                    let status = if av.is_degraded() {
                        HardwareVerificationStatus::MeasuredOnHost
                    } else {
                        HardwareVerificationStatus::UnprobedOnCurrentHost
                    };
                    (
                        status,
                        av,
                        rep.device_name.clone(),
                        false,
                        None,
                        vec![rep.detail.clone()],
                    )
                }
                (None, _) => (
                    HardwareVerificationStatus::UnprobedOnCurrentHost,
                    BackendAvailability::Unavailable {
                        reason: "Vulkan 1.1+ compute GPU unavailable on current host".to_string(),
                    },
                    "unprobed".to_string(),
                    false,
                    None,
                    Vec::new(),
                ),
            }
        } else {
            match vk_rep {
                Some(rep)
                    if rep.available
                        && !rep.is_parity_skipped()
                        && rep.parity_verified
                        && vk_live_smoke =>
                {
                    let tok_count = smoke_res
                        .as_ref()
                        .and_then(|r| r.as_ref().ok())
                        .map_or(2, |s| s.token_ids.len());
                    (
                        HardwareVerificationStatus::MeasuredOnHost,
                        BackendAvailability::Ready,
                        format!("{} ({})", rep.device_name, rep.compiler_pipeline),
                        true,
                        Some(GenerationOutputSample {
                            http_status: None,
                            exit_code: None,
                            completion_tokens: Some(tok_count),
                            content: CANONICAL_KERNEL_SMOKE_MARKER.to_string(),
                            reasoning_content: None,
                            tool_calls: Vec::new(),
                        }),
                        vec![
                            gguf_note.clone(),
                            "Vulkan 1.1+ SPIR-V compute device probed (canonical_smoke_matched=true)"
                                .to_string(),
                        ],
                    )
                }
                Some(rep) if rep.available => (
                    HardwareVerificationStatus::MeasuredOnHost,
                    BackendAvailability::Degraded {
                        reason:
                            "Vulkan 1.1+ device detected, but live SPIR-V canonical smoke vector match did not pass"
                                .to_string(),
                    },
                    format!("{} ({})", rep.device_name, rep.compiler_pipeline),
                    false,
                    None,
                    vec![
                        rep.detail.clone(),
                        "Vulkan 1.1+ SPIR-V compute device probed (canonical_smoke_matched=false)"
                            .to_string(),
                    ],
                ),
                Some(rep) => {
                    let av = rep.availability();
                    let status = if av.is_degraded() {
                        HardwareVerificationStatus::MeasuredOnHost
                    } else {
                        HardwareVerificationStatus::UnprobedOnCurrentHost
                    };
                    (
                        status,
                        av,
                        rep.device_name.clone(),
                        false,
                        None,
                        vec![rep.detail.clone()],
                    )
                }
                None => (
                    HardwareVerificationStatus::UnprobedOnCurrentHost,
                    BackendAvailability::Unavailable {
                        reason: "Vulkan 1.1+ compute GPU unavailable on current host".to_string(),
                    },
                    "unprobed".to_string(),
                    false,
                    None,
                    Vec::new(),
                ),
            }
        };
        receipts.push(BackendParityReceipt::try_build(
            BackendParityReceiptInput {
                lane: BackendParityLane::SelfwareVulkan,
                gguf_sha256: bound_gguf_sha.clone(),
                served_model_id: bound_model_id.clone(),
                tokenizer_chat_template_revision: template_rev.clone(),
                prompt_utf8: DEFAULT_PARITY_SMOKE_PROMPT.to_string(),
                tool_schema_json: DEFAULT_PARITY_TOOL_SCHEMA_JSON.to_string(),
                context_length: 32_768,
                kv_precision: "q8_0".to_string(),
                prefix_cache_state: PrefixCacheState::StatelessCold,
                decoding_params,
                runtime_binary_sha256: selfware_bin_sha.clone(),
                hardware_verification_status: hw_status,
                availability: avail,
                device_summary: summary,
                cuda_device_ordinal: None,
                cuda_device_name: None,
                smoke_vector_verified: smoke_ok,
                output_sample: sample,
                notes,
            },
        )?);
    }

    // Lane 4: UpstreamCpuOrCuda (`llama-server` b12859+)
    {
        let (bin_sha, installed_on_host, pack_desc) = resolve_catalog_or_installed_pack_sha256(
            RuntimeFamily::LlamaUpstream,
            hw,
            installed_upstream_llama,
        );
        let (hw_status, avail) = if installed_on_host && !hw.simulated {
            (
                HardwareVerificationStatus::UnprobedOnCurrentHost,
                BackendAvailability::Unavailable {
                    reason: format!(
                        "upstream `llama-server` binary digest verified on disk, but smoke vector was not executed live ({pack_desc})"
                    ),
                },
            )
        } else {
            (
                HardwareVerificationStatus::UnprobedOnCurrentHost,
                BackendAvailability::Unavailable {
                    reason: format!(
                        "upstream `llama-server` binary not probed live in this session ({pack_desc})"
                    ),
                },
            )
        };
        receipts.push(BackendParityReceipt::try_build(
            BackendParityReceiptInput {
                lane: BackendParityLane::UpstreamCpuOrCuda,
                gguf_sha256: bound_gguf_sha.clone(),
                served_model_id: bound_model_id.clone(),
                tokenizer_chat_template_revision: template_rev.clone(),
                prompt_utf8: DEFAULT_PARITY_SMOKE_PROMPT.to_string(),
                tool_schema_json: DEFAULT_PARITY_TOOL_SCHEMA_JSON.to_string(),
                context_length: 32_768,
                kv_precision: "q8_0".to_string(),
                prefix_cache_state: PrefixCacheState::StatelessCold,
                decoding_params,
                runtime_binary_sha256: bin_sha,
                hardware_verification_status: hw_status,
                availability: avail,
                device_summary: pack_desc,
                cuda_device_ordinal: None,
                cuda_device_name: None,
                smoke_vector_verified: false,
                output_sample: None,
                notes: vec![
                    "Pinned upstream `ggml-org/llama.cpp` b12859 reference lane (CPU / CUDA)"
                        .to_string(),
                ],
            },
        )?);
    }

    // Lane 5: PrismRuntime (`PrismML-Eng/llama.cpp` for `PTQ1_0` Ternary-Bonsai-2.5-27B)
    {
        let (bin_sha, installed_on_host, pack_desc) = resolve_catalog_or_installed_pack_sha256(
            RuntimeFamily::LlamaPrism,
            hw,
            installed_prism_llama,
        );
        let bonsai_gguf_sha = if gguf_path.is_some() {
            bound_gguf_sha.clone()
        } else {
            sha256_hex(b"ternary-bonsai-2.5-27b-ptq1_0-prism-hadamard-reference-spec-v1")
        };
        let bonsai_model_id = if gguf_path.is_some() {
            bound_model_id.clone()
        } else {
            "ternary-bonsai-2.5-27b-ptq1".to_string()
        };
        let (hw_status, avail) = if installed_on_host && !hw.simulated {
            (
                HardwareVerificationStatus::UnprobedOnCurrentHost,
                BackendAvailability::Unavailable {
                    reason: format!(
                        "PrismML `PTQ1_0` runtime binary digest verified on disk, but smoke vector was not executed live ({pack_desc})"
                    ),
                },
            )
        } else {
            (
                HardwareVerificationStatus::UnprobedOnCurrentHost,
                BackendAvailability::Unavailable {
                    reason: format!(
                        "PrismML `PTQ1_0` runtime binary not probed live in this session ({pack_desc})"
                    ),
                },
            )
        };
        receipts.push(BackendParityReceipt::try_build(BackendParityReceiptInput {
            lane: BackendParityLane::PrismRuntime,
            gguf_sha256: bonsai_gguf_sha,
            served_model_id: bonsai_model_id,
            tokenizer_chat_template_revision: template_rev,
            prompt_utf8: DEFAULT_PARITY_SMOKE_PROMPT.to_string(),
            tool_schema_json: DEFAULT_PARITY_TOOL_SCHEMA_JSON.to_string(),
            context_length: 32_768,
            kv_precision: "q8_0".to_string(),
            prefix_cache_state: PrefixCacheState::StatelessCold,
            decoding_params,
            runtime_binary_sha256: bin_sha,
            hardware_verification_status: hw_status,
            availability: avail,
            device_summary: pack_desc,
            cuda_device_ordinal: None,
            cuda_device_name: None,
            smoke_vector_verified: false,
            output_sample: None,
            notes: vec![
                "Pinned `PrismML-Eng/llama.cpp` prism-b12232-f702476 lane for PTQ1_0 (ID 143) Ternary-Bonsai-2.5-27B"
                    .to_string(),
            ],
        })?);
    }

    let measured_lanes_count = receipts
        .iter()
        .filter(|r| r.hardware_verification_status == HardwareVerificationStatus::MeasuredOnHost)
        .count();
    let ready_verified_lanes_count = receipts
        .iter()
        .filter(|r| r.availability.is_ready() && r.smoke_vector_verified)
        .count();
    let degraded_lanes_count = receipts
        .iter()
        .filter(|r| r.availability.is_degraded())
        .count();

    Ok(BackendParityMatrixReport {
        schema_version: "selfware.backend_parity_matrix.v1".to_string(),
        host_os: std::env::consts::OS.to_string(),
        host_arch: std::env::consts::ARCH.to_string(),
        simulated_hardware: hw.simulated,
        selfware_binary_sha256: selfware_bin_sha,
        measured_lanes_count,
        ready_verified_lanes_count,
        degraded_lanes_count,
        receipts,
    })
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::engine::compute_backend::probe_cpu_simd_backend_with_override;
    use crate::engine::hardware_probe::{GpuDevice, GpuVendor};
    use crate::engine::quant_kernels::CpuIsa;

    #[test]
    fn prompt_utf8_binding_accepts_clean_unicode_and_rejects_mojibake_and_bad_bytes() {
        let (sha, len) = bind_prompt_utf8("What is the weather in Café, Paris, France? 🌍")
            .expect("clean UTF-8");
        assert!(is_valid_sha256_hex(&sha));
        assert_eq!(len, "What is the weather in Café, Paris, France? 🌍".len());

        // Rejects empty prompt
        assert!(matches!(
            bind_prompt_utf8(""),
            Err(PromptEncodingError::EmptyPrompt)
        ));

        // Rejects raw invalid UTF-8 byte sequence
        assert!(matches!(
            bind_prompt_utf8_bytes(&[0xFF, 0xFE, 0x41]),
            Err(PromptEncodingError::InvalidUtf8 { .. })
        ));

        // Rejects U+FFFD replacement char & NUL byte & C1 control bytes
        assert!(matches!(
            bind_prompt_utf8("endpoint_url: http://localhost\u{FFFD}/v1"),
            Err(PromptEncodingError::ReplacementOrControlChar { .. })
        ));
        assert!(matches!(
            bind_prompt_utf8("bad\0nul"),
            Err(PromptEncodingError::ReplacementOrControlChar { .. })
        ));
        assert!(matches!(
            bind_prompt_utf8("double-encoded Euro: \u{00E2}\u{0082}\u{00AC}"),
            Err(PromptEncodingError::ReplacementOrControlChar { .. })
        ));

        // Rejects Windows CP1252 / Latin-1 UTF-8 mojibake sequences
        for bad_mojibake in [
            "What is the weather in CafÃ©?",
            "Read endpoint_url â€” http://127.0.0.1:8000",
            "Quote â€œParisâ€\u{9d}",
            "ï»¿BOM mojibake",
        ] {
            let err = bind_prompt_utf8(bad_mojibake)
                .expect_err("CP1252/Latin-1 UTF-8 mojibake must fail closed");
            assert!(
                matches!(
                    err,
                    PromptEncodingError::Utf8MojibakeDetected { .. }
                        | PromptEncodingError::ReplacementOrControlChar { .. }
                ),
                "unexpected error for `{bad_mojibake}`: {err:?}"
            );
        }
    }

    #[test]
    fn validate_generation_output_catches_all_four_runtime_failure_classes_on_http_200() {
        // Positive baseline: clean answer on HTTP 200
        let clean = GenerationOutputSample {
            http_status: Some(200),
            exit_code: Some(0),
            completion_tokens: Some(2),
            content: "391".to_string(),
            reasoning_content: Some("17 * 23 = 340 + 51 = 391".to_string()),
            tool_calls: Vec::new(),
        };
        assert_eq!(validate_generation_output(&clean), Ok(()));

        // Positive baseline: clean structured tool call with empty prose content
        let clean_tool = GenerationOutputSample {
            http_status: Some(200),
            exit_code: Some(0),
            completion_tokens: Some(14),
            content: String::new(),
            reasoning_content: Some("Read bench.txt first.".to_string()),
            tool_calls: vec![GenerationOutputToolCall {
                name: "file_read".to_string(),
                arguments: r#"{"path":"bench.txt"}"#.to_string(),
            }],
        };
        assert_eq!(validate_generation_output(&clean_tool), Ok(()));

        // Class 1: Windows 0.9.24 CUDA failure (`completion_tokens: 0, content: ""` on HTTP 200)
        let zero_tok = GenerationOutputSample {
            http_status: Some(200),
            exit_code: Some(0),
            completion_tokens: Some(0),
            content: String::new(),
            reasoning_content: None,
            tool_calls: Vec::new(),
        };
        assert!(matches!(
            validate_generation_output(&zero_tok),
            Err(GenerationValidityError::ZeroTokenGeneration {
                http_status: Some(200),
                completion_tokens: Some(0),
                ..
            })
        ));

        // Empty content + empty tool_calls even if completion_tokens > 0 (e.g. hidden reasoning exhausted)
        let reasoning_only_empty = GenerationOutputSample {
            http_status: Some(200),
            exit_code: Some(0),
            completion_tokens: Some(64),
            content: "   \n  ".to_string(),
            reasoning_content: Some("long unfinished thought".to_string()),
            tool_calls: Vec::new(),
        };
        assert!(matches!(
            validate_generation_output(&reasoning_only_empty),
            Err(GenerationValidityError::ZeroTokenGeneration { .. })
        ));

        // Class 2: Malformed tool calls (unclosed tags, truncated JSON args, or `HTTP 422` echoed)
        for bad_content in [
            "<tool_call>{\"name\":\"file_read\",\"arguments\":{\"path\":\"a.rs\"}",
            "<start_function_call>call:file_read{path:<escape>README.md",
            "<function=file_read>{\"path\":\"Cargo.toml\"",
            "<|content_invoke_tool_json|>{\"name\":\"file_read\"",
            "HTTP 422",
            "HTTP 422 (tool_choice_unsatisfied: model abstained)",
        ] {
            let sample = GenerationOutputSample {
                http_status: Some(200),
                exit_code: Some(0),
                completion_tokens: Some(9),
                content: bad_content.to_string(),
                reasoning_content: None,
                tool_calls: Vec::new(),
            };
            assert!(
                matches!(
                    validate_generation_output(&sample),
                    Err(GenerationValidityError::MalformedToolCall { .. })
                ),
                "expected MalformedToolCall for `{bad_content}`"
            );
        }

        let truncated_args_call = GenerationOutputSample {
            http_status: Some(200),
            exit_code: Some(0),
            completion_tokens: Some(8),
            content: String::new(),
            reasoning_content: None,
            tool_calls: vec![GenerationOutputToolCall {
                name: "file_read".to_string(),
                arguments: r#"{"path":"bench.txt""#.to_string(),
            }],
        };
        assert!(matches!(
            validate_generation_output(&truncated_args_call),
            Err(GenerationValidityError::MalformedToolCall { .. })
        ));

        // Class 3: Exposed reasoning markup (Windows LFM3 `17 * 23 = 391</think>391` & `<|thought|>`)
        for leaked in [
            "17 * 23 = 391</think>391",
            "<think>step 1</think>391",
            "<|thought|>internal plan\nSELFWARE_BENCH_OK",
            "<|content_thought|>thinking...",
            "<|channel>thought\nplan<channel|>391",
        ] {
            let sample = GenerationOutputSample {
                http_status: Some(200),
                exit_code: Some(0),
                completion_tokens: Some(12),
                content: leaked.to_string(),
                reasoning_content: None,
                tool_calls: Vec::new(),
            };
            assert!(
                matches!(
                    validate_generation_output(&sample),
                    Err(GenerationValidityError::ExposedReasoningMarkup { .. })
                ),
                "expected ExposedReasoningMarkup for `{leaked}`"
            );
        }

        // Exposed reasoning inside tool arguments must also fail closed!
        let leaked_in_tool = GenerationOutputSample {
            http_status: Some(200),
            exit_code: Some(0),
            completion_tokens: Some(12),
            content: String::new(),
            reasoning_content: None,
            tool_calls: vec![GenerationOutputToolCall {
                name: "file_write".to_string(),
                arguments: r#"{"path":"a.txt","content":"hello</think>world"}"#.to_string(),
            }],
        };
        assert!(matches!(
            validate_generation_output(&leaked_in_tool),
            Err(GenerationValidityError::ExposedReasoningMarkup { .. })
        ));

        // Class 4: Corrupted token output (\u{FFFD}, NUL, CUDA "单纯" marker, degenerate repetition)
        for corrupted in [
            "Answer: \u{FFFD}\u{FFFD}",
            "Answer: \x00corrupt",
            "单纯单纯单纯",
            &"SAVED ".repeat(20),
            &"ab".repeat(25),
        ] {
            let sample = GenerationOutputSample {
                http_status: Some(200),
                exit_code: Some(0),
                completion_tokens: Some(24),
                content: corrupted.to_string(),
                reasoning_content: None,
                tool_calls: Vec::new(),
            };
            assert!(
                matches!(
                    validate_generation_output(&sample),
                    Err(GenerationValidityError::CorruptedTokenOutput { .. })
                ),
                "expected CorruptedTokenOutput for `{corrupted}`"
            );
        }
    }

    #[test]
    fn five_lane_parity_matrix_binds_cryptographic_fields_and_never_fabricates_rtx5090_under_simulation(
    ) {
        // 1. Simulated RTX 5090 profile MUST mark all 5 lanes `UnprobedOnCurrentHost` and `smoke_vector_verified == false`.
        let sim_rtx5090 = HardwareProfile {
            os: "windows".to_string(),
            arch: "x86_64".to_string(),
            cpu_brand: "AMD Ryzen 9 9950X".to_string(),
            cpu_cores: 32,
            cpu_isa: CpuIsa::X86Avx512Vnni,
            ram_total_mb: 65_536,
            ram_available_mb: 49_152,
            ram_available_measured: false,
            gpus: vec![GpuDevice {
                vendor: GpuVendor::Nvidia,
                name: "NVIDIA GeForce RTX 5090".to_string(),
                vram_total_mb: 32_768,
                vram_free_mb: 30_000,
                vram_free_measured: false,
                unified_memory: false,
                arch_tag: Some("sm_120".to_string()),
            }],
            cuda_driver_version: Some((12, 8)),
            vulkan_available: true,
            metal_tensor_disable_quirk: false,
            metal_working_set_mb: None,
            disk_available_mb: Some(512_000),
            simulated: true,
            probed_in_process: false,
        };
        let sim_matrix =
            build_backend_parity_matrix_from_probes(&sim_rtx5090, &[], None, None, None)
                .expect("simulated matrix");
        assert!(sim_matrix.simulated_hardware);
        assert_eq!(sim_matrix.receipts.len(), 5);
        assert_eq!(sim_matrix.measured_lanes_count, 0);
        assert_eq!(sim_matrix.ready_verified_lanes_count, 0);
        let lanes: Vec<BackendParityLane> = sim_matrix.receipts.iter().map(|r| r.lane).collect();
        assert_eq!(lanes, BackendParityLane::ALL);
        for receipt in &sim_matrix.receipts {
            assert_eq!(
                receipt.hardware_verification_status,
                HardwareVerificationStatus::UnprobedOnCurrentHost,
                "simulated RTX 5090 profile must NEVER claim MeasuredOnHost on lane {:?}",
                receipt.lane
            );
            assert!(!receipt.smoke_vector_verified);
            assert!(is_valid_sha256_hex(&receipt.gguf_sha256));
            assert!(is_valid_sha256_hex(
                &receipt.tokenizer_chat_template_revision
            ));
            assert!(is_valid_sha256_hex(&receipt.prompt_utf8_sha256));
            assert_eq!(
                receipt.prompt_utf8_byte_len,
                DEFAULT_PARITY_SMOKE_PROMPT.len()
            );
            assert!(is_valid_sha256_hex(&receipt.tool_schema_sha256));
            assert!(is_valid_sha256_hex(&receipt.runtime_binary_sha256));
            assert!(is_valid_sha256_hex(&receipt.receipt_binding_sha256));
        }

        // 2. Live host CPU probe + degraded CUDA probe:
        //    - SelfwareCpu is MeasuredOnHost + Ready + smoke_vector_verified + output_valid == Some(true)
        //    - SelfwareCuda with failed smoke parity is MeasuredOnHost + Degraded + !smoke_vector_verified
        //    - Input equivalence holds across SelfwareCpu, SelfwareCuda, SelfwareVulkan, and UpstreamCpuOrCuda!
        let live_hw = HardwareProfile {
            simulated: false,
            probed_in_process: true,
            ..sim_rtx5090
        };
        let cpu_report = probe_cpu_simd_backend_with_override(None);
        let degraded_cuda_report = ComputeBackendReport {
            kind: ComputeBackendKind::NvidiaCuda,
            available: false,
            device_name: "NVIDIA GeForce RTX 5090".to_string(),
            device_ordinal: Some(0),
            parity_verified: false,
            parity_skipped: false,
            compiler_pipeline: "nvrtc-jit+ptx-8.7 (sm_120)".to_string(),
            unified_memory: false,
            memory_bytes: 30 * 1024 * 1024 * 1024,
            simd_width: 32,
            detail: "[degraded] cuda:0 NVIDIA GeForce RTX 5090 failed CPU-vs-CUDA smoke parity gate: zero tokens".to_string(),
        };
        let live_matrix = build_backend_parity_matrix_from_probes(
            &live_hw,
            &[cpu_report, degraded_cuda_report],
            None,
            None,
            None,
        )
        .expect("live + degraded CUDA matrix");
        assert_eq!(live_matrix.receipts.len(), 5);
        assert_eq!(live_matrix.degraded_lanes_count, 1);

        let cpu_row = &live_matrix.receipts[0];
        assert_eq!(cpu_row.lane, BackendParityLane::SelfwareCpu);
        assert_eq!(
            cpu_row.hardware_verification_status,
            HardwareVerificationStatus::MeasuredOnHost
        );
        assert_eq!(cpu_row.availability, BackendAvailability::Ready);
        assert!(cpu_row.smoke_vector_verified);
        assert_eq!(cpu_row.output_valid, Some(true));

        let cuda_row = &live_matrix.receipts[1];
        assert_eq!(cuda_row.lane, BackendParityLane::SelfwareCuda);
        assert_eq!(
            cuda_row.hardware_verification_status,
            HardwareVerificationStatus::MeasuredOnHost
        );
        assert!(cuda_row.availability.is_degraded());
        assert!(!cuda_row.smoke_vector_verified);
        assert_eq!(cuda_row.cuda_device_ordinal, Some(0));
        assert_eq!(
            cuda_row.cuda_device_name.as_deref(),
            Some("NVIDIA GeForce RTX 5090")
        );
        assert_eq!(cpu_row.cuda_device_ordinal, None);
        assert_eq!(cpu_row.cuda_device_name, None);

        let vk_row = &live_matrix.receipts[2];
        assert_eq!(vk_row.lane, BackendParityLane::SelfwareVulkan);
        assert_eq!(
            vk_row.hardware_verification_status,
            HardwareVerificationStatus::UnprobedOnCurrentHost
        );

        let upstream_row = &live_matrix.receipts[3];
        assert_eq!(upstream_row.lane, BackendParityLane::UpstreamCpuOrCuda);
        assert_eq!(cpu_row.verify_input_equivalence(cuda_row), Ok(()));
        assert_eq!(cpu_row.verify_input_equivalence(vk_row), Ok(()));
        assert_eq!(cpu_row.verify_input_equivalence(upstream_row), Ok(()));

        let prism_row = &live_matrix.receipts[4];
        assert_eq!(prism_row.lane, BackendParityLane::PrismRuntime);
        assert_eq!(prism_row.served_model_id, "ternary-bonsai-2.5-27b-ptq1");
        assert!(cpu_row.verify_input_equivalence(prism_row).is_err());

        // Warm prefix cache state round-trips and changes binding digest deterministically.
        let warm_row = BackendParityReceipt::try_build(BackendParityReceiptInput {
            lane: BackendParityLane::SelfwareCpu,
            gguf_sha256: cpu_row.gguf_sha256.clone(),
            served_model_id: cpu_row.served_model_id.clone(),
            tokenizer_chat_template_revision: cpu_row.tokenizer_chat_template_revision.clone(),
            prompt_utf8: DEFAULT_PARITY_SMOKE_PROMPT.to_string(),
            tool_schema_json: DEFAULT_PARITY_TOOL_SCHEMA_JSON.to_string(),
            context_length: 32_768,
            kv_precision: "q8_0".to_string(),
            prefix_cache_state: PrefixCacheState::WarmReusedTokens(1920),
            decoding_params: ParityDecodingParams::default(),
            runtime_binary_sha256: cpu_row.runtime_binary_sha256.clone(),
            hardware_verification_status: HardwareVerificationStatus::MeasuredOnHost,
            availability: BackendAvailability::Ready,
            device_summary: "CPU".to_string(),
            cuda_device_ordinal: None,
            cuda_device_name: None,
            smoke_vector_verified: true,
            output_sample: None,
            notes: Vec::new(),
        })
        .expect("warm receipt");
        assert_ne!(
            warm_row.receipt_binding_sha256,
            cpu_row.receipt_binding_sha256
        );
        assert!(cpu_row.verify_input_equivalence(&warm_row).is_err());

        // 3. Honest-status invariants:
        //    - `BackendAvailability::Ready` with `smoke_vector_verified: false` is rejected by `try_build`.
        //    - Installed digest-checked upstream `llama-server` / Prism binaries stay `Unavailable` + `!smoke_vector_verified`.
        //    - `SelfwareVulkan` with `rep.available == true` and failed live smoke match is `Degraded` (never `Ready`).
        //    - `SELFWARE_CUDA_SKIP_PARITY=1` marks CUDA `Degraded` with `smoke_vector_verified == false` (never forces true).
        let unverified_ready_err = BackendParityReceipt::try_build(BackendParityReceiptInput {
            lane: BackendParityLane::UpstreamCpuOrCuda,
            gguf_sha256: cpu_row.gguf_sha256.clone(),
            served_model_id: cpu_row.served_model_id.clone(),
            tokenizer_chat_template_revision: cpu_row.tokenizer_chat_template_revision.clone(),
            prompt_utf8: DEFAULT_PARITY_SMOKE_PROMPT.to_string(),
            tool_schema_json: DEFAULT_PARITY_TOOL_SCHEMA_JSON.to_string(),
            context_length: 32_768,
            kv_precision: "q8_0".to_string(),
            prefix_cache_state: PrefixCacheState::StatelessCold,
            decoding_params: ParityDecodingParams::default(),
            runtime_binary_sha256: cpu_row.runtime_binary_sha256.clone(),
            hardware_verification_status: HardwareVerificationStatus::MeasuredOnHost,
            availability: BackendAvailability::Ready,
            device_summary: "llama-server".to_string(),
            cuda_device_ordinal: None,
            cuda_device_name: None,
            smoke_vector_verified: false,
            output_sample: None,
            notes: Vec::new(),
        })
        .expect_err("Ready without smoke_vector_verified=true must fail closed");
        assert!(
            unverified_ready_err
                .to_string()
                .contains("requires MeasuredOnHost and smoke_vector_verified=true"),
            "{unverified_ready_err}"
        );

        let tmp = tempfile::tempdir().unwrap();
        let fake_upstream = tmp.path().join("llama-server");
        let fake_prism = tmp.path().join("prism-llama-server");
        std::fs::write(&fake_upstream, b"fake-upstream-llama-binary").unwrap();
        std::fs::write(&fake_prism, b"fake-prism-llama-binary").unwrap();

        let skip_cuda_report = ComputeBackendReport {
            kind: ComputeBackendKind::NvidiaCuda,
            available: true,
            device_name: "cuda:1 — NVIDIA GeForce RTX 5090".to_string(),
            device_ordinal: Some(1),
            parity_verified: false,
            parity_skipped: true,
            compiler_pipeline: "nvrtc-jit+ptx-8.7 (sm_120)".to_string(),
            unified_memory: false,
            memory_bytes: 30 * 1024 * 1024 * 1024,
            simd_width: 32,
            detail: "cuda:1 NVIDIA GeForce RTX 5090 (sm_120, 170 SMs, dp4a=true, nvrtc=true, parity_skipped=true)".to_string(),
        };
        let vk_avail_report = ComputeBackendReport {
            kind: ComputeBackendKind::Vulkan,
            available: true,
            device_name: "Vulkan Test GPU".to_string(),
            device_ordinal: Some(0),
            parity_verified: false,
            parity_skipped: false,
            compiler_pipeline: "spirv-1.3".to_string(),
            unified_memory: false,
            memory_bytes: 8 * 1024 * 1024 * 1024,
            simd_width: 32,
            detail: "vulkan:0 Vulkan Test GPU".to_string(),
        };
        let matrix_honesty = build_backend_parity_matrix_from_probes(
            &live_hw,
            &[
                probe_cpu_simd_backend_with_override(None),
                skip_cuda_report,
                vk_avail_report,
            ],
            None,
            Some(&fake_upstream),
            Some(&fake_prism),
        )
        .expect("honesty matrix");

        let cuda_skip_row = &matrix_honesty.receipts[1];
        assert!(
            cuda_skip_row.availability.is_degraded(),
            "SELFWARE_CUDA_SKIP_PARITY must mark CUDA Degraded, got {:?}",
            cuda_skip_row.availability
        );
        assert!(
            !cuda_skip_row.smoke_vector_verified,
            "SELFWARE_CUDA_SKIP_PARITY must never force smoke_vector_verified=true"
        );
        assert_eq!(cuda_skip_row.cuda_device_ordinal, Some(1));
        assert_eq!(
            cuda_skip_row.cuda_device_name.as_deref(),
            Some("NVIDIA GeForce RTX 5090")
        );

        let vk_check_row = &matrix_honesty.receipts[2];
        if !vk_check_row.smoke_vector_verified {
            assert!(
                vk_check_row.availability.is_degraded(),
                "Vulkan without passing live smoke match must be Degraded, got {:?}",
                vk_check_row.availability
            );
        }

        for ext_lane_idx in [3usize, 4usize] {
            let ext_row = &matrix_honesty.receipts[ext_lane_idx];
            assert!(!ext_row.smoke_vector_verified);
            assert!(
                !ext_row.availability.is_ready(),
                "digest-checked external binary on lane {:?} with smoke_vector_verified=false must not be Ready",
                ext_row.lane
            );
            assert_eq!(
                ext_row.hardware_verification_status,
                HardwareVerificationStatus::UnprobedOnCurrentHost
            );
        }
    }

    #[test]
    fn gguf_model_parity_never_claims_ready_when_model_smoke_eval_did_not_run_or_failed_and_kernel_probes_omit_http_200_and_391(
    ) {
        let live_hw = HardwareProfile {
            os: std::env::consts::OS.to_string(),
            arch: std::env::consts::ARCH.to_string(),
            cpu_brand: "Host CPU".to_string(),
            cpu_cores: 8,
            cpu_isa: CpuIsa::Scalar,
            ram_total_mb: 32_768,
            ram_available_mb: 24_576,
            ram_available_measured: true,
            gpus: Vec::new(),
            cuda_driver_version: None,
            vulkan_available: false,
            metal_tensor_disable_quirk: false,
            metal_working_set_mb: None,
            disk_available_mb: Some(100_000),
            simulated: false,
            probed_in_process: true,
        };
        let cpu_rep = probe_cpu_simd_backend_with_override(None);
        let cuda_verified_rep = ComputeBackendReport {
            kind: ComputeBackendKind::NvidiaCuda,
            available: true,
            device_name: "cuda:0 — NVIDIA GeForce RTX 5090".to_string(),
            device_ordinal: Some(0),
            parity_verified: true,
            parity_skipped: false,
            compiler_pipeline: "nvrtc-jit+ptx-8.7 (sm_120)".to_string(),
            unified_memory: false,
            memory_bytes: 31 * 1024 * 1024 * 1024,
            simd_width: 32,
            detail: "cuda:0 NVIDIA GeForce RTX 5090".to_string(),
        };

        // 1. Kernel-only matrix (`gguf_path == None`) uses `CANONICAL_KERNEL_SMOKE_MARKER`
        //    ("SELFWARE_SMOKE_OK") with `http_status: None` (never synthesizing `"391"` or HTTP 200).
        let kernel_matrix = build_backend_parity_matrix_from_probes(
            &live_hw,
            &[cpu_rep.clone(), cuda_verified_rep.clone()],
            None,
            None,
            None,
        )
        .expect("kernel parity matrix");
        for row in &kernel_matrix.receipts {
            assert!(
                !row.notes.iter().any(|n| n.contains("\"391\"")),
                "kernel-only probe notes must not claim arithmetic prompt completion `391`: {:?}",
                row.notes
            );
        }
        assert_eq!(kernel_matrix.receipts[0].output_valid, Some(true));
        assert!(
            !kernel_matrix.receipts[1].smoke_vector_verified,
            "kernel-only CUDA probe without --gguf must not fabricate a 1-token smoke sample"
        );
        assert_eq!(kernel_matrix.receipts[1].output_valid, None);
        assert!(kernel_matrix.receipts[1].availability.is_degraded());

        // 2. Probe-only builder with `Some(&dummy_gguf)` (no GGUF smoke eval executed):
        //    MUST set `smoke_vector_verified == false`, `ready_verified_lanes_count == 0`,
        //    and `Unavailable` ("GGUF model smoke evaluation did not run on current host"),
        //    NEVER `BackendAvailability::Ready`!
        let tmp = tempfile::tempdir().unwrap();
        let dummy_gguf = tmp.path().join("unevaluated_dummy.gguf");
        std::fs::write(&dummy_gguf, b"NOT_A_VALID_RUNNABLE_GGUF_PAYLOAD").unwrap();
        let expected_sha = sha256_file_hex(&dummy_gguf).unwrap();

        let unprobed_gguf_matrix = build_backend_parity_matrix_from_probes(
            &live_hw,
            &[cpu_rep, cuda_verified_rep],
            Some(&dummy_gguf),
            None,
            None,
        )
        .expect("unevaluated gguf probe matrix");
        assert_eq!(unprobed_gguf_matrix.ready_verified_lanes_count, 0);
        for row in &unprobed_gguf_matrix.receipts {
            assert_eq!(row.gguf_sha256, expected_sha);
            assert!(
                !row.availability.is_ready(),
                "unevaluated GGUF must never report Ready on lane {:?}: {:?}",
                row.lane,
                row.availability
            );
            assert!(
                !row.smoke_vector_verified,
                "unevaluated GGUF must never set smoke_vector_verified=true on lane {:?}",
                row.lane
            );
            assert_eq!(row.output_valid, None);
        }
        assert!(
            unprobed_gguf_matrix.receipts[0]
                .availability
                .reason()
                .is_some_and(|r| r.contains("GGUF model smoke evaluation did not run")),
            "expected honest unevaluated reason, got {:?}",
            unprobed_gguf_matrix.receipts[0].availability
        );

        // 3. Live `build_host_backend_parity_matrix(Some(&dummy_gguf), ...)` attempts real GGUF
        //    smoke evaluation, catches preflight/load failure, and marks `SelfwareCpu` `Degraded`
        //    (`smoke_vector_verified == false`, `ready_verified_lanes_count == 0`, NEVER `Ready`
        //    or `"verified ready on current host"` in rendered CLI table!).
        let _env = crate::test_support::EnvGuard::capture(&[
            "SELFWARE_FORCE_ISA",
            "SELFWARE_SIMULATE_HARDWARE_JSON",
            "SELFWARE_CUDA_SKIP_PARITY",
            "SELFWARE_VULKAN_SKIP_PARITY",
            "SELFWARE_ENGINE_DEVICE",
        ]);
        let live_dummy_matrix = build_host_backend_parity_matrix(Some(&dummy_gguf), None, None)
            .expect("host matrix on dummy gguf");
        assert_eq!(live_dummy_matrix.ready_verified_lanes_count, 0);
        for row in &live_dummy_matrix.receipts {
            assert!(!row.availability.is_ready());
            assert!(!row.smoke_vector_verified);
        }
        if !live_dummy_matrix.simulated_hardware {
            assert!(
                live_dummy_matrix.receipts[0].availability.is_degraded(),
                "failed GGUF smoke eval on SelfwareCpu must be Degraded, got {:?}",
                live_dummy_matrix.receipts[0].availability
            );
        }
        let rendered = crate::cli::engine_cmd::render_engine_parity_text(&live_dummy_matrix);
        assert!(
            !rendered.contains(" READY "),
            "failed/unrun GGUF parity table must never render READY:\n{rendered}"
        );
        assert!(
            !rendered.contains("verified ready on current host"),
            "failed/unrun GGUF parity table must never render `verified ready on current host`:\n{rendered}"
        );
    }
}
