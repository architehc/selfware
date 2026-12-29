use serde::{Deserialize, Deserializer, Serialize};

/// Custom deserializer that treats JSON `null` as an empty `MessageContent::Text("")`.
/// vLLM returns `"content": null` when reasoning mode consumes all tokens.
fn deserialize_nullable_content<'de, D>(deserializer: D) -> Result<MessageContent, D::Error>
where
    D: Deserializer<'de>,
{
    let opt = Option::<MessageContent>::deserialize(deserializer)?;
    Ok(opt.unwrap_or_else(|| MessageContent::Text(String::new())))
}

/// Message content that can be either plain text or a sequence of multimodal
/// blocks (text + images).  Serializes as a plain JSON string for `Text` and
/// as a JSON array for `Blocks`, matching the OpenAI vision API format.
#[derive(Debug, Clone, Serialize, Deserialize)]
#[serde(untagged)]
pub enum MessageContent {
    /// Plain text content (backward-compatible default).
    Text(String),
    /// Array of content blocks (text + image_url) for multimodal messages.
    Blocks(Vec<ContentBlock>),
}

impl MessageContent {
    /// Create a plain-text content value.
    pub fn from_text(s: impl Into<String>) -> Self {
        Self::Text(s.into())
    }

    /// Extract the text portion of the content.  For `Text`, returns the
    /// string directly.  For `Blocks`, returns the text of the first `Text`
    /// block, or `""` if none exists.
    pub fn text(&self) -> &str {
        match self {
            Self::Text(s) => s,
            Self::Blocks(blocks) => blocks
                .iter()
                .find_map(|b| match b {
                    ContentBlock::Text { text } => Some(text.as_str()),
                    _ => None,
                })
                .unwrap_or(""),
        }
    }

    /// Concatenate all text blocks separated by `\n`. For `Text`, returns the
    /// string directly. For `Blocks`, joins all `Text` block contents.
    pub fn text_all(&self) -> String {
        match self {
            Self::Text(s) => s.clone(),
            Self::Blocks(blocks) => {
                let texts: Vec<&str> = blocks
                    .iter()
                    .filter_map(|b| match b {
                        ContentBlock::Text { text } => Some(text.as_str()),
                        _ => None,
                    })
                    .collect();
                texts.join("\n")
            }
        }
    }

    /// Count the number of image blocks in the content.
    pub fn image_count(&self) -> usize {
        match self {
            Self::Text(_) => 0,
            Self::Blocks(blocks) => blocks
                .iter()
                .filter(|b| matches!(b, ContentBlock::ImageUrl { .. }))
                .count(),
        }
    }

    /// Returns `true` if any block contains an image.
    pub fn has_images(&self) -> bool {
        match self {
            Self::Text(_) => false,
            Self::Blocks(blocks) => blocks
                .iter()
                .any(|b| matches!(b, ContentBlock::ImageUrl { .. })),
        }
    }

    /// Length of the text portion across all text blocks (for token estimation, truncation, etc.).
    pub fn len(&self) -> usize {
        match self {
            Self::Text(s) => s.len(),
            Self::Blocks(blocks) => blocks
                .iter()
                .map(|b| match b {
                    ContentBlock::Text { text } => text.len(),
                    ContentBlock::ImageUrl { .. } => 0,
                })
                .sum(),
        }
    }

    /// Returns `true` if there is no non-empty text block and no non-empty image block.
    pub fn is_empty(&self) -> bool {
        match self {
            Self::Text(s) => s.is_empty(),
            Self::Blocks(blocks) => !blocks.iter().any(|b| match b {
                ContentBlock::Text { text } => !text.is_empty(),
                ContentBlock::ImageUrl { image_url } => !image_url.url.is_empty(),
            }),
        }
    }

    /// Check if any text block (or the joined text across blocks) contains a substring.
    pub fn contains(&self, pat: &str) -> bool {
        match self {
            Self::Text(s) => s.contains(pat),
            Self::Blocks(blocks) => {
                blocks
                    .iter()
                    .any(|b| matches!(b, ContentBlock::Text { text } if text.contains(pat)))
                    || self.text_all().contains(pat)
            }
        }
    }

    /// Iterator over the characters of the text portion.
    pub fn chars(&self) -> std::str::Chars<'_> {
        self.text().chars()
    }

    /// Return a copy with all image blocks removed. If only one text block
    /// remains, collapses back to `Text` variant.
    pub fn strip_images(&self) -> Self {
        match self {
            Self::Text(_) => self.clone(),
            Self::Blocks(blocks) => {
                let text_blocks: Vec<ContentBlock> = blocks
                    .iter()
                    .filter(|b| matches!(b, ContentBlock::Text { .. }))
                    .cloned()
                    .collect();
                if text_blocks.len() == 1 {
                    if let ContentBlock::Text { text } = &text_blocks[0] {
                        return Self::Text(text.clone());
                    }
                }
                Self::Blocks(text_blocks)
            }
        }
    }

    /// Convert to `Blocks` (if not already) and append an image.
    pub fn with_image(self, base64_png: &str) -> Self {
        let mut blocks = match self {
            Self::Text(s) => vec![ContentBlock::Text { text: s }],
            Self::Blocks(b) => b,
        };
        blocks.push(ContentBlock::ImageUrl {
            image_url: ImageUrl {
                url: format!("data:image/png;base64,{}", base64_png),
                detail: None,
                measured_tokens: None,
            },
        });
        Self::Blocks(blocks)
    }
}

impl Default for MessageContent {
    fn default() -> Self {
        Self::Text(String::new())
    }
}

