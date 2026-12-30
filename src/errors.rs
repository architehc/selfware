use std::path::PathBuf;
use thiserror::Error;

/// The central error type for the Selfware system.
///
/// This hierarchy enables programmatic recovery and unified error handling
/// across agent, API, tools, and safety layers.
#[derive(Error, Debug)]
pub enum SelfwareError {
    #[error("Agent error: {0}")]
    Agent(#[from] AgentError),

    #[error("API error: {0}")]
    Api(#[from] ApiError),

    #[error("Tool error: {0}")]
    Tool(#[from] ToolError),

    #[error("Shell error: {0}")]
    Shell(#[from] ShellError),

    #[error("Safety error: {0}")]
    Safety(#[from] SafetyError),

    #[error("Session error: {0}")]
    Session(#[from] SessionError),

    #[error("Resource error: {0}")]
    Resource(#[from] ResourceError),

    #[error("Configuration error: {0}")]
    Config(String),

    #[error("Internal error: {0}")]
    Internal(String),

    #[error("IO error: {0}")]
    Io(#[from] std::io::Error),

    #[error("Operation interrupted by user or shutdown signal")]
    Interrupted,

    #[error(transparent)]
    Other(#[from] anyhow::Error),
}

impl From<serde_json::Error> for SelfwareError {
    fn from(e: serde_json::Error) -> Self {
        SelfwareError::Internal(format!("JSON error: {}", e))
    }
}

impl From<url::ParseError> for SelfwareError {
    fn from(e: url::ParseError) -> Self {
        SelfwareError::Internal(format!("URL parse error: {}", e))
    }
}

impl From<glob::PatternError> for SelfwareError {
    fn from(e: glob::PatternError) -> Self {
        SelfwareError::Safety(SafetyError::Internal(format!(
            "Invalid glob pattern: {}",
            e
        )))
    }
}

#[derive(Error, Debug)]
pub enum AgentError {
    #[error("Tool '{tool_name}' requires confirmation but running in non-interactive mode, so nobody can approve it; the call was not executed and the run stopped. Re-run with `-m auto-edit` (auto-approves file edits) or `-m yolo` (auto-approves all tools), or run interactively.")]
    ConfirmationRequired { tool_name: String },

    #[error("Interactive command '{command}' requires a TTY terminal on stdin.")]
    InteractiveTerminalRequired { command: String },

    #[error("Iteration limit reached ({limit})")]
    IterationLimit { limit: usize },

    #[error("Step timeout after {seconds} seconds")]
    StepTimeout { seconds: u64 },

    #[error("Invalid state transition from {from} to {to}")]
    InvalidStateTransition { from: String, to: String },

    #[error("Task cancelled by user")]
    Cancelled,

    #[error("Task terminated by system signal ({0})")]
    Terminated(String),

    #[error("Task cancelled: {0}")]
    CancelledWithReason(String),

    #[error("Missing system prompt")]
    MissingSystemPrompt,

    #[error("Agent loop panicked: {0}")]
    Panic(String),

    #[error("Task failed: {message}")]
    TaskFailed { message: String },

    #[error(
        "MutationRequiredNoChanges: task required file changes, but finished after {turns} turn(s) with 0 mutations ({reason})"
    )]
    MutationRequiredNoChanges { turns: usize, reason: String },

    #[error("ExplicitEditContractViolation: {reason}")]
    EditContractViolation { reason: String },

    #[error("Visual assertion failed: {description}. Expected: {expected}, Got: {actual}. Recovery hint: {recovery_hint}")]
    VisualAssertionFailed {
        description: String,
        expected: String,
        actual: String,
        recovery_hint: String,
    },

    #[error("Visual verification error: {0}")]
    VisualVerificationError(String),

    #[error("Visual stuck loop detected: same screen and failed action repeated {count} times. Recovery: {recovery_hint}")]
    VisualStuckLoop {
        count: usize,
        recovery_hint: String,
        last_screenshot: PathBuf,
    },
}

#[derive(Error, Debug)]
pub enum ApiError {
    #[error("API Request timed out")]
    Timeout,

    #[error("Rate limit exceeded. Retry after {retry_after_secs:?} seconds")]
    RateLimit { retry_after_secs: Option<u64> },

    #[error("Authentication failed: {0}")]
    Authentication(String),

    #[error("API returned status {status}: {message}")]
    HttpStatus { status: u16, message: String },

    #[error("Failed to parse API response: {0}")]
    Parse(String),

    #[error("Network error: {0}")]
    Network(String),

    /// A shutdown signal (Ctrl-C / SIGTERM / timeout) arrived while a
    /// provider call was in flight. Not a network failure: the run ends as
    /// interrupted/terminated (`RunEnd::classify_error`, exit 130/143) and is
    /// never retried. These used to be `Network("Shutdown requested …")`, so
    /// Ctrl-C during the planning stream read "outcome: failed", exit 4
    /// (live, 0.9.2).
    #[error("Shutdown requested: {0}")]
    ShutdownRequested(String),

    #[error("Model not found: {0}")]
    ModelNotFound(String),

    #[error("Context overflow: {0}")]
    ContextOverflow(String),

    /// The completion budget was consumed entirely by hidden reasoning:
    /// `finish_reason=length` with an empty answer and a non-empty reasoning
    /// trace. Measured with hosted GLM 5.3 (2026-08-23): unbounded reasoning
    /// ate a 16k budget and returned zero answer content. Recovery: lower
    /// reasoning effort or raise max_tokens.
    ///
    /// `retry` records the bounded recovery that already ran (or why none
    /// could): e.g. `"retried once with reasoning_effort xhigh -> medium, also
    /// exhausted"`. `None` means no retry was attempted yet — the agent's main
    /// turn uses that to decide whether its one step-down retry is still
    /// available. It is part of the message so a failed run names the retry.
    #[error(
        "completion budget exhausted by hidden reasoning ({reasoning_chars} reasoning chars, empty answer, finish_reason=length{}) — lower reasoning effort or raise max_tokens",
        reasoning_retry_note(.retry)
    )]
    ReasoningBudgetExhausted {
        reasoning_chars: usize,
        retry: Option<String>,
    },

    /// The stream terminated having produced nothing at all: no content, no
    /// reasoning, no tool calls, and no `finish_reason` — and the caller did
    /// not cancel. Distinct from `ReasoningBudgetExhausted`, which produces a
    /// full reasoning trace and an explicit `finish_reason=length`.
    ///
    /// Measured against SGLang/qwen38-flash-next (2026-09-12): a prompt the
    /// server rejects with a clean HTTP 400 when non-streamed instead yields
    /// an empty SSE stream with no error. Sixteen concurrent requests all
    /// "succeeded" and returned nothing. Treating this as a valid completion
    /// hands the agent an empty turn, which it answers by nudging the model to
    /// try again — pushing more tokens at a backend that is already refusing.
    #[error(
        "stream produced no content, reasoning, tool calls or finish_reason —          the provider closed it without completing (not a cancellation)"
    )]
    EmptyStream,

    /// A call COMPLETED but burned a long wall-clock time and returned
    /// nothing usable: empty content on every choice, no tool calls, no
    /// reasoning trace. Measured in the 2026-09-22 long-task e2e: a 7-minute
    /// xhigh-reasoning call returned zero content tokens. Distinct from
    /// `ReasoningBudgetExhausted` (a reasoning trace + `finish_reason=length`
    /// is present there) and from `EmptyStream` (the streaming shape). The
    /// elapsed time is named so a latency-dominated run is reported honestly
    /// instead of silently retrying an empty turn.
    #[error(
        "LLM call returned zero content after {elapsed_ms}ms (empty content, no tool calls, no reasoning) — the provider burned the wait without producing output"
    )]
    ZeroContentLongCall { elapsed_ms: u64 },

    /// A (streamed) call COMPLETED after a long wall-clock time and produced
    /// ONLY a reasoning trace: no answer content, no tool calls, and a
    /// `finish_reason` other than `length` (that shape is
    /// `ReasoningBudgetExhausted`). The reasoning-bearing sibling of
    /// `ZeroContentLongCall`, named separately so the report never claims
    /// "no reasoning" when the model did think — it just never answered.
    #[error(
        "LLM call returned reasoning only after {elapsed_ms}ms ({reasoning_chars} reasoning chars, empty answer, no tool calls) — the provider burned the wait without producing a deliverable"
    )]
    ReasoningOnlyLongCall {
        elapsed_ms: u64,
        reasoning_chars: usize,
    },

    #[error("Invalid token usage from API: {0}")]
    InvalidUsage(String),

    #[error(
        "API response failed prompt-floor verification: effective_prompt_tokens ({effective_prompt_tokens}) < expected_floor ({expected_floor})"
    )]
    PromptFloorViolation {
        effective_prompt_tokens: usize,
        expected_floor: usize,
    },

    /// A reverse proxy / tunnel between the client and the model server cut
    /// the request at its own timeout and answered 502/503/504 itself (ngrok
    /// `ERR_NGROK_3004` at exactly 300 s, measured 2026-09-24). The backend
    /// never learned the client gave up: every cut request kept generating
    /// server-side for 20–34 min. Distinct from a transient 503 so the retry
    /// loop does not re-send the identical long request into the same cut
    /// (kvstore_nat lost 1200 s to four such 503s on one audit call).
    #[error(
        "gateway timeout: HTTP {status} after {elapsed_secs}s — a proxy/tunnel cut the request \
         (the backend may still be generating it): {detail}"
    )]
    GatewayTimeout {
        status: u16,
        elapsed_secs: u64,
        detail: String,
    },
}