impl PartialEq for MessageContent {
    fn eq(&self, other: &Self) -> bool {
        match (self, other) {
            (Self::Text(a), Self::Text(b)) => a == b,
            (Self::Text(s), Self::Blocks(blocks)) | (Self::Blocks(blocks), Self::Text(s)) => {
                matches!(blocks.as_slice(), [ContentBlock::Text { text }] if text == s)
            }
            (Self::Blocks(a), Self::Blocks(b)) => a == b,
        }
    }
}

impl Eq for MessageContent {}

impl std::fmt::Display for MessageContent {
    fn fmt(&self, f: &mut std::fmt::Formatter<'_>) -> std::fmt::Result {
        match self {
            Self::Text(s) => f.write_str(s),
            Self::Blocks(_) => f.write_str(&self.text_all()),
        }
    }
}

impl From<String> for MessageContent {
    fn from(s: String) -> Self {
        Self::Text(s)
    }
}

impl From<&str> for MessageContent {
    fn from(s: &str) -> Self {
        Self::Text(s.to_string())
    }
}

impl PartialEq<str> for MessageContent {
    fn eq(&self, other: &str) -> bool {
        self.text() == other
    }
}

impl PartialEq<&str> for MessageContent {
    fn eq(&self, other: &&str) -> bool {
        self.text() == *other
    }
}

impl PartialEq<String> for MessageContent {
    fn eq(&self, other: &String) -> bool {
        self.text() == other
    }
}

/// A single content block within a multimodal message.
///
/// Content blocks allow mixing different types of content (text and images)
/// within a single message. This is essential for vision-language models
/// that can process both text and image inputs.
///
/// # Example
///
/// ```
/// use selfware::api::types::{ContentBlock, ImageUrl};
///
/// let text_block = ContentBlock::Text {
///     text: "What is in this image?".to_string(),
/// };
///
/// let image_block = ContentBlock::ImageUrl {
///     image_url: ImageUrl {
///         url: "data:image/png;base64,iVBORw0KGgo...".to_string(),
///         detail: Some("auto".to_string()),
///         measured_tokens: None,
///     },
/// };
/// ```
#[derive(Debug, Clone, Serialize, Deserialize, PartialEq, Eq)]
#[serde(tag = "type")]
pub enum ContentBlock {
    /// Plain text block.
    #[serde(rename = "text")]
    Text { text: String },
    /// Image reference (base64 data URI or URL).
    #[serde(rename = "image_url")]
    ImageUrl { image_url: ImageUrl },
}

/// Image URL payload for the `image_url` content block type.
///
/// Supports both base64-encoded data URIs and remote HTTP URLs.
/// The `detail` field allows controlling image processing resolution.
///
/// # Example
///
/// ```
/// use selfware::api::types::ImageUrl;
///
/// // Using a base64-encoded image
/// let image = ImageUrl {
///     url: "data:image/png;base64,iVBORw0KGgo...".to_string(),
///     detail: Some("auto".to_string()),
///     measured_tokens: None,
/// };
///
/// // Using a remote URL
/// let remote_image = ImageUrl {
///     url: "https://example.com/image.png".to_string(),
///     detail: Some("high".to_string()),
///     measured_tokens: None,
/// };
/// ```
#[derive(Debug, Clone, Serialize, Deserialize, PartialEq, Eq)]
pub struct ImageUrl {
    /// `"data:image/png;base64,..."` or a remote URL.
    pub url: String,
    /// Resolution hint: `"low"`, `"high"`, or `"auto"`.
    #[serde(skip_serializing_if = "Option::is_none")]
    pub detail: Option<String>,
    /// Measured image-token projection for context-window admission (omitted on wire).
    #[serde(default, skip_serializing)]
    pub measured_tokens: Option<usize>,
}

impl ImageUrl {
    /// Attach a measured image-token projection for context-window admission.
    pub fn with_measured_tokens(mut self, tokens: usize) -> Self {
        self.measured_tokens = Some(tokens);
        self
    }
}

/// A chat message representing a single turn in a conversation.
///
/// Messages form the core of the chat completion API. Each message has a role
/// indicating who sent it (system, user, assistant, or tool) and content
/// containing the actual message text or multimodal content.
///
/// # Roles
///
/// - `"system"`: Sets the behavior and context for the assistant
/// - `"user"`: Represents input from the end user
/// - `"assistant"`: Contains the model's response
/// - `"tool"`: Contains the result of a tool/function call
///
/// # Example
///
/// ```
/// use selfware::api::types::Message;
///
/// // Create different types of messages
/// let system = Message::system("You are a helpful assistant");
/// let user = Message::user("What is the weather?");
/// let assistant = Message::assistant("I can help you with that!");
/// ```
#[derive(Debug, Clone, Serialize, Deserialize, PartialEq)]
pub struct Message {
    /// The role of the message author: `"system"`, `"user"`, `"assistant"`, or `"tool"`.
    pub role: String,
    /// The content of the message. Can be plain text or multimodal blocks.
    /// Uses a custom deserializer to handle `null` content from vLLM.
    #[serde(default, deserialize_with = "deserialize_nullable_content")]
    pub content: MessageContent,
    /// Reasoning content — accepts both `reasoning_content` (OpenAI/SGLang)
    /// and `reasoning` (vLLM) field names.
    #[serde(default, skip_serializing_if = "Option::is_none", alias = "reasoning")]
    pub reasoning_content: Option<String>,
    /// Tool calls made by the assistant. Present when the model decides
    /// to invoke one or more tools.
    #[serde(skip_serializing_if = "Option::is_none")]
    pub tool_calls: Option<Vec<ToolCall>>,
    /// The ID of the tool call this message is responding to.
    /// Required for tool role messages.
    #[serde(skip_serializing_if = "Option::is_none")]
    pub tool_call_id: Option<String>,
    /// Optional name identifying the sender in group conversations.
    #[serde(skip_serializing_if = "Option::is_none")]
    pub name: Option<String>,
}

impl Message {
    /// Create a system message to set assistant behavior.
    ///
    /// System messages provide context, instructions, or personality
    /// settings that guide the assistant's responses.
    pub fn system(content: impl Into<String>) -> Self {
        Self {
            role: "system".to_string(),
            content: MessageContent::Text(content.into()),
            reasoning_content: None,
            tool_calls: None,
            tool_call_id: None,
            name: None,
        }
    }

    /// Create a user message with the given content.
    ///
    /// User messages represent input from the end user.
    pub fn user(content: impl Into<String>) -> Self {
        Self {
            role: "user".to_string(),
            content: MessageContent::Text(content.into()),
            reasoning_content: None,
            tool_calls: None,
            tool_call_id: None,
            name: None,
        }
    }

    /// Create an assistant message with the given content.
    ///
    /// Assistant messages represent the model's responses.
    pub fn assistant(content: impl Into<String>) -> Self {
        Self {
            role: "assistant".to_string(),
            content: MessageContent::Text(content.into()),
            reasoning_content: None,
            tool_calls: None,
            tool_call_id: None,
            name: None,
        }
    }

    /// Create an assistant message with reasoning content.
    ///
    /// Some models provide separate reasoning content showing the
    /// model's thought process before the final answer.
    pub fn assistant_with_reasoning(
        content: impl Into<String>,
        reasoning: impl Into<String>,
    ) -> Self {
        Self {
            role: "assistant".to_string(),
            content: MessageContent::Text(content.into()),
            reasoning_content: Some(reasoning.into()),
            tool_calls: None,
            tool_call_id: None,
            name: None,
        }
    }

    /// Create a tool message with the given result.
    ///
    /// Tool messages contain the output from tool/function execution
    /// and must reference the original tool call ID.
    pub fn tool(content: impl Into<String>, tool_call_id: impl Into<String>) -> Self {
        Self {
            role: "tool".to_string(),
            content: MessageContent::Text(content.into()),
            reasoning_content: None,
            tool_calls: None,
            tool_call_id: Some(tool_call_id.into()),
            name: None,
        }
    }

    /// Return a clone with all image blocks stripped from the content.
    pub fn strip_images(&self) -> Self {
        Self {
            role: self.role.clone(),
            content: self.content.strip_images(),
            reasoning_content: self.reasoning_content.clone(),
            tool_calls: self.tool_calls.clone(),
            tool_call_id: self.tool_call_id.clone(),
            name: self.name.clone(),
        }
    }

    /// Create a user message with multimodal content (text + images).
    ///
    /// Use this for vision tasks where the user provides both text
    /// and images in a single message.
    pub fn user_multimodal(content: MessageContent) -> Self {
        Self {
            role: "user".to_string(),
            content,
            reasoning_content: None,
            tool_calls: None,
            tool_call_id: None,
            name: None,
        }
    }
}

/// A tool call requested by the assistant.
///
/// When the model decides to use a tool, it returns a tool call containing
/// the function name and serialized arguments. The application should
/// execute the function and return the result in a tool message.
///
/// # Example
///
/// ```
/// use selfware::api::types::{ToolCall, ToolFunction};
///
/// let tool_call = ToolCall {
///     id: "call_123".to_string(),
///     call_type: "function".to_string(),
///     function: ToolFunction {
///         name: "get_weather".to_string(),
///         arguments: r#"{"location": "San Francisco"}"#.to_string(),
///     },
/// };
/// ```
#[derive(Debug, Clone, Serialize, Deserialize, PartialEq)]
pub struct ToolCall {
    /// Unique identifier for this tool call, used to match with tool responses.
    pub id: String,
    /// The type of call, typically `"function"`.
    #[serde(rename = "type")]
    pub call_type: String,
    /// The function being called with its arguments.
    pub function: ToolFunction,
}

/// Function call details within a tool call.
///
/// Contains the name of the function to invoke and the JSON-serialized
/// arguments to pass to it.
#[derive(Debug, Clone, Serialize, Deserialize, PartialEq)]
pub struct ToolFunction {
    /// Name of the function to call.
    pub name: String,
    /// JSON-encoded arguments object for the function.
    pub arguments: String,
}

impl ToolCall {
    /// Validate the structural integrity of a tool call.
    ///
    /// Checks that:
    /// - `id` is non-empty
    /// - `type` is `"function"`
    /// - `function.name` is non-empty
    /// - `function.arguments` is valid JSON
    pub fn validate_structure(&self) -> anyhow::Result<()> {
        if self.id.trim().is_empty() {
            anyhow::bail!("Tool call is missing a valid 'id'");
        }
        if self.call_type != "function" {
            anyhow::bail!(
                "Tool call has unsupported type '{}', expected 'function'",
                self.call_type
            );
        }
        if self.function.name.trim().is_empty() {
            anyhow::bail!("Tool call is missing a valid function name");
        }
        if let Err(e) = serde_json::from_str::<serde_json::Value>(&self.function.arguments) {
            anyhow::bail!(
                "Tool call arguments for '{}' are not valid JSON: {}",
                self.function.name,
                e
            );
        }
        Ok(())
    }
}

impl Usage {
    /// Validate that token usage numbers are internally consistent.
    ///
    /// Checks that:
    /// - `total_tokens` equals `prompt_tokens + completion_tokens`
    /// - All values are within reasonable bounds
    pub fn validate(&self) -> anyhow::Result<()> {
        let expected_total = self.prompt_tokens.saturating_add(self.completion_tokens);
        if self.total_tokens != expected_total {
            anyhow::bail!(
                "Token usage mismatch: prompt_tokens ({}) + completion_tokens ({}) = {}, but total_tokens is {}",
                self.prompt_tokens,
                self.completion_tokens,
                expected_total,
                self.total_tokens
            );
        }
        Ok(())
    }
}