#[derive(Error, Debug)]
pub enum ToolError {
    #[error("Tool '{name}' failed: {message}")]
    Execution { name: String, message: String },

    #[error("Tool '{name}' not found")]
    NotFound { name: String },

    #[error("Invalid tool call for '{name}': {message}")]
    InvalidToolCall { name: String, message: String },

    #[error("Invalid arguments for tool '{name}': {message}")]
    InvalidArguments { name: String, message: String },

    #[error("Tool execution timed out")]
    Timeout,

    // File-specific errors
    #[error("File not found: {path}")]
    FileNotFound { path: String },

    #[error("Path is a directory, not a file: {path}")]
    PathIsDirectory { path: String },

    #[error("File too large to read: {size} bytes (limit: {limit} bytes)")]
    FileTooLarge { size: u64, limit: u64 },

    #[error("Content too large to write: {size} bytes (limit: {limit} bytes)")]
    WriteTooLarge { size: usize, limit: usize },

    #[error("old_str not found in file")]
    EditStringNotFound,

    #[error("old_str matches {count} times, expected exactly 1")]
    EditStringMultiple { count: usize },

    #[error("old_str and new_str are identical — this is a no-op edit")]
    EditNoOp,

    #[error("Rust syntax validation failed for {path}: {message}")]
    InvalidRustSyntax { path: String, message: String },

    #[error("Test mode only valid for test fixtures, got: {path}")]
    TestModeInvalidPath { path: String },

    #[error("Test fixture not found or not in allowed directory: {path}")]
    TestFixtureNotFound { path: String },

    #[error("File {path} changed on disk since you last read it. Re-read the file and try again.")]
    FileStale { path: String },
}

#[derive(Error, Debug)]
pub enum ShellError {
    #[error("Invalid working directory '{path}': {reason}")]
    InvalidCwd { path: String, reason: String },
}

#[derive(Error, Debug)]
pub enum SafetyError {
    #[error("Fail-closed killswitch active: {reason}")]
    KillswitchActive { reason: String },

    // Path validation errors
    #[error("Path blocked by safety policy: {path}")]
    BlockedPath { path: String },

    #[error("Path traversal attempt detected: {path}")]
    PathTraversal { path: String },

    #[error("Path contains null bytes")]
    PathNullBytes,

    #[error("Path contains suspicious Unicode character: {character} (U+{codepoint:04X}) - possible homoglyph bypass attempt")]
    PathSuspiciousUnicode { character: String, codepoint: u32 },