/// Definition of a tool available to the model.
///
/// Tool definitions describe functions the model can call, including
/// their names, descriptions, and JSON schemas for parameters.
///
/// # Example
///
/// ```
/// use selfware::api::types::{ToolDefinition, FunctionDefinition};
/// use serde_json::json;
///
/// let tool = ToolDefinition {
///     def_type: "function".to_string(),
///     function: FunctionDefinition {
///         name: "get_weather".to_string(),
///         description: "Get the current weather for a location".to_string(),
///         parameters: json!({
///             "type": "object",
///             "properties": {
///                 "location": {
///                     "type": "string",
///                     "description": "City name"
///                 }
///             },
///             "required": ["location"]
///         }),
///     },
/// };
/// ```
#[derive(Debug, Clone, Serialize, Deserialize)]
pub struct ToolDefinition {
    /// The type of tool, typically `"function"`.
    #[serde(rename = "type")]
    pub def_type: String,
    /// The function definition including name, description, and parameters.
    pub function: FunctionDefinition,
}

/// Function definition for a tool.
///
/// Describes a callable function including its name, human-readable
/// description, and JSON schema for expected parameters.
#[derive(Debug, Clone, Serialize, Deserialize)]
pub struct FunctionDefinition {
    /// Name of the function (must match the actual function name).
    pub name: String,
    /// Description of what the function does, used by the model
    /// to decide when to call it.
    pub description: String,
    /// JSON Schema object describing the function parameters.
    pub parameters: serde_json::Value,
}

/// Response from a chat completion request.
///
/// Contains the model's output, including the generated message(s),
/// token usage statistics, and response metadata.
///
/// # Example
///
/// ```
/// use selfware::api::types::{ChatResponse, Choice, Message, Usage};
///
/// // A typical response structure
/// // {
/// //   "id": "chatcmpl-123",
/// //   "object": "chat.completion",
/// //   "created": 1677652288,
/// //   "model": "gpt-3.5-turbo",
/// //   "choices": [...],
/// //   "usage": {...}
/// // }
/// ```
#[derive(Debug, Clone, Default, Serialize, Deserialize)]
pub struct ChatResponse {
    /// Unique identifier for this chat completion.
    pub id: String,
    /// Object type, typically `"chat.completion"`.
    pub object: String,
    /// Unix timestamp (in seconds) when the response was created.
    pub created: u64,
    /// The model used to generate the completion.
    pub model: String,
    /// List of completion choices (usually one, but can be multiple with `n > 1`).
    pub choices: Vec<Choice>,
    /// Token usage statistics for this request.
    #[serde(default)]
    pub usage: Usage,
    /// Effective `max_tokens` sent on the wire after context-window fitting.
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub effective_max_tokens: Option<usize>,
    /// True when `effective_max_tokens` was clamped below the caller's requested `max_tokens`.
    #[serde(default, skip_serializing_if = "std::ops::Not::not")]
    pub max_tokens_clamped: bool,
    /// Structured runtime execution attribution reported by Selfware's native
    /// engine (or reconstructed from provider response metadata).
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub execution_attribution: Option<RuntimeExecutionAttribution>,
}

/// Cryptographic and hardware attribution reported by the inference runtime for a single turn.
#[derive(Debug, Clone, Default, PartialEq, Eq, Serialize, Deserialize)]
pub struct RuntimeExecutionAttribution {
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub gguf_sha256: Option<String>,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub runtime_model_id: Option<String>,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub compute_backend: Option<String>,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub cuda_device_ordinal: Option<u32>,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub cuda_device_name: Option<String>,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub chat_template_version: Option<String>,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub tool_schema_version: Option<String>,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub tool_schema_sha256: Option<String>,
}

/// A single completion choice within a chat response.
///
/// Each choice represents one possible completion. When `n > 1` is requested,
/// multiple choices may be returned. The `index` field indicates the order.
#[derive(Debug, Clone, Serialize, Deserialize)]
pub struct Choice {
    /// Index of this choice in the list (0-based).
    pub index: usize,
    /// The generated message from the assistant.
    pub message: Message,
    /// Reasoning content from the model (if supported and available).
    #[serde(default, skip_serializing_if = "Option::is_none", alias = "reasoning")]
    pub reasoning_content: Option<String>,
    /// Reason why the generation stopped: `"stop"`, `"length"`, `"tool_calls"`, etc.
    pub finish_reason: Option<String>,
    /// Log probability information for choice tokens (when requested via logprobs=true).
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub logprobs: Option<serde_json::Value>,
}

/// Detailed token breakdown for completions (e.g. reasoning tokens).
#[derive(Debug, Clone, Default, Serialize, Deserialize, PartialEq, Eq)]
pub struct CompletionTokensDetails {
    #[serde(default)]
    pub reasoning_tokens: Option<usize>,
    #[serde(default)]
    pub accepted_prediction_tokens: Option<usize>,
    #[serde(default)]
    pub rejected_prediction_tokens: Option<usize>,
}