    #[error(
        "Path component '{component}' contains suspicious mix of ASCII and non-ASCII characters"
    )]
    PathSuspiciousMix { component: String },

    #[error("Path contains encoding-evasion sequence: {reason}")]
    PathInvalidEncoding { reason: String },

    #[error(
        "Path not in allowed list: {path} (outside [safety] allowed_paths; add a matching glob there to allow it)"
    )]
    PathNotAllowed { path: String },

    #[error("Path '{path}' is outside working directory and no allowed_paths configured")]
    PathOutsideWorkspace { path: String },

    #[error("Failed to canonicalize path safely: {path}")]
    PathCanonicalizationFailed { path: String },

    #[error("Path matches denied pattern: {pattern}")]
    PathDeniedPattern { pattern: String },

    #[error("Access to protected system path is not allowed: {path}")]
    PathProtectedSystem { path: String },

    // Symlink validation errors
    #[error("Symlink loop detected: {path}")]
    SymlinkLoop { path: String },

    #[error("Symlink points to protected system path: {symlink} -> {target}")]
    SymlinkProtectedTarget { symlink: String, target: String },

    #[error("Symlink chain too deep (possible attack): {path}")]
    SymlinkChainTooDeep { path: String },

    // Command validation errors
    #[error("Dangerous command blocked: {command} (reason: {reason})")]
    BlockedCommand { command: String, reason: String },

    #[error(
        "Tool '{tool}': tool already executed (side effects occurred); output withheld by post-tool guardrail: {reason}"
    )]
    PostToolOutputWithheld { tool: String, reason: String },

    #[error("Dangerous command blocked: {description}")]
    DangerousCommandPattern { description: String },

    #[error("Dangerous command blocked: base64-encoded command execution")]
    BlockedBase64Command,

    #[error("Dangerous command blocked: hex-encoded command execution")]
    BlockedHexCommand,

    #[error("Dangerous command blocked: encoded command execution")]
    BlockedEncodedCommand,

    #[error("Dangerous command blocked: environment variable injection detected")]
    BlockedEnvInjection,

    // Git safety errors
    #[error("Force push is blocked for safety. Use --no-force or confirm manually")]
    BlockedForcePush,

    #[error("Push to protected branch '{branch}' is blocked by the safety checker (protected_branches: {protected:?})")]
    BlockedProtectedBranchPush {
        branch: String,
        protected: Vec<String>,
    },

    // Tool registration errors
    #[error("Unregistered tool '{tool}' blocked by safety checker. Register it in checker.rs to allow execution")]
    UnregisteredTool { tool: String },

    // Secret detection errors
    #[error("Potential secret detected in content: {finding}")]
    SecretDetected { finding: String },

    // Container security errors
    #[error("Dangerous container volume mount blocked: {mount} (mounts sensitive SSH material)")]
    ContainerSshMount { mount: String },

    #[error(
        "Dangerous container volume mount blocked: {mount} (mounts host credential directory)"
    )]
    ContainerCredentialMount { mount: String },

    #[error(
        "Dangerous container volume mount blocked: {mount} (mounts system directory {directory})"
    )]
    ContainerSystemMount { mount: String, directory: String },

    // Network policy errors
    #[error("Blocked request: only http/https schemes are allowed (got {scheme})")]
    BlockedUrlScheme { scheme: String },

    #[error("Blocked request to cloud metadata endpoint: {host}")]
    BlockedCloudMetadata { host: String },

    #[error("Blocked request to encoded cloud metadata endpoint (bypass attempt)")]
    BlockedEncodedMetadata,

    #[error("Blocked request to link-local address range (169.254.x.x)")]
    BlockedLinkLocal,

    #[error("Blocked request to private network address: {ip}")]
    BlockedPrivateNetwork { ip: String },

    #[error("Blocked URL containing shell substitution (potential exfiltration channel)")]
    BlockedUrlShellSubstitution,

    #[error("Suspicious browser eval blocked: potential data exfiltration")]
    BlockedBrowserEval,

    #[error("Network policy violation: {reason}")]
    NetworkPolicyViolation { reason: String },

    // General confirmation
    #[error("Action requires manual confirmation: {action}")]
    ConfirmationRequired { action: String },

    // Internal errors (for wrapping lower-level errors)
    #[error("Internal safety error: {0}")]
    Internal(String),
}

#[derive(Error, Debug)]
pub enum SessionError {
    #[error("Failed to save checkpoint: {0}")]
    CheckpointSave(String),

    #[error("Failed to load checkpoint: {0}")]
    CheckpointLoad(String),

    #[error("Storage error at {path}: {message}")]
    Storage { path: PathBuf, message: String },

    #[error("Session history corrupted: {0}")]
    HistoryCorrupted(String),
}

pub type Result<T> = std::result::Result<T, SelfwareError>;

impl AgentError {
    /// The typed cancellation error for a given shutdown cause.
    ///
    /// SIGTERM (including `timeout(1)` killing the process) is `Terminated`
    /// (exit 143), the internal run timeout is `CancelledWithReason("timeout")`,
    /// and only a genuine user interrupt — or a cancel token tripped with no
    /// process-wide shutdown latched (e.g. a supervisor cancel) — is the bare
    /// `Cancelled` ("Task cancelled by user"). Every site that aborts because
    /// of the shutdown latch must go through this so a signal-killed run is
    /// never misreported as a user cancellation.
    pub fn from_shutdown_reason(reason: Option<crate::ShutdownReason>) -> Self {
        match reason {
            Some(crate::ShutdownReason::SignalTerminate) => {
                AgentError::Terminated("SIGTERM".to_string())
            }
            Some(crate::ShutdownReason::Timeout) => {
                AgentError::CancelledWithReason("timeout".to_string())
            }
            Some(crate::ShutdownReason::UserInterrupt) | None => AgentError::Cancelled,
        }
    }

    /// [`from_shutdown_reason`](Self::from_shutdown_reason) for the
    /// process-wide shutdown latch as it stands right now.
    pub fn for_current_shutdown() -> Self {
        Self::from_shutdown_reason(crate::shutdown_reason())
    }
}

/// Provider error-body markers for "the prompt does not fit the model's
/// context window". Lower-case substrings; the body is lower-cased first.
///
/// - OpenAI / DeepSeek / OpenRouter / vLLM / Mistral: `context_length_exceeded`,
///   "This model's maximum context length is N tokens",
///   "Please reduce the length of the messages", "exceeds the context window"
/// - SGLang: "... is longer than the model's context length (N tokens)"
/// - llama.cpp: `exceed_context_size_error`, "the request exceeds the
///   available context size"
/// - Ollama: "input length exceeds maximum context length"
/// - Anthropic-style: "prompt is too long: N tokens > M maximum",
///   `request_too_large`
/// - TGI: "`inputs` tokens + `max_new_tokens` must be <= N"
/// - Gemini-style: "input token count (N) exceeds the maximum number of tokens"
const CONTEXT_OVERFLOW_BODY_MARKERS: &[&str] = &[
    "context_length_exceeded",
    "maximum context length",
    "max context length",
    "model's context length",
    "exceeds the context window",
    "exceeds the model's context window",
    "context window exceeded",
    "exceed_context_size_error",
    "exceeds the available context size",
    "reduce the length of the messages",
    "prompt is too long",
    "prompt too long",
    "request_too_large",
    "`inputs` tokens + `max_new_tokens`",
    "input token count",
];

/// True when an HTTP error response from a provider says the request did not
/// fit the model's context window — a condition context COMPRESSION can fix,
/// unlike a genuine bad request (invalid model, malformed payload, auth).
///
/// Only client-error statuses qualify: 400 / 413 / 422 with a recognised
/// body marker, or a bare 413 (Payload Too Large — for a chat-completions
/// request the only oversized part is the prompt). 401/403/404/429 are never
/// context overflow regardless of body text.
pub fn is_provider_context_overflow(status: u16, body: &str) -> bool {
    match status {
        413 => true,
        400 | 422 => {
            let lower = body.to_lowercase();
            CONTEXT_OVERFLOW_BODY_MARKERS
                .iter()
                .any(|marker| lower.contains(marker))
        }
        _ => false,
    }
}

/// Extract an [`ApiError`] from a cause, whether stored directly or wrapped in
/// [`SelfwareError::Api`].
pub fn as_api_error<'a>(cause: &'a (dyn std::error::Error + 'static)) -> Option<&'a ApiError> {
    cause
        .downcast_ref::<ApiError>()
        .or_else(|| match cause.downcast_ref::<SelfwareError>() {
            Some(SelfwareError::Api(api_err)) => Some(api_err),
            _ => None,
        })
}

/// Extract an [`AgentError`] from a cause, whether stored directly or wrapped
/// in [`SelfwareError::Agent`].
pub fn as_agent_error<'a>(cause: &'a (dyn std::error::Error + 'static)) -> Option<&'a AgentError> {
    cause
        .downcast_ref::<AgentError>()
        .or_else(|| match cause.downcast_ref::<SelfwareError>() {
            Some(SelfwareError::Agent(agent_err)) => Some(agent_err),
            _ => None,
        })
}

/// True when the error chain carries a context-window overflow: the typed
/// [`ApiError::ContextOverflow`] (client pre-flight or classified provider
/// response), or an un-reclassified `HttpStatus` whose body names one.
pub fn is_context_overflow_error(e: &anyhow::Error) -> bool {
    e.chain().any(|cause| match as_api_error(cause) {
        Some(ApiError::ContextOverflow(_)) => true,
        Some(ApiError::HttpStatus { status, message }) => {
            is_provider_context_overflow(*status, message)
        }
        _ => false,
    })
}

/// True when the error chain carries a proxy/tunnel gateway timeout
/// ([`ApiError::GatewayTimeout`], e.g. ngrok `ERR_NGROK_3004` cutting a silent
/// connection after 300s).
pub fn is_gateway_timeout_error(e: &anyhow::Error) -> bool {
    e.chain()
        .any(|cause| matches!(as_api_error(cause), Some(ApiError::GatewayTimeout { .. })))
}

/// True when the error chain carries a per-call wall-time cap stop
/// ([`crate::api::client::CallTimeBudgetExceeded`], i.e. `CALL_TIME_CAP`).
pub fn is_call_time_budget_error(e: &anyhow::Error) -> bool {
    e.chain()
        .any(|cause| cause.is::<crate::api::client::CallTimeBudgetExceeded>())
}

/// True when a streamed response produced SSE chunks (`content`, `reasoning`,
/// or `tool_calls`) and was then cut mid-stream before reaching `[DONE]` or
/// `finish_reason`. Because SSE streaming already worked on this call, falling
/// back to a non-streaming request is counterproductive (and on proxy tunnels
/// like ngrok will sit silent until the 300s gateway cut).
pub fn is_stream_truncated_error(e: &anyhow::Error) -> bool {
    e.chain().any(|cause| match as_api_error(cause) {
        Some(ApiError::Parse(msg)) => {
            msg.contains("stream ended before an accepted terminal indication")
        }
        _ => false,
    })
}

/// Check if an anyhow error is a confirmation-required error (fatal in non-interactive mode)
pub fn is_confirmation_error(e: &anyhow::Error) -> bool {
    // Walk the whole cause chain: anyhow::Context-wrapped errors hide the
    // ConfirmationRequired underneath, and only the outermost layer downcasts.
    e.chain().any(|cause| {
        matches!(
            as_agent_error(cause),
            Some(
                AgentError::ConfirmationRequired { .. }
                    | AgentError::InteractiveTerminalRequired { .. }
            )
        )
    })
}

/// Alias for [`is_confirmation_error`] (`AgentError::ConfirmationRequired` in cause chain).
pub fn is_confirmation_required_error(e: &anyhow::Error) -> bool {
    is_confirmation_error(e)
}

/// True when `e`'s cause chain carries a user/signal cancellation (`Cancelled`, `Terminated`,
/// `CancelledWithReason`, or `ApiError::ShutdownRequested`).
pub fn is_cancelled_error(e: &anyhow::Error) -> bool {
    e.chain().any(|cause| {
        matches!(
            as_agent_error(cause),
            Some(
                AgentError::Cancelled
                    | AgentError::Terminated(_)
                    | AgentError::CancelledWithReason(_)
            )
        ) || matches!(as_api_error(cause), Some(ApiError::ShutdownRequested(_)))
    })
}

/// Downcast a cause in an `anyhow::Error` chain to [`SafetyError`] (direct or inside [`SelfwareError::Safety`]).
pub fn as_safety_error<'a>(
    cause: &'a (dyn std::error::Error + 'static),
) -> Option<&'a SafetyError> {
    cause
        .downcast_ref::<SafetyError>()
        .or_else(|| match cause.downcast_ref::<SelfwareError>() {
            Some(SelfwareError::Safety(safety_err)) => Some(safety_err),
            _ => None,
        })
}

/// The tool named by a [`AgentError::ConfirmationRequired`] anywhere in
/// `e`'s cause chain.
pub fn confirmation_required_tool(e: &anyhow::Error) -> Option<String> {
    e.chain().find_map(|cause| match as_agent_error(cause) {
        Some(AgentError::ConfirmationRequired { tool_name }) => Some(tool_name.clone()),
        Some(AgentError::InteractiveTerminalRequired { command }) => Some(command.clone()),
        _ => None,
    })
}

/// Construct an [`anyhow::Error`] backed by [`AgentError::ConfirmationRequired`]
/// (`exit 6`) while preserving an actionable human context message on `{err}` and `{err:#}`.
pub fn confirmation_required_with_context(
    action: impl Into<String>,
    message: impl Into<String>,
) -> anyhow::Error {
    anyhow::Error::new(AgentError::ConfirmationRequired {
        tool_name: action.into(),
    })
    .context(message.into())
}

/// Construct an [`anyhow::Error`] backed by [`AgentError::InteractiveTerminalRequired`]
/// (`exit 6`, recognized by [`is_confirmation_error`]) without emitting misleading
/// `-m auto-edit` / `-m yolo` agent-tool boilerplate for interactive CLI wizards.
pub fn interactive_terminal_required_with_context(
    command: impl Into<String>,
    message: impl Into<String>,
) -> anyhow::Error {
    anyhow::Error::new(AgentError::InteractiveTerminalRequired {
        command: command.into(),
    })
    .context(message.into())
}

/// Check if an anyhow error is a "no action" error (agent failed to take action after multiple prompts)
/// These are fatal errors - the agent is stuck in a loop describing intent without executing.
pub fn is_no_action_error(e: &anyhow::Error) -> bool {
    for cause in e.chain() {
        if let Some(AgentError::TaskFailed { message }) = as_agent_error(cause) {
            if message.contains("failed to take action after") {
                return true;
            }
        }
    }

    // Check the error message chain directly
    let error_string = format!("{e:#}");
    error_string.contains("failed to take action after")
        || error_string.contains("Agent failed to take action")
}

/// True when `e`'s cause chain carries [`AgentError::MutationRequiredNoChanges`].
pub fn is_mutation_required_no_changes_error(e: &anyhow::Error) -> bool {
    as_mutation_required_no_changes(e).is_some()
}

/// Extract `(turns, reason)` from [`AgentError::MutationRequiredNoChanges`] anywhere in `e`'s cause chain.
pub fn as_mutation_required_no_changes(e: &anyhow::Error) -> Option<(usize, &str)> {
    e.chain().find_map(|cause| match as_agent_error(cause) {
        Some(AgentError::MutationRequiredNoChanges { turns, reason }) => {
            Some((*turns, reason.as_str()))
        }
        _ => None,
    })
}

/// True when `e`'s cause chain carries [`AgentError::EditContractViolation`].
pub fn is_edit_contract_violation_error(e: &anyhow::Error) -> bool {
    as_edit_contract_violation(e).is_some()
}

/// Extract `reason` from [`AgentError::EditContractViolation`] anywhere in `e`'s cause chain.
pub fn as_edit_contract_violation(e: &anyhow::Error) -> Option<&str> {
    e.chain().find_map(|cause| match as_agent_error(cause) {
        Some(AgentError::EditContractViolation { reason }) => Some(reason.as_str()),
        _ => None,
    })
}