impl CompletionTokensDetails {
    pub fn max_merge(&self, other: &Self) -> Self {
        Self {
            reasoning_tokens: match (self.reasoning_tokens, other.reasoning_tokens) {
                (Some(a), Some(b)) => Some(a.max(b)),
                (a, b) => a.or(b),
            },
            accepted_prediction_tokens: match (
                self.accepted_prediction_tokens,
                other.accepted_prediction_tokens,
            ) {
                (Some(a), Some(b)) => Some(a.max(b)),
                (a, b) => a.or(b),
            },
            rejected_prediction_tokens: match (
                self.rejected_prediction_tokens,
                other.rejected_prediction_tokens,
            ) {
                (Some(a), Some(b)) => Some(a.max(b)),
                (a, b) => a.or(b),
            },
        }
    }
}

/// Detailed token breakdown for prompt tokens (e.g. cached tokens).
#[derive(Debug, Clone, Default, Serialize, Deserialize, PartialEq, Eq)]
pub struct PromptTokensDetails {
    #[serde(default)]
    pub cached_tokens: Option<usize>,
}

impl PromptTokensDetails {
    pub fn max_merge(&self, other: &Self) -> Self {
        Self {
            cached_tokens: match (self.cached_tokens, other.cached_tokens) {
                (Some(a), Some(b)) => Some(a.max(b)),
                (a, b) => a.or(b),
            },
        }
    }
}

/// Helper to merge optional completion token details monotonically across snapshots.
pub fn merge_completion_details_max(
    a: Option<&CompletionTokensDetails>,
    b: Option<&CompletionTokensDetails>,
) -> Option<CompletionTokensDetails> {
    match (a, b) {
        (Some(p), Some(u)) => Some(p.max_merge(u)),
        (Some(p), None) => Some(p.clone()),
        (None, Some(u)) => Some(u.clone()),
        (None, None) => None,
    }
}

/// Helper to merge optional prompt token details monotonically across snapshots.
pub fn merge_prompt_details_max(
    a: Option<&PromptTokensDetails>,
    b: Option<&PromptTokensDetails>,
) -> Option<PromptTokensDetails> {
    match (a, b) {
        (Some(p), Some(u)) => Some(p.max_merge(u)),
        (Some(p), None) => Some(p.clone()),
        (None, Some(u)) => Some(u.clone()),
        (None, None) => None,
    }
}

/// Token usage statistics for a request/response.
///
/// Tracks the number of tokens used in the prompt, the completion,
/// and the total for billing and rate limit purposes.
///
/// # Example
///
/// ```
/// use selfware::api::types::Usage;
///
/// let usage = Usage {
///     prompt_tokens: 50,
///     completion_tokens: 30,
///     total_tokens: 80,
///     cost: None,
///     ..Default::default()
/// };
/// ```
#[derive(Debug, Clone, Default, Serialize, Deserialize)]
pub struct Usage {
    /// Number of tokens in the prompt (including system message and context).
    #[serde(default)]
    pub prompt_tokens: usize,
    /// Number of tokens in the generated completion.
    #[serde(default)]
    pub completion_tokens: usize,
    /// Total tokens used (prompt + completion).
    #[serde(default)]
    pub total_tokens: usize,
    /// Flat reasoning tokens (reported at the top level of usage by some SGLang/vLLM endpoints).
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub reasoning_tokens: Option<usize>,
    /// Details about completion tokens, including reasoning tokens.
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub completion_tokens_details: Option<CompletionTokensDetails>,
    /// Details about prompt tokens, including cached tokens.
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub prompt_tokens_details: Option<PromptTokensDetails>,
    /// Estimated reasoning tokens derived via local token counting when the provider
    /// returned reasoning content but did not attribute reasoning tokens (e.g. reported 0 or None).
    /// Kept separate from provider-reported usage for honest attribution (AGENTS.md Rule 3 & 4).
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub estimated_reasoning_tokens: Option<usize>,
    /// Provider-reported cost in USD for this call, when available (e.g.
    /// OpenRouter's `usage.cost`). `None` for providers that don't report it.
    #[serde(default)]
    pub cost: Option<f64>,
}

impl Usage {
    /// Returns provider-reported reasoning tokens from either the flat field or nested details.
    /// When an endpoint reports `Some(0)` reasoning tokens (e.g. SGLang 0.5.9 which does not attribute
    /// reasoning tokens separately from completion tokens), treat `0` as unattributed (`None`).
    /// Authoritative nested counts in `completion_tokens_details` are preserved when flat field is None.
    pub fn reported_reasoning_tokens(&self) -> Option<usize> {
        let flat = self.reasoning_tokens.filter(|&v| v > 0);
        let nested = self
            .completion_tokens_details
            .as_ref()
            .and_then(|d| d.reasoning_tokens)
            .filter(|&v| v > 0);
        flat.or(nested)
    }

    /// Returns reasoning tokens from provider-reported fields (flat or nested details),
    /// or falls back to `estimated_reasoning_tokens` if provider reporting was unattributed.
    pub fn reasoning_tokens(&self) -> Option<usize> {
        self.reported_reasoning_tokens()
            .or(self.estimated_reasoning_tokens)
    }

    /// Returns `true` if the reasoning token count is an estimate rather than
    /// a provider-reported measurement.
    pub fn is_estimated_reasoning(&self) -> bool {
        self.reported_reasoning_tokens().is_none() && self.estimated_reasoning_tokens.is_some()
    }

    /// Verify honest token usage reconciliation:
    /// Returns `true` only when the provider reported a non-zero `total_tokens`
    /// that matches `prompt_tokens + completion_tokens` without overflow. An
    /// all-zero `0/0/0` placeholder (`Usage::default()`) is never reconciled.
    pub fn is_reconciled(&self) -> bool {
        self.total_tokens > 0
            && self.prompt_tokens.checked_add(self.completion_tokens) == Some(self.total_tokens)
    }