/// True when an error string describes a turn, step, call, or task wall-clock timeout.
pub fn is_timeout_error_text(msg: &str) -> bool {
    let lower = msg.to_ascii_lowercase();
    lower.contains("wall-clock timeout")
        || lower.contains("wall-clock time budget")
        || lower.contains("step timeout")
        || lower.contains("per-call time cap exceeded")
        || lower.contains("agent.max_call_secs")
        || lower.contains("task cancelled by timeout")
        || lower.contains("task cancelled: timeout")
        || lower.contains("task deadline exceeded")
        || lower.contains("task timeout exceeded")
        || lower.contains("api request timed out")
        || lower.contains("gateway timeout:")
        || lower.contains("tool execution timed out")
        || lower.starts_with("timeout:")
        || lower.starts_with("call_time_cap:")
}

/// True when `e`'s cause chain carries a typed or canonical step/turn/call/task timeout.
pub fn is_timeout_error_chain(e: &anyhow::Error) -> bool {
    for cause in e.chain() {
        if cause.is::<crate::api::client::WallClockBudgetExceeded>()
            || cause.is::<crate::api::client::CallTimeBudgetExceeded>()
        {
            return true;
        }
        match as_agent_error(cause) {
            Some(AgentError::StepTimeout { .. }) => return true,
            Some(AgentError::CancelledWithReason(reason))
                if reason.to_ascii_lowercase().contains("timeout") =>
            {
                return true;
            }
            _ => {}
        }
        if matches!(
            as_api_error(cause),
            Some(ApiError::Timeout | ApiError::GatewayTimeout { .. })
        ) {
            return true;
        }
        if matches!(cause.downcast_ref::<ToolError>(), Some(ToolError::Timeout))
            || matches!(
                cause.downcast_ref::<SelfwareError>(),
                Some(SelfwareError::Tool(ToolError::Timeout))
            )
        {
            return true;
        }
    }
    is_timeout_error_text(&format!("{e:#}"))
}

/// Canonical disambiguated task execution status (`P1.4`).
///
/// Separates task completion semantics (`task_succeeded` vs `task_partial`,
/// `task_failed`, `task_timed_out`) from subprocess termination
/// (`runner_process_finished`), replacing ambiguous `harness_completed` flags.
#[derive(Debug, Clone, Copy, PartialEq, Eq, Hash, serde::Serialize, serde::Deserialize)]
#[serde(rename_all = "snake_case")]
pub enum TaskExecutionStatus {
    TaskSucceeded,
    TaskPartial,
    TaskFailed,
    TaskTimedOut,
}

impl TaskExecutionStatus {
    pub fn as_str(self) -> &'static str {
        match self {
            Self::TaskSucceeded => "task_succeeded",
            Self::TaskPartial => "task_partial",
            Self::TaskFailed => "task_failed",
            Self::TaskTimedOut => "task_timed_out",
        }
    }

    pub fn is_succeeded(self) -> bool {
        matches!(self, Self::TaskSucceeded)
    }

    pub fn is_timed_out(self) -> bool {
        matches!(self, Self::TaskTimedOut)
    }
}

impl std::fmt::Display for TaskExecutionStatus {
    fn fmt(&self, f: &mut std::fmt::Formatter<'_>) -> std::fmt::Result {
        f.write_str(self.as_str())
    }
}

/// Canonical `git_baseline_status` value when the workspace has a Git work tree (`P1.4`).
pub const GIT_BASELINE_PRESENT: &str = "git_baseline_present";
/// Canonical `git_baseline_status` value when the workspace has no Git repository (`P1.4`).
pub const GIT_BASELINE_UNAVAILABLE: &str = "unavailable: no Git baseline";

/// Structured headless & harness telemetry separating filesystem mutations (tracked via
/// pre-task vs post-run SHA-256 snapshots) from Git patch telemetry and disambiguating
/// runner process completion from task execution success (`P1.4`).
#[derive(Debug, Clone, PartialEq, Eq, serde::Serialize, serde::Deserialize)]
pub struct TaskEffectsTelemetry {
    /// True once the runner/agent execution loop finished (never implies task success).
    pub runner_process_finished: bool,
    /// Reconciled task outcome (`task_succeeded | task_partial | task_failed | task_timed_out`).
    pub task_status: TaskExecutionStatus,
    /// Count of mutating tool operations that committed to disk during this run.
    pub filesystem_mutations_observed: usize,
    /// Sorted workspace-relative paths whose SHA-256 content hash changed vs pre-task baseline
    /// (works identically in Git and non-Git directories).
    pub files_changed_by_hash: Vec<String>,
    /// End-of-run `files_changed` list (annotated with rollbacks when applicable).
    pub files_changed: Vec<String>,
    /// True iff `workspace_root` resides inside a Git work tree.
    pub git_diff_available: bool,
    /// `"git_baseline_present"` or `"unavailable: no Git baseline"`.
    pub git_baseline_status: String,
    /// Byte length of the Git patch (`Some(...)` only when `git_diff_available`, `None` otherwise).
    pub git_patch_bytes: Option<usize>,
    /// `(added_lines, deleted_lines)` of the Git patch (`Some(...)` only when `git_diff_available`).
    pub git_patch_lines: Option<(usize, usize)>,
    /// Exact verification checks executed during the run (never claims unrun checks).
    pub verification_actually_performed: Vec<String>,
    /// True iff provider token accounting is complete with zero estimated fallbacks.
    pub token_accounting_complete: bool,
}

#[derive(Error, Debug)]
pub enum ResourceError {
    #[error("Memory exhausted: {0}")]
    MemoryExhausted(String),

    #[error("GPU error: {0}")]
    Gpu(String),

    #[error("Disk exhausted: {0}")]
    DiskExhausted(String),

    #[error("Resource quota exceeded for {resource}: used {used}, limit {limit}")]
    QuotaExceeded {
        resource: String,
        used: u64,
        limit: u64,
    },

    #[error("Resource unavailable: {0}")]
    Unavailable(String),
}

/// Display suffix for [`ApiError::ReasoningBudgetExhausted`]: empty when no
/// retry ran, `"; <what happened>"` otherwise.
fn reasoning_retry_note(retry: &Option<String>) -> String {
    match retry {
        Some(note) if !note.trim().is_empty() => format!("; {}", note.trim()),
        _ => String::new(),
    }
}

/// If `e` (anywhere in its cause chain) is a
/// [`ApiError::ReasoningBudgetExhausted`], return its `reasoning_chars` and
/// `retry` note.
pub fn reasoning_budget_exhaustion(e: &anyhow::Error) -> Option<(usize, Option<String>)> {
    e.chain().find_map(|cause| match as_api_error(cause) {
        Some(ApiError::ReasoningBudgetExhausted {
            reasoning_chars,
            retry,
        }) => Some((*reasoning_chars, retry.clone())),
        _ => None,
    })
}

pub const EXIT_SUCCESS: u8 = 0;
pub const EXIT_ERROR: u8 = 1;
pub const EXIT_CONFIG_ERROR: u8 = 2;
pub const EXIT_API_ERROR: u8 = 4;
/// Cause-specific exit code (`4`) for live LLM endpoint reachability, authentication
/// (`401`/`403`), or below-`first_task_verified` live capability failures (`§3.1`).
pub const EXIT_ENDPOINT_ERROR: u8 = EXIT_API_ERROR;
pub const EXIT_SAFETY_ERROR: u8 = 5;
pub const EXIT_CONFIRMATION_REQUIRED: u8 = 6;
pub const EXIT_INTERRUPTED: u8 = 130;
/// Exit code when our own stdout/stderr pipe was closed by the downstream reader
/// (`128 + SIGPIPE` = `141`, matching [`crate::output::BROKEN_PIPE_EXIT_CODE`]).
pub const EXIT_BROKEN_PIPE: u8 = crate::output::BROKEN_PIPE_EXIT_CODE as u8;

/// Exit code for a signal-driven shutdown that ended an otherwise-`Ok` run.
pub const EXIT_TERMINATED: u8 = 143;

/// Typed error indicating that our own stdout/stderr output pipe was closed
/// by the downstream consumer (`ErrorKind::BrokenPipe`, exit 141).
///
/// Distinct from arbitrary child-process or socket `ErrorKind::BrokenPipe`
/// failures so only closed CLI output streams exit quietly with `141`.
#[derive(Error, Debug)]
#[error("downstream output pipe closed: {0}")]
pub struct BrokenOutputPipeError(#[source] pub std::io::Error);

/// Convert a CLI stdout/stderr `std::io::Error` into an [`anyhow::Error`],
/// tagging `ErrorKind::BrokenPipe` with [`BrokenOutputPipeError`] so process
/// teardown exits quietly with `141` (`EXIT_BROKEN_PIPE`).
pub fn map_output_io_error(err: std::io::Error) -> anyhow::Error {
    if err.kind() == std::io::ErrorKind::BrokenPipe {
        anyhow::Error::new(BrokenOutputPipeError(err))
    } else {
        anyhow::Error::new(err)
    }
}

/// True when `e`'s cause chain carries a [`BrokenOutputPipeError`] from a
/// closed CLI stdout/stderr pipe.
pub fn is_broken_output_pipe_error(e: &anyhow::Error) -> bool {
    e.chain()
        .any(|cause| cause.downcast_ref::<BrokenOutputPipeError>().is_some())
}

/// Typed error returned when an onboarding, setup, or diagnostic command
/// (`selfware guide`, `selfware boot`, `selfware llm-doctor`) finishes below
/// `first_task_verified` coding readiness or with active config shadowing (`P0.1`).
#[derive(Error, Debug, Clone)]
#[error("{detail}")]
pub struct SetupReadinessError {
    pub readiness_level: String,
    pub shadowed: bool,
    /// `true` when a live endpoint probe failed (unreachable, DNS/TLS/timeout,
    /// HTTP 401/403/5xx, missing model on live catalog, StubHarness, or stopped
    /// below `first_task_verified`), preserving exit `4` ([`EXIT_ENDPOINT_ERROR`])
    /// rather than flattening live failures into setup exit `2` (`§3.1`).
    pub live_endpoint_failure: bool,
    pub detail: String,
}

/// Extract a [`SetupReadinessError`] from anywhere in `e`'s cause chain.
pub fn as_setup_readiness_error(e: &anyhow::Error) -> Option<&SetupReadinessError> {
    e.chain()
        .find_map(|cause| cause.downcast_ref::<SetupReadinessError>())
}

/// Whether `cause` is an [`ApiError::ShutdownRequested`], bare or wrapped in
/// `SelfwareError::Api`.
fn is_shutdown_api_error(cause: &(dyn std::error::Error + 'static)) -> bool {
    matches!(as_api_error(cause), Some(ApiError::ShutdownRequested(_)))
}

/// The process exit code for a finished run: the error mapping of
/// [`get_exit_code`] on `Err`, and on `Ok` the shutdown signal that ended the
/// run (143 on SIGTERM, 130 strictly on user interrupt, 1 on wall-clock timeout),
/// else 0.
///
/// Single source for `main` and for the structured result's `exit_status`,
/// so the JSON / stream-json record always equals the real exit code.
pub fn process_exit_code<T>(
    result: &anyhow::Result<T>,
    shutdown: Option<crate::ShutdownReason>,
) -> u8 {
    match result {
        Err(e) => get_exit_code_with_shutdown(e, shutdown.or_else(crate::shutdown_reason)),
        Ok(_) => match shutdown {
            Some(crate::ShutdownReason::SignalTerminate) => EXIT_TERMINATED,
            Some(crate::ShutdownReason::UserInterrupt) => EXIT_INTERRUPTED,
            Some(crate::ShutdownReason::Timeout) => EXIT_ERROR,
            None => EXIT_SUCCESS,
        },
    }
}

/// Determine the appropriate process exit code for an error.
pub fn get_exit_code(e: &anyhow::Error) -> u8 {
    get_exit_code_with_shutdown(e, crate::shutdown_reason())
}

fn get_exit_code_with_shutdown(e: &anyhow::Error, shutdown: Option<crate::ShutdownReason>) -> u8 {
    if is_broken_output_pipe_error(e) {
        return EXIT_BROKEN_PIPE;
    }
    if is_confirmation_error(e) {
        return EXIT_CONFIRMATION_REQUIRED;
    }

    // Walk the WHOLE cause chain, not just the top error: errors are commonly
    // wrapped in anyhow::Context (e.g. "failed to load config" wrapping a
    // SelfwareError::Safety), and downcast only matches the outermost layer.
    for cause in e.chain() {
        if is_shutdown_api_error(cause) {
            return match shutdown {
                Some(crate::ShutdownReason::UserInterrupt) => EXIT_INTERRUPTED,
                Some(crate::ShutdownReason::SignalTerminate) => EXIT_TERMINATED,
                None | Some(crate::ShutdownReason::Timeout) => EXIT_ERROR,
            };
        }
        if cause
            .downcast_ref::<crate::boot::offline_fallback::OfflineEgressBlockedError>()
            .is_some()
        {
            return EXIT_SAFETY_ERROR;
        }
        if cause
            .downcast_ref::<crate::config::BudgetValidationError>()
            .is_some()
        {
            return EXIT_CONFIG_ERROR;
        }
        if let Some(err) = cause.downcast_ref::<SetupReadinessError>() {
            return if err.shadowed {
                EXIT_CONFIG_ERROR
            } else if err.live_endpoint_failure {
                EXIT_ENDPOINT_ERROR
            } else if matches!(
                err.readiness_level.as_str(),
                "unmeasured" | "unconfigured" | "config_written_unverified" | "first_task_verified"
            ) {
                EXIT_CONFIG_ERROR
            } else {
                EXIT_ENDPOINT_ERROR
            };
        }
        if let Some(selfware_err) = cause.downcast_ref::<SelfwareError>() {
            return match selfware_err {
                SelfwareError::Config(_) => EXIT_CONFIG_ERROR,
                SelfwareError::Api(_) => EXIT_API_ERROR,
                SelfwareError::Safety(_) => EXIT_SAFETY_ERROR,
                SelfwareError::Interrupted => EXIT_INTERRUPTED,
                SelfwareError::Agent(AgentError::Terminated(_)) => EXIT_TERMINATED,
                SelfwareError::Agent(AgentError::Cancelled) => match shutdown {
                    Some(crate::ShutdownReason::UserInterrupt) => EXIT_INTERRUPTED,
                    Some(crate::ShutdownReason::SignalTerminate) => EXIT_TERMINATED,
                    None | Some(crate::ShutdownReason::Timeout) => EXIT_ERROR,
                },
                SelfwareError::Agent(AgentError::CancelledWithReason(_)) => EXIT_ERROR,
                SelfwareError::Agent(_) => EXIT_ERROR,
                SelfwareError::Other(inner) => get_exit_code_with_shutdown(inner, shutdown),
                _ => EXIT_ERROR,
            };
        }
        if cause.downcast_ref::<ApiError>().is_some()
            || cause.downcast_ref::<reqwest::Error>().is_some()
        {
            return EXIT_API_ERROR;
        }
        if cause.downcast_ref::<SafetyError>().is_some() {
            return EXIT_SAFETY_ERROR;
        }
        if let Some(agent_err) = cause.downcast_ref::<AgentError>() {
            return match agent_err {
                AgentError::Terminated(_) => EXIT_TERMINATED,
                AgentError::Cancelled => match shutdown {
                    Some(crate::ShutdownReason::UserInterrupt) => EXIT_INTERRUPTED,
                    Some(crate::ShutdownReason::SignalTerminate) => EXIT_TERMINATED,
                    None | Some(crate::ShutdownReason::Timeout) => EXIT_ERROR,
                },
                AgentError::CancelledWithReason(_) => EXIT_ERROR,
                _ => EXIT_ERROR,
            };
        }
    }

    // Fallback string matching across the full error chain where specific types aren't available.
    // Check safety/offline blocks and API/network/download failures BEFORE configuration phrases,
    // and match configuration-specific phrases rather than bare `"config"` substrings (so a context
    // note like `"config was saved"` on a model download failure never misclassifies as exit 2).
    let msg = format!("{e:#}").to_lowercase();
    if msg.contains("offline_egress_blocked") || msg.contains("safety") || msg.contains("blocked") {
        return EXIT_SAFETY_ERROR;
    } else if msg.contains("api error")
        || msg.contains("network")
        || msg.contains("download failed")
        || msg.contains("starting model download")
    {
        return EXIT_API_ERROR;
    } else if is_untyped_config_error_message(&msg) {
        return EXIT_CONFIG_ERROR;
    }

    EXIT_ERROR
}

fn is_untyped_config_error_message(lower_msg: &str) -> bool {
    [
        "config error",
        "configuration error",
        "config file",
        "invalid config",
        "malformed config",
        "corrupt config",
        "missing config",
        "load config",
        "parse config",
        "read config",
        "save config",
        "write config",
        "generated config",
        "config schema",
        "config validation",
    ]
    .iter()
    .any(|needle| lower_msg.contains(needle))
}

/// How a run ended, as reported in `SessionResult.outcome` and the text run
/// summary's `outcome:` line.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum RunEnd {
    /// The run finished without error (exit 0), with or without edits.
    Completed,
    /// The run failed (error, budget/timeout stop, failure verdict).
    Failed,
    /// The user interrupted the run (Ctrl-C / Esc / cancel; exit 130).
    Interrupted,
    /// The process was told to stop (SIGTERM; exit 143).
    Terminated,
}

impl RunEnd {
    /// Classify a finished run from its result and the process-wide
    /// shutdown latch. A user interrupt is its own outcome, never a failure;
    /// a wall-clock timeout stop is a failure.
    pub fn classify(
        run_result: &anyhow::Result<()>,
        shutdown: Option<crate::ShutdownReason>,
    ) -> Self {
        match run_result {
            Ok(()) => match shutdown {
                None => RunEnd::Completed,
                Some(crate::ShutdownReason::UserInterrupt) => RunEnd::Interrupted,
                Some(crate::ShutdownReason::SignalTerminate) => RunEnd::Terminated,
                Some(crate::ShutdownReason::Timeout) => RunEnd::Failed,
            },
            Err(e) => {
                Self::classify_error_with_shutdown(e, shutdown.or_else(crate::shutdown_reason))
            }
        }
    }

    /// [`RunEnd::classify`] for a run that returned `e`: a typed user
    /// cancellation is `Interrupted`, SIGTERM is `Terminated`, anything else
    /// (including the internal wall-clock timeout) is `Failed`. Walks the
    /// whole cause chain, like [`get_exit_code`].
    pub fn classify_error(e: &anyhow::Error) -> Self {
        Self::classify_error_with_shutdown(e, crate::shutdown_reason())
    }

    fn classify_error_with_shutdown(
        e: &anyhow::Error,
        shutdown: Option<crate::ShutdownReason>,
    ) -> Self {
        for cause in e.chain() {
            match as_agent_error(cause) {
                Some(AgentError::Cancelled) => {
                    return match shutdown {
                        Some(crate::ShutdownReason::UserInterrupt) => RunEnd::Interrupted,
                        Some(crate::ShutdownReason::SignalTerminate) => RunEnd::Terminated,
                        None | Some(crate::ShutdownReason::Timeout) => RunEnd::Failed,
                    };
                }
                Some(AgentError::Terminated(_)) => return RunEnd::Terminated,
                _ => {}
            }
            if matches!(
                cause.downcast_ref::<SelfwareError>(),
                Some(SelfwareError::Interrupted)
            ) {
                return RunEnd::Interrupted;
            }
            if is_shutdown_api_error(cause) {
                return match shutdown {
                    Some(crate::ShutdownReason::UserInterrupt) => RunEnd::Interrupted,
                    Some(crate::ShutdownReason::SignalTerminate) => RunEnd::Terminated,
                    None | Some(crate::ShutdownReason::Timeout) => RunEnd::Failed,
                };
            }
        }
        RunEnd::Failed
    }

    /// The JSON / summary label.
    pub fn as_str(self) -> &'static str {
        match self {
            RunEnd::Completed => "completed",
            RunEnd::Failed => "failed",
            RunEnd::Interrupted => "interrupted",
            RunEnd::Terminated => "terminated",
        }
    }

    /// The `SessionResult.outcome` JSON label: an exit-0 `RunEnd::Completed`
    /// run emits `"completed"` ONLY when the run earned a clean ✅ verdict
    /// (`FailureMode::is_clean_success`), and `"completed_with_caveat"`
    /// otherwise so JSON consumers never read `"completed"` on a caveated run.
    pub fn session_outcome_str(self, is_clean_success: bool) -> &'static str {
        match self {
            RunEnd::Completed if is_clean_success => "completed",
            RunEnd::Completed => "completed_with_caveat",
            other => other.as_str(),
        }
    }
}