    /// True when `Usage` satisfies the W5 numeric shape (`formal/WorkflowBounds.lean`
    /// `isCapComplete`): `prompt_tokens > 0`, `total_tokens > 0`, and
    /// `total_tokens >= prompt_tokens + completion_tokens` without overflow.
    pub fn has_w5_token_shape(&self) -> bool {
        self.prompt_tokens > 0
            && self.total_tokens > 0
            && self
                .prompt_tokens
                .checked_add(self.completion_tokens)
                .is_some_and(|sum| self.total_tokens >= sum)
            && self.has_any_tokens()
    }

    /// Effective prompt tokens evaluated by the provider for floor verification.
    /// OpenAI/OpenRouter/vLLM/SGLang report `prompt_tokens_details.cached_tokens` as
    /// a subset of `prompt_tokens` (`cached <= prompt_tokens`, `prompt + completion == total`),
    /// whereas some adapters report `cached_tokens` disjoint from uncached `prompt_tokens`.
    pub fn effective_prompt_tokens_for_floor(&self) -> usize {
        let cached = self
            .prompt_tokens_details
            .as_ref()
            .and_then(|d| d.cached_tokens)
            .unwrap_or(0);
        let cached_is_disjoint = cached > self.prompt_tokens
            || (self.total_tokens > 0
                && cached > 0
                && self
                    .prompt_tokens
                    .saturating_add(cached)
                    .saturating_add(self.completion_tokens)
                    == self.total_tokens);
        if cached_is_disjoint {
            self.prompt_tokens.saturating_add(cached)
        } else {
            self.prompt_tokens
        }
    }

    /// True when the provider reported any non-zero token field (`!(0/0/0)`).
    pub const fn has_any_tokens(&self) -> bool {
        self.prompt_tokens > 0 || self.completion_tokens > 0 || self.total_tokens > 0
    }

    /// True when `Usage` is a complete W5 provider budget receipt (`formal/WorkflowBounds.lean`
    /// `isCapComplete`): `prompt_tokens > 0`, `total_tokens > 0`, and
    /// `total_tokens >= prompt_tokens + completion_tokens` without overflow. Omitted (`0/0/0`),
    /// zero-prompt (`0/20/20`), zero-total (`30/20/0`), or under-counted (`8/2/8`, `30/20/40`)
    /// triples fail closed, while provider totals that include unsplit reasoning/system overhead
    /// (`total_tokens > prompt_tokens + completion_tokens`) are preserved.
    pub fn is_complete_for_budget(&self) -> bool {
        self.has_w5_token_shape()
    }

    /// Check against silent prompt compression/shrinking:
    /// If an expected minimum prompt token count is known, verify that effective `prompt_tokens`
    /// does not drop below it (catching silent SGLang N-gram prefill dropping or middle-out truncation).
    pub fn verifies_prompt_floor(&self, min_expected_prompt_tokens: usize) -> bool {
        if min_expected_prompt_tokens == 0 {
            return true;
        }
        let effective = self.effective_prompt_tokens_for_floor();
        effective > 0 && effective >= min_expected_prompt_tokens
    }
}

/// Minimum estimated prompt size where automatic upstream prompt-floor verification
/// activates (`>= 2_048` tokens), avoiding false positives on tiny canned mock
/// test fixtures while catching SGLang N-gram prefill collapse or middle-out drops.
pub const MIN_PROMPT_TOKENS_FOR_FLOOR_CHECK: usize = 2_048;

/// Conservative minimum prompt token floor (`estimated_prompt_tokens / 2`) when
/// `estimated_prompt_tokens >= MIN_PROMPT_TOKENS_FOR_FLOOR_CHECK`.
pub fn expected_prompt_floor_for(estimated_prompt_tokens: usize) -> Option<usize> {
    (estimated_prompt_tokens >= MIN_PROMPT_TOKENS_FOR_FLOOR_CHECK)
        .then_some(estimated_prompt_tokens / 2)
}

/// Side-channel metadata produced alongside a chat call.
///
/// Carries the exact request body that was sent (so debug capture can record
/// it without re-serializing) and the wall time spent in the HTTP / stream
/// layer.  For streaming requests, `finish_reason` and the usage fields are
/// populated from the SSE stream rather than the (synthetic) `ChatResponse`.
///
/// This is *only* exposed via the `*_with_meta` API on `ApiClient` — the
/// public `chat`/`chat_stream` signatures are unchanged.
#[derive(Debug, Clone, Default)]
pub struct ChatMetadata {
    /// The full request body that was POSTed. Includes `messages`, `tools`,
    /// `temperature`, `max_tokens`, etc. Does **not** contain credentials —
    /// those live on HTTP headers, never the body.
    pub request_body: serde_json::Value,
    /// Wall-clock duration of the WHOLE call: request send → complete
    /// response (non-streaming, including the client's internal retries) or
    /// → end of the consumed stream (streaming).
    ///
    /// On the streaming path `ApiClient::chat_stream_with_meta` returns
    /// before the body is read, so there this holds the time to headers
    /// until the stream consumer (`Agent::chat_streaming`) replaces it with
    /// the whole-call time at stream end.
    pub elapsed_ms: u64,
    /// Streaming only: send → response headers (stream established). Not a
    /// time-to-first-token — no token has arrived yet. `None` on the
    /// non-streaming path, where the phases are not observed separately.
    pub time_to_headers_ms: Option<u64>,
    /// Optional `finish_reason` from the response (`"stop"`, `"length"`,
    /// `"tool_calls"`, …). `None` when the backend doesn't report it.
    pub finish_reason: Option<String>,
    /// Prompt tokens reported by the backend, if any.
    pub prompt_tokens: Option<u32>,
    /// Completion tokens reported by the backend, if any.
    pub completion_tokens: Option<u32>,
    /// Total tokens reported by the backend (prompt + completion + reasoning,
    /// per backend convention). `None` when the backend doesn't report it.
    pub total_tokens: Option<u32>,
    /// Provider-reported cost in USD for this call, when available.
    pub cost: Option<f64>,
    /// Usage charged for this operation, including explicitly measured
    /// fallbacks. Provider-only fields above stay None when unreported.
    pub accounted_usage: Option<Usage>,
    /// Log probability information for tokens, when requested and returned.
    pub logprobs: Option<serde_json::Value>,
    /// Requested `max_tokens` before context-window clamping, when computed.
    pub requested_max_tokens: Option<usize>,
    /// Effective `max_tokens` sent on the wire after context-window clamping.
    pub effective_max_tokens: Option<usize>,
    /// True when `effective_max_tokens < requested_max_tokens`.
    pub max_tokens_clamped: bool,
    /// `Some(true)` when provider-reported prompt tokens satisfied the expected
    /// prompt floor, `Some(false)` when they dropped below it, or `None` when
    /// unreported / below the floor activation threshold.
    pub prompt_floor_verified: Option<bool>,
    /// Per-turn runtime model/backend/digest/schema attribution reported by the endpoint.
    pub runtime_attribution: Option<RuntimeExecutionAttribution>,
}