#[cfg(test)]
#[path = "../tests/unit/errors/errors_test.rs"]
mod tests;

#[cfg(test)]
mod setup_readiness_and_confirmation_tests {
    use super::*;

    #[test]
    fn confirmation_required_with_context_preserves_message_and_exits_6() {
        let err = confirmation_required_with_context(
            "guide_clean",
            "Refusing non-interactive cleanup without `--yes`.",
        );
        assert!(is_confirmation_error(&err));
        assert_eq!(
            confirmation_required_tool(&err).as_deref(),
            Some("guide_clean")
        );
        assert_eq!(get_exit_code(&err), EXIT_CONFIRMATION_REQUIRED);
        assert!(err.to_string().contains("--yes"));
        let full = format!("{err:#}");
        assert!(full.contains("Refusing non-interactive cleanup without `--yes`."));
        assert!(full.contains("guide_clean"));
    }

    #[test]
    fn setup_readiness_error_maps_shadowed_and_unverified_to_exit_2_and_live_failures_to_exit_4() {
        for level in [
            "unmeasured",
            "unconfigured",
            "config_written_unverified",
            "first_task_verified",
        ] {
            let err = anyhow::Error::new(SetupReadinessError {
                readiness_level: level.to_string(),
                shadowed: false,
                live_endpoint_failure: false,
                detail: format!("stopped at {level}"),
            })
            .context("setup wrapper");
            assert_eq!(
                get_exit_code(&err),
                EXIT_CONFIG_ERROR,
                "expected exit 2 for {level}"
            );
            assert!(as_setup_readiness_error(&err).is_some());
        }

        let shadowed_live = anyhow::Error::new(SetupReadinessError {
            readiness_level: "first_task_verified".to_string(),
            shadowed: true,
            live_endpoint_failure: true,
            detail: "shadowed by ./selfware.toml".to_string(),
        });
        assert_eq!(get_exit_code(&shadowed_live), EXIT_CONFIG_ERROR);

        // Live unreachable or 401/403 failure at `config_written_unverified` must preserve exit 4 (`EXIT_ENDPOINT_ERROR`).
        for live_detail in [
            "LLM endpoint `http://127.0.0.1:9/v1` is unreachable: connection refused",
            "LLM endpoint `https://api.example.com/v1` returned HTTP 401 Unauthorized",
            "LLM endpoint `https://api.example.com/v1` returned HTTP 403 Forbidden",
        ] {
            let live_unreach = anyhow::Error::new(SetupReadinessError {
                readiness_level: "config_written_unverified".to_string(),
                shadowed: false,
                live_endpoint_failure: true,
                detail: live_detail.to_string(),
            })
            .context("doctor check");
            assert_eq!(
                get_exit_code(&live_unreach),
                EXIT_ENDPOINT_ERROR,
                "expected exit 4 for live failure `{live_detail}`"
            );
        }

        for live_level in ["endpoint_verified", "tool_use_verified"] {
            let err = anyhow::Error::new(SetupReadinessError {
                readiness_level: live_level.to_string(),
                shadowed: false,
                live_endpoint_failure: false,
                detail: format!("server probe stopped at {live_level}"),
            })
            .context("readiness check");
            assert_eq!(
                get_exit_code(&err),
                EXIT_API_ERROR,
                "expected exit 4 for {live_level}"
            );
        }

        // Preserve CT-9 contracts: Timeout / CancelledWithReason -> 1, Interrupted -> 130, OfflineEgressBlocked -> 5.
        let cancelled_reason = anyhow::Error::new(SelfwareError::Agent(
            AgentError::CancelledWithReason("wall-clock timeout".to_string()),
        ));
        assert_eq!(get_exit_code(&cancelled_reason), EXIT_ERROR);
        assert_eq!(
            process_exit_code(
                &Ok::<(), anyhow::Error>(()),
                Some(crate::ShutdownReason::Timeout)
            ),
            EXIT_ERROR
        );
        let interrupted = anyhow::Error::new(SelfwareError::Interrupted);
        assert_eq!(get_exit_code(&interrupted), EXIT_INTERRUPTED);
        let offline_blocked = anyhow::Error::new(
            crate::boot::offline_fallback::OfflineEgressBlockedError::for_endpoint(
                "llm_doctor",
                "https://llm.selfware.design/v1",
            ),
        );
        assert_eq!(get_exit_code(&offline_blocked), EXIT_SAFETY_ERROR);

        // Regression for `init --with-boot-assistant`: untyped download/runtime errors whose
        // context mentions "config was saved" must NEVER misclassify as `EXIT_CONFIG_ERROR` (2).
        let dl_http_err = anyhow::anyhow!("model download failed with HTTP 503 Service Unavailable")
            .context(
                "init --with-boot-assistant failed to provision boot-assistant model (config was saved; retry with `selfware boot --chat`)",
            );
        assert_ne!(get_exit_code(&dl_http_err), EXIT_CONFIG_ERROR);
        assert_eq!(get_exit_code(&dl_http_err), EXIT_API_ERROR);

        let dl_sha_err = anyhow::anyhow!("downloaded boot model failed sha256 verification").context(
            "init --with-boot-assistant failed to provision boot-assistant model (config was saved; retry with `selfware boot --chat`)",
        );
        assert_eq!(get_exit_code(&dl_sha_err), EXIT_ERROR);
    }