impl ChatMetadata {
    /// True when the provider explicitly reported all three token fields
    /// (`prompt_tokens`, `completion_tokens`, and `total_tokens`) with a
    /// non-zero `total_tokens`, and the resulting usage is not an all-zero
    /// `0/0/0` placeholder.
    pub fn has_complete_provider_token_usage(&self, usage: &Usage) -> bool {
        self.prompt_tokens.is_some()
            && self.completion_tokens.is_some()
            && self.total_tokens.is_some_and(|total| total > 0)
            && usage.total_tokens > 0
            && usage.has_any_tokens()
    }

    /// Metadata-level W5 cap-completeness (`formal/WorkflowBounds.lean` `isCapComplete`):
    /// all three provider token fields reported, `prompt > 0`, `total > 0`,
    /// `total >= prompt + completion` on both `ChatMetadata` and `Usage`, and
    /// `prompt_floor_verified != Some(false)`.
    pub fn is_w5_cap_complete_metadata(&self, usage: &Usage) -> bool {
        let (Some(p), Some(c), Some(t)) = (
            self.prompt_tokens,
            self.completion_tokens,
            self.total_tokens,
        ) else {
            return false;
        };
        self.has_complete_provider_token_usage(usage)
            && self.prompt_floor_verified != Some(false)
            && p > 0
            && t > 0
            && u64::from(t) >= u64::from(p).saturating_add(u64::from(c))
            && usage.has_w5_token_shape()
    }

    /// Full W5 cap-completeness predicate (`formal/WorkflowBounds.lean` `isCapComplete`)
    /// across `ChatMetadata`, `Usage`, and the completed wire `UsageAttempt`s of the call:
    /// - `!completed_attempts.is_empty()`
    /// - every completed attempt has all 3 wire token fields present
    ///   (`reported_fields.is_complete()`), raw `prompt_tokens > 0`,
    ///   raw `total_tokens > 0`, raw `total_tokens >= prompt_tokens + completion_tokens`,
    ///   and prompt-floor verification satisfied (`prompt_floor_verified != Some(false)`,
    ///   and `Some(true)` whenever an `expected_prompt_floor > 0` was armed)
    /// - `self.is_w5_cap_complete_metadata(usage)` holds (and if any completed attempt
    ///   armed an `expected_prompt_floor > 0`, `self.prompt_floor_verified == Some(true)`).
    pub fn is_w5_cap_complete(
        &self,
        usage: &Usage,
        completed_attempts: &[&super::usage::UsageAttempt],
    ) -> bool {
        if completed_attempts.is_empty() || !self.is_w5_cap_complete_metadata(usage) {
            return false;
        }
        let any_armed_floor = completed_attempts
            .iter()
            .any(|a| a.expected_prompt_floor.is_some_and(|floor| floor > 0));
        if any_armed_floor && self.prompt_floor_verified != Some(true) {
            return false;
        }
        completed_attempts.iter().all(|a| {
            let floor_ok = a.prompt_floor_verified != Some(false)
                && a.expected_prompt_floor
                    .is_none_or(|floor| floor == 0 || a.prompt_floor_verified == Some(true));
            floor_ok
                && a.reported_fields.is_complete()
                && a.raw_usage.as_ref().is_some_and(Usage::has_w5_token_shape)
        })
    }
}

/// A streaming chunk of a chat completion response.
///
/// When streaming is enabled, the API sends multiple `ChatResponseChunk`
/// objects rather than a single complete response. Each chunk contains
/// a delta (incremental update) to the message.
///
/// # Streaming vs Non-Streaming
///
/// - Non-streaming: Single `ChatResponse` with complete message
/// - Streaming: Multiple `ChatResponseChunk` objects with incremental deltas
///
/// # Example
///
/// A streaming response sends chunks like:
/// ```json
/// {"id":"chatcmpl-123","object":"chat.completion.chunk","created":1234567890,
///  "model":"gpt-4","choices":[{"index":0,"delta":{"role":"assistant"},"finish_reason":null}]}
/// ```
#[derive(Debug, Serialize, Deserialize)]
pub struct ChatResponseChunk {
    /// Unique identifier for this chat completion (shared across all chunks).
    pub id: String,
    /// Object type, typically `"chat.completion.chunk"`.
    pub object: String,
    /// Unix timestamp when the chunk was created.
    pub created: u64,
    /// The model generating the completion.
    pub model: String,
    /// List of choice deltas (usually one).
    pub choices: Vec<ChoiceDelta>,
}