    #[test]
    fn mutation_required_and_edit_contract_errors_map_to_nonzero_failed_and_status_serializes() {
        let mut_err = anyhow::Error::new(AgentError::MutationRequiredNoChanges {
            turns: 4,
            reason: "NO_CHANGES_REQUIRED_EDIT".to_string(),
        })
        .context("task completion check");
        assert!(is_mutation_required_no_changes_error(&mut_err));
        assert_eq!(
            as_mutation_required_no_changes(&mut_err),
            Some((4, "NO_CHANGES_REQUIRED_EDIT"))
        );
        assert_eq!(get_exit_code(&mut_err), EXIT_ERROR);
        assert_eq!(RunEnd::classify_error(&mut_err), RunEnd::Failed);

        let contract_err = anyhow::Error::new(AgentError::EditContractViolation {
            reason: "substituted file_write for required file_edit".to_string(),
        });
        assert!(is_edit_contract_violation_error(&contract_err));
        assert_eq!(
            as_edit_contract_violation(&contract_err),
            Some("substituted file_write for required file_edit")
        );
        assert_eq!(get_exit_code(&contract_err), EXIT_ERROR);
        assert_eq!(RunEnd::classify_error(&contract_err), RunEnd::Failed);

        let step_to = anyhow::Error::new(AgentError::StepTimeout { seconds: 30 });
        assert!(is_timeout_error_chain(&step_to));
        assert!(!is_timeout_error_chain(&contract_err));

        for (variant, expected) in [
            (TaskExecutionStatus::TaskSucceeded, "\"task_succeeded\""),
            (TaskExecutionStatus::TaskPartial, "\"task_partial\""),
            (TaskExecutionStatus::TaskFailed, "\"task_failed\""),
            (TaskExecutionStatus::TaskTimedOut, "\"task_timed_out\""),
        ] {
            let json = serde_json::to_string(&variant).unwrap();
            assert_eq!(json, expected);
            let roundtrip: TaskExecutionStatus = serde_json::from_str(&json).unwrap();
            assert_eq!(roundtrip, variant);
        }
    }
}