/// A delta (incremental update) within a streaming chunk.
///
/// Choice deltas contain partial updates to the message being generated.
/// Multiple deltas together form the complete message.
#[derive(Debug, Serialize, Deserialize)]
pub struct ChoiceDelta {
    /// Index of this choice (0-based).
    pub index: usize,
    /// The delta containing incremental message content.
    pub delta: MessageDelta,
    /// Reason why generation stopped, if complete.
    pub finish_reason: Option<String>,
    /// Log probability information for choice delta tokens (when requested via logprobs=true).
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub logprobs: Option<serde_json::Value>,
}

/// Incremental message content in a streaming response.
///
/// Each `MessageDelta` contains partial content that should be appended
/// to build the complete message. Fields are `Option` because different
/// chunks may contain different pieces (role, content, tool_calls).
///
/// # Example
///
/// A complete streaming response might send these deltas:
/// 1. `{"role": "assistant"}` - Start of assistant message
/// 2. `{"content": "Hello"}` - First token(s)
/// 3. `{"content": " world"}` - More tokens
/// 4. `{"content": "!"}` - Final token
#[derive(Debug, Serialize, Deserialize, Default)]
pub struct MessageDelta {
    /// The role of the message (usually only present in first chunk).
    #[serde(skip_serializing_if = "Option::is_none")]
    pub role: Option<String>,
    /// Incremental text content to append.
    #[serde(skip_serializing_if = "Option::is_none")]
    pub content: Option<String>,
    /// Incremental reasoning content (if supported).
    #[serde(default, skip_serializing_if = "Option::is_none", alias = "reasoning")]
    pub reasoning_content: Option<String>,
    /// Incremental tool call updates.
    #[serde(skip_serializing_if = "Option::is_none")]
    pub tool_calls: Option<Vec<ToolCallDelta>>,
}

/// Incremental update to a tool call in a streaming response.
///
/// Tool calls in streaming mode arrive in pieces across multiple chunks.
/// The `index` identifies which tool call this delta belongs to, and
/// the other fields contain partial data.
#[derive(Debug, Serialize, Deserialize)]
pub struct ToolCallDelta {
    /// Index of the tool call being updated.
    pub index: usize,
    /// Partial or complete tool call ID.
    pub id: Option<String>,
    /// Type of call (usually `"function"`).
    #[serde(rename = "type")]
    pub call_type: Option<String>,
    /// Partial function call details.
    pub function: Option<FunctionDelta>,
}

/// Incremental update to function call arguments in a streaming response.
///
/// Function arguments in streaming mode are sent as partial JSON strings
/// that need to be concatenated to form the complete arguments object.
#[derive(Debug, Serialize, Deserialize)]
pub struct FunctionDelta {
    /// Partial or complete function name.
    pub name: Option<String>,
    /// Partial JSON arguments string (concatenate across chunks).
    pub arguments: Option<String>,
}

/// Request for a legacy completion (non-chat) endpoint.
///
/// Legacy completions generate text based on a prompt without the
/// structured message format of chat completions.
///
/// # Note
///
/// Chat completions are preferred for most use cases. Legacy completions
/// are supported for backward compatibility.
///
/// # Example
///
/// ```
/// use selfware::api::types::CompletionRequest;
///
/// let request = CompletionRequest {
///     model: "text-davinci-003".to_string(),
///     prompt: "Once upon a time".to_string(),
///     max_tokens: Some(100),
///     temperature: Some(0.7),
///     top_p: Some(1.0),
///     stop: Some(vec!["\n\n".to_string()]),
/// };
/// ```
#[derive(Debug, Clone, Serialize, Deserialize)]
pub struct CompletionRequest {
    /// Model ID to use for completion.
    pub model: String,
    /// The prompt text to complete.
    pub prompt: String,
    /// Maximum number of tokens to generate.
    #[serde(skip_serializing_if = "Option::is_none")]
    pub max_tokens: Option<usize>,
    /// Sampling temperature (0.0 to 2.0, higher = more random).
    #[serde(skip_serializing_if = "Option::is_none")]
    pub temperature: Option<f32>,
    /// Nucleus sampling parameter (0.0 to 1.0).
    #[serde(skip_serializing_if = "Option::is_none")]
    pub top_p: Option<f32>,
    /// Stop sequences that will end generation.
    #[serde(skip_serializing_if = "Option::is_none")]
    pub stop: Option<Vec<String>>,
}

/// Response from a legacy completion request.
///
/// Contains the generated text completions and usage statistics.
/// Unlike chat completions, these return plain text rather than messages.
#[derive(Debug, Clone, Serialize, Deserialize)]
pub struct CompletionResponse {
    /// Unique identifier for this completion.
    pub id: String,
    /// Object type, typically `"text_completion"`.
    pub object: String,
    /// Unix timestamp when the response was created.
    pub created: u64,
    /// The model used for generation.
    pub model: String,
    /// List of completion choices.
    pub choices: Vec<CompletionChoice>,
    /// Token usage statistics (optional in legacy API).
    pub usage: Option<Usage>,
}

/// A single completion choice in a legacy completion response.
///
/// Contains the generated text and metadata about why generation stopped.
#[derive(Debug, Clone, Serialize, Deserialize)]
pub struct CompletionChoice {
    /// The generated text completion.
    pub text: String,
    /// Index of this choice (0-based).
    pub index: usize,
    /// Reason why generation stopped.
    pub finish_reason: Option<String>,
}

#[cfg(test)]
#[path = "../../tests/unit/api/types/types_test.rs"]
mod tests;
