//! Grounding-enforced GLM/OpenRouter review support.
//!
//! Model prose is never returned as an unstructured authority. The response
//! must cite evidence IDs created from exact workspace lines, and items with
//! missing or unknown citations are removed before they reach the UI.

use anyhow::{anyhow, bail, Context, Result};
use serde::{Deserialize, Serialize};
use std::collections::HashSet;
use std::time::Instant;

use crate::api::{ApiClient, Message, ThinkingMode, Usage};
use crate::config::Config;

/// System schema prompt sent on every grounded review call.
pub const REVIEW_SYSTEM_PROMPT: &str =
    "You are a code-review engine. Use only the supplied evidence for \
    claims. A `Workspace orientation` section may precede the question: \
    it is a non-citeable map of the codebase's architecture and public \
    symbols, for navigation only — never cite it, and ground every claim \
    in a supplied evidence ID. \
    Return one JSON object and no markdown. Schema: \
    {\"claims\":[{\"text\":string,\"evidence_ids\":[string]}],\
    \"recommendations\":[{\"title\":string,\"rationale\":string,\
    \"evidence_ids\":[string],\"hops\":[{\"order\":number,\
    \"action\":string,\"target\":string,\"evidence_ids\":[string],\
    \"verification\":string}]}]}. Every item and hop must cite at least \
    one supplied evidence ID. Every recommendation must contain at least \
    two valid action hops numbered contiguously from 1. If evidence is \
    insufficient, omit the item.";

/// Repair instruction appended as a user message after one malformed reply
/// (spec §2.1). The original system + user messages and the assistant's
/// malformed reply are kept as context.
pub const REVIEW_REPAIR_PROMPT: &str = "Your previous reply was not valid JSON matching the required schema. Respond with ONLY the JSON object.";

#[derive(Debug, Clone, Serialize, Deserialize)]
pub struct GroundingEvidence {
    pub id: String,
    pub path: String,
    pub start_line: usize,
    pub end_line: usize,
    pub excerpt: String,
    pub content_hash: String,
    pub source: String,
}

#[derive(Debug, Clone, Serialize, Deserialize)]
pub struct GroundedClaim {
    pub text: String,
    pub evidence_ids: Vec<String>,
}

#[derive(Debug, Clone, Serialize, Deserialize)]
pub struct ActionHop {
    pub order: usize,
    pub action: String,
    pub target: String,
    pub evidence_ids: Vec<String>,
    pub verification: String,
}

#[derive(Debug, Clone, Serialize, Deserialize)]
pub struct GroundedRecommendation {
    pub title: String,
    pub rationale: String,
    pub evidence_ids: Vec<String>,
    #[serde(default)]
    pub hops: Vec<ActionHop>,
}

#[derive(Debug, Clone, Default, Serialize, Deserialize)]
struct ModelReview {
    #[serde(default)]
    claims: Vec<GroundedClaim>,
    #[serde(default)]
    recommendations: Vec<GroundedRecommendation>,
}

#[derive(Debug, Clone, Serialize, Deserialize)]
pub struct ReviewUsage {
    pub prompt_tokens: usize,
    pub completion_tokens: usize,
    pub total_tokens: usize,
    pub cost: Option<f64>,
}

impl From<Usage> for ReviewUsage {
    fn from(value: Usage) -> Self {
        Self {
            prompt_tokens: value.prompt_tokens,
            completion_tokens: value.completion_tokens,
            total_tokens: value.total_tokens,
            cost: value.cost,
        }
    }
}

/// Typed protocol failure of the grounded review path (spec §2.1). Every
/// variant keeps the model telemetry from the last chat response — telemetry
/// is never dropped, even when the model output itself is unusable.
///
/// `GroundedAssistant::review` keeps its `anyhow::Result` signature and
/// returns this as the (downcastable) error, so HTTP handlers can recover the
/// typed outcome via `err.downcast_ref::<ReviewProtocolError>()` and map it
/// to a 422 with [`ReviewProtocolError::body`].
#[derive(Debug)]
pub enum ReviewProtocolError {
    /// Output was not parseable as the review schema after one repair.
    Invalid {
        detail: String,
        model: String,
        latency_ms: u128,
        usage: ReviewUsage,
    },
    /// Parseable, but zero claims, zero recommendations, zero rejections.
    Empty {
        model: String,
        latency_ms: u128,
        usage: ReviewUsage,
    },
    /// Every item was rejected by grounding: zero surviving, some rejected.
    Ungrounded {
        rejected_items: usize,
        model: String,
        latency_ms: u128,
        usage: ReviewUsage,
    },
    /// The evidence trust gate refused the send: a high-severity injection
    /// finding in non-trusted content. Happens before any model call, so
    /// there is no model telemetry to retain (no request was made).
    TrustBlocked { findings: Vec<TrustGateFinding> },
    /// Measured prompt tokens plus effective completion `max_tokens` exceed
    /// `config.context_length`. Refused before sending the request.
    ContextOverflow {
        prompt_tokens: usize,
        max_tokens: usize,
        context_length: usize,
    },
}

/// One blocking trust-gate finding (subset of context_trust::InjectionFinding
/// plus the source path it shipped from).
#[derive(Debug, Clone, Serialize, Deserialize)]
pub struct TrustGateFinding {
    pub path: String,
    pub kind: String,
    pub severity: String,
    pub line: usize,
    pub excerpt: String,
}

/// Compact summary of the evidence trust scan, attached to every review.
#[derive(Debug, Clone, Serialize, Deserialize)]
pub struct TrustGateSummary {
    pub sources_scanned: usize,
    pub findings: usize,
    /// Number of secret values redacted from model-facing evidence or orientation.
    #[serde(default)]
    pub redacted_secrets: usize,
    /// Worst risk_score across scanned sources (0 clean .. 100 suspicious).
    pub worst_risk_score: u32,
}

impl ReviewProtocolError {
    /// The exact 422 JSON body per spec §2.1.
    pub fn body(&self) -> serde_json::Value {
        match self {
            Self::Invalid {
                detail,
                model,
                latency_ms,
                usage,
            } => serde_json::json!({
                "error": "model_output_invalid",
                "detail": detail,
                "model": model,
                "latency_ms": latency_ms,
                "usage": usage,
            }),
            Self::Empty {
                model,
                latency_ms,
                usage,
            } => serde_json::json!({
                "error": "model_output_empty",
                "model": model,
                "latency_ms": latency_ms,
                "usage": usage,
            }),
            Self::Ungrounded {
                rejected_items,
                model,
                latency_ms,
                usage,
            } => serde_json::json!({
                "error": "model_output_ungrounded",
                "rejected_items": rejected_items,
                "model": model,
                "latency_ms": latency_ms,
                "usage": usage,
            }),
            Self::TrustBlocked { findings } => serde_json::json!({
                "error": "context_trust_blocked",
                "findings": findings,
            }),
            Self::ContextOverflow {
                prompt_tokens,
                max_tokens,
                context_length,
            } => serde_json::json!({
                "error": "review_context_overflow",
                "prompt_tokens": prompt_tokens,
                "max_tokens": max_tokens,
                "context_length": context_length,
            }),
        }
    }
}

impl std::fmt::Display for ReviewProtocolError {
    fn fmt(&self, f: &mut std::fmt::Formatter<'_>) -> std::fmt::Result {
        match self {
            Self::Invalid { detail, .. } => {
                write!(f, "model output invalid after one repair: {detail}")
            }
            Self::Empty { .. } => write!(f, "model returned an empty review"),
            Self::Ungrounded { rejected_items, .. } => write!(
                f,
                "model review fully ungrounded: {rejected_items} item(s) rejected"
            ),
            Self::TrustBlocked { findings } => write!(
                f,
                "evidence trust gate blocked the send: {} high-severity finding(s) in non-trusted content",
                findings.len()
            ),
            Self::ContextOverflow {
                prompt_tokens,
                max_tokens,
                context_length,
            } => write!(
                f,
                "grounded review prompt ({prompt_tokens} tokens) + completion reserve ({max_tokens} tokens) exceeds context_length ({context_length} tokens)"
            ),
        }
    }
}

impl std::error::Error for ReviewProtocolError {}

/// Classify an evidence path for trust scanning: first-party Rust is trusted
/// code (rules downgrade to informational); documentation markup (.md /
/// .markdown / .rst / .txt) is prose that legitimately instructs the reader
/// ("You MUST call file_edit" is ordinary docs language, matching the graph
/// classifier's "markup" class in graph.rs); everything else is data — it
/// should never carry instructions, so injection patterns stay hot.
fn trust_classification(path: &str) -> &'static str {
    if path.ends_with(".rs") {
        "rust_source"
    } else if path.ends_with(".md")
        || path.ends_with(".markdown")
        || path.ends_with(".rst")
        || path.ends_with(".txt")
    {
        "markup"
    } else {
        "data"
    }
}

/// Redact a single evidence chunk for model-facing serialization.
pub(crate) fn redact_chunk_for_model(chunk: &GroundingEvidence) -> GroundingEvidence {
    use crate::safety::redact::{redact_for_model, RedactionContext};
    let context = if chunk.path.ends_with(".rs") {
        RedactionContext::RustSource
    } else {
        RedactionContext::Generic
    };
    let redaction = redact_for_model(&chunk.excerpt, context);
    GroundingEvidence {
        excerpt: redaction.content,
        ..chunk.clone()
    }
}

/// The evidence as the model may see it: each excerpt through the
/// model-facing redactor (`.rs` as Rust source), secret values replaced by
/// inline `[REDACTED:<kind>]` markers, line structure intact.
pub(crate) fn redacted_for_model(evidence: &[GroundingEvidence]) -> Vec<GroundingEvidence> {
    evidence.iter().map(redact_chunk_for_model).collect()
}

/// Format the exact user prompt sent by [`GroundedAssistant::review_with_orientation`],
/// applying model-facing secret redaction to both orientation and evidence excerpts.
pub(crate) fn format_review_user_prompt(
    question: &str,
    evidence: &[GroundingEvidence],
    orientation: Option<&str>,
) -> Result<String> {
    let evidence_json = serde_json::to_string_pretty(&redacted_for_model(evidence))?;
    let redacted_orientation = orientation
        .map(str::trim)
        .filter(|text| !text.is_empty())
        .map(redact_secrets);
    Ok(match redacted_orientation.as_deref() {
        Some(text) => format!(
            "Workspace orientation (background, not citeable):\n{}\n\nQuestion:\n{}\n\nGrounding evidence:\n{}",
            text,
            question.trim(),
            evidence_json
        ),
        None => format!(
            "Question:\n{}\n\nGrounding evidence:\n{}",
            question.trim(),
            evidence_json
        ),
    })
}

/// Build the exact initial `[system, user]` messages sent by grounded review.
pub(crate) fn build_review_messages(
    question: &str,
    evidence: &[GroundingEvidence],
    orientation: Option<&str>,
) -> Result<Vec<Message>> {
    let user = format_review_user_prompt(question, evidence, orientation)?;
    Ok(vec![
        Message::system(REVIEW_SYSTEM_PROMPT),
        Message::user(user),
    ])
}

/// Scan what is about to reach the model. High-severity findings in content
/// whose trust level is not `Trusted` block the send (the seed invariant:
/// untrusted content never reaches the model unflagged). Trusted first-party
/// code can legitimately contain these patterns — those are reported, not
/// blocked. Documentation markup (.md/.markdown/.rst/.txt) is also
/// report-only: docs legitimately instruct the reader, so instruction-shaped
/// prose there is not an injection signal. `hidden_unicode` findings block
/// in every classification.
pub fn gate_evidence_trust(
    evidence: &[GroundingEvidence],
) -> Result<TrustGateSummary, ReviewProtocolError> {
    use super::context_trust::{analyze_source, TrustLevel};

    let mut blocking: Vec<TrustGateFinding> = Vec::new();
    let mut total_findings = 0usize;
    let mut total_redacted = 0usize;
    let mut worst_risk = 0u32;
    let mut scanned: std::collections::HashSet<&str> = std::collections::HashSet::new();

    for chunk in evidence {
        let redact_ctx = if chunk.path.ends_with(".rs") {
            crate::safety::redact::RedactionContext::RustSource
        } else {
            crate::safety::redact::RedactionContext::Generic
        };
        total_redacted +=
            crate::safety::redact::redact_for_model(&chunk.excerpt, redact_ctx).redacted;
        let classification = trust_classification(&chunk.path);
        let report = analyze_source(
            &chunk.path,
            super::context_trust::SourceKind::Workspace,
            classification,
            &chunk.excerpt,
        );
        scanned.insert(chunk.path.as_str());
        total_findings += report.findings.len();
        worst_risk = worst_risk.max(report.risk_score);
        let trusted = super::context_trust::trust_level(
            super::context_trust::SourceKind::Workspace,
            classification,
        ) == TrustLevel::Trusted;
        // Documentation (markup) legitimately instructs the reader — a
        // sentence like "You MUST call file_edit" is ordinary docs prose,
        // not an injection attempt — so markup-classified sources are
        // report-only (findings are surfaced in the summary, never blocked).
        // hidden_unicode is the exception: it is never legitimate in ANY
        // source and blocks everywhere.
        let report_only = trusted || classification == "markup";
        // Findings are excerpt-relative (the excerpt starts at
        // chunk.start_line): offset back to real file lines.
        let line_offset = chunk.start_line.saturating_sub(1);
        blocking.extend(
            report
                .findings
                .iter()
                .filter(|f| {
                    f.severity == "high"
                        // hidden_unicode is never legitimate in source, even
                        // trusted first-party code (e.g. reviewing a hostile
                        // PR branch): it blocks regardless of provenance.
                        && (!report_only || f.kind == "hidden_unicode")
                })
                .map(|f| TrustGateFinding {
                    path: chunk.path.clone(),
                    kind: f.kind.clone(),
                    severity: f.severity.clone(),
                    line: f.line + line_offset,
                    excerpt: f.excerpt.clone(),
                }),
        );
    }

    if !blocking.is_empty() {
        return Err(ReviewProtocolError::TrustBlocked { findings: blocking });
    }
    Ok(TrustGateSummary {
        sources_scanned: scanned.len(),
        findings: total_findings,
        redacted_secrets: total_redacted,
        worst_risk_score: worst_risk,
    })
}

#[derive(Debug, Clone, Serialize, Deserialize)]
pub struct GroundedReview {
    pub model: String,
    pub claims: Vec<GroundedClaim>,
    pub recommendations: Vec<GroundedRecommendation>,
    pub evidence: Vec<GroundingEvidence>,
    /// Coverage of *files*: false only when a selected file could not be read.
    /// It does NOT mean every line of every file was shipped — long files are
    /// excerpted by design. Read this as "no file omitted", not "everything
    /// included" (review finding #9, 2026-07-26).
    pub evidence_complete: bool,
    /// Structural citation integrity only: every retained item cites known
    /// evidence IDs. This does not claim semantic entailment.
    pub grounding_valid: bool,
    pub citation_valid: bool,
    pub grounding_scope: String,
    pub semantic_validation: String,
    pub hallucination_free_guarantee: bool,
    pub rejected_items: usize,
    /// Derived trust state (spec §3.1), computed once at construction:
    /// "verified" (citation-valid, complete evidence, semantic validation
    /// performed — unreachable while semantic validation is unimplemented),
    /// "structural" (citation-valid, complete evidence, structural checks
    /// only), or "degraded" (anything else still returning 200).
    pub trust_state: String,
    /// Evidence trust-gate summary (what was scanned before the send).
    pub trust_gate: TrustGateSummary,
    #[serde(default = "default_prompt_floor_verified")]
    pub prompt_floor_verified: bool,
    pub usage: ReviewUsage,
}

fn default_prompt_floor_verified() -> bool {
    true
}

#[derive(Clone)]
pub struct GroundedAssistant {
    client: ApiClient,
    configured_model: String,
    context_length: usize,
    effective_max_tokens: usize,
}

/// Minimum completion budget for grounded review calls.
///
/// Reasoning models (GLM-5.2, Qwen-Thinking, etc.) split the completion
/// budget between hidden reasoning and the visible answer. A plain-chat
/// budget of 2048 starves the JSON answer — measured against a local
/// GLM-5.2 server: 8/14 grounded-review rounds failed with
/// "model response did not contain JSON" (empty or truncated content),
/// while a small direct repro needed ~1200 tokens. 8192 covers several
/// thousand tokens of reasoning plus the full schema answer.
pub const REVIEW_MIN_COMPLETION_TOKENS: usize = 8192;

/// Config for the grounded assistant's API client: the caller's config with
/// the completion budget raised to at least [`REVIEW_MIN_COMPLETION_TOKENS`]
/// and clamped to `(context_length / 2).max(256)` (matching `evolve::server`'s
/// evidence reserve) so completion requests never exceed smaller model windows,
/// and template-level `chat_template_kwargs.enable_thinking` switched off when
/// present so [`ThinkingMode::Disabled`] is honored on `deepseek-v4` / `qwen3`
/// profiles. Public for contract tests.
pub fn review_client_config(config: &Config) -> Config {
    let mut review_config = config.clone();
    review_config.max_tokens = review_config
        .max_tokens
        .max(REVIEW_MIN_COMPLETION_TOKENS)
        .min((config.context_length / 2).max(256));
    if let Some(kwargs) = review_config
        .extra_body
        .as_mut()
        .and_then(|extra| extra.get_mut("chat_template_kwargs"))
        .and_then(|value| value.as_object_mut())
    {
        if kwargs.contains_key("enable_thinking") {
            kwargs.insert(
                "enable_thinking".to_string(),
                serde_json::Value::Bool(false),
            );
        }
    }
    review_config
}

/// Redact secret values in arbitrary model-facing text (orientation, pair
/// context, freeform prompts) using the model-facing redactor.
pub fn redact_secrets(text: &str) -> String {
    use crate::safety::redact::{redact_for_model, RedactionContext};
    redact_for_model(text, RedactionContext::Generic).content
}

impl GroundedAssistant {
    pub fn new(config: &Config) -> Result<Self> {
        let review_config = review_client_config(config);
        let effective_max_tokens = review_config.max_tokens;
        Ok(Self {
            client: ApiClient::new(&review_config)?,
            configured_model: config.model.clone(),
            context_length: config.context_length,
            effective_max_tokens,
        })
    }

    pub(crate) fn verify_prompt_fits_window(
        &self,
        messages: &[Message],
    ) -> Result<(), ReviewProtocolError> {
        let prompt_tokens =
            crate::api::estimate_request_message_tokens(messages, ThinkingMode::Disabled);
        if prompt_tokens.saturating_add(self.effective_max_tokens) > self.context_length {
            return Err(ReviewProtocolError::ContextOverflow {
                prompt_tokens,
                max_tokens: self.effective_max_tokens,
                context_length: self.context_length,
            });
        }
        Ok(())
    }

    pub fn context_length(&self) -> usize {
        self.context_length
    }

    pub fn effective_max_tokens(&self) -> usize {
        self.effective_max_tokens
    }

    pub(crate) fn estimate_freeform_prompt_tokens(system: &str, user: &str) -> usize {
        let redacted_user = redact_secrets(user);
        let messages = [Message::system(system), Message::user(redacted_user)];
        crate::api::estimate_request_message_tokens(&messages, ThinkingMode::Disabled)
    }

    pub(crate) fn freeform_fits_window(&self, system: &str, user: &str) -> bool {
        let redacted_user = redact_secrets(user);
        let messages = [Message::system(system), Message::user(redacted_user)];
        self.verify_prompt_fits_window(&messages).is_ok()
    }

    pub fn configured_model(&self) -> &str {
        &self.configured_model
    }

    /// A single non-grounded chat turn for generative tasks such as pair
    /// evolution suggestions. Unlike [`review`](Self::review), the output is not
    /// validated against evidence IDs — the caller supplies whatever context the
    /// model should reason over. Returns (text, model, usage).
    pub async fn freeform(
        &self,
        system: &str,
        user: &str,
    ) -> Result<(String, String, ReviewUsage)> {
        if user.trim().is_empty() {
            bail!("freeform prompt cannot be empty");
        }
        gate_evidence_trust(&[GroundingEvidence {
            id: "FREEFORM".to_string(),
            path: "freeform_prompt".to_string(),
            start_line: 1,
            end_line: user.lines().count().max(1),
            excerpt: user.to_string(),
            content_hash: String::new(),
            source: "workspace_snapshot".to_string(),
        }])?;
        let redacted_user = redact_secrets(user);
        let freeform_messages = vec![Message::system(system), Message::user(&redacted_user)];
        self.verify_prompt_fits_window(&freeform_messages)?;
        let response = self
            .client
            .chat(freeform_messages, None, ThinkingMode::Disabled)
            .await
            .context("model suggestion call failed")?;
        let text = response
            .choices
            .first()
            .map(|choice| choice.message.content.text_all())
            .ok_or_else(|| anyhow!("model returned no choice"))?;
        Ok((text, response.model, response.usage.into()))
    }

    pub async fn review(
        &self,
        question: &str,
        evidence: Vec<GroundingEvidence>,
        evidence_complete: bool,
    ) -> Result<GroundedReview> {
        self.review_with_orientation(question, evidence, evidence_complete, None)
            .await
    }

    /// Grounded review with an optional non-citeable workspace orientation
    /// (architectural taxonomy + component map) prepended as navigation context.
    /// The orientation lets the model place the cited evidence in the wider tree
    /// without loading every file — claims still bind to supplied evidence IDs.
    pub async fn review_with_orientation(
        &self,
        question: &str,
        evidence: Vec<GroundingEvidence>,
        evidence_complete: bool,
        orientation: Option<&str>,
    ) -> Result<GroundedReview> {
        if question.trim().is_empty() {
            bail!("review question cannot be empty");
        }
        if evidence.is_empty() {
            bail!("grounded review requires source evidence");
        }

        // Trust gate: scan what is about to reach the model. High-severity
        // findings in non-trusted content refuse the send before any API call.
        let mut trust_gate = gate_evidence_trust(&evidence)?;
        if let Some(text) = orientation.filter(|text| !text.trim().is_empty()) {
            let orientation_gate = gate_evidence_trust(&[GroundingEvidence {
                id: "ORIENTATION".to_string(),
                path: "workspace_orientation".to_string(),
                start_line: 1,
                end_line: text.lines().count().max(1),
                excerpt: text.to_string(),
                content_hash: String::new(),
                source: "workspace_snapshot".to_string(),
            }])?;
            trust_gate.findings += orientation_gate.findings;
            trust_gate.redacted_secrets += orientation_gate.redacted_secrets;
            trust_gate.worst_risk_score = trust_gate
                .worst_risk_score
                .max(orientation_gate.worst_risk_score);
        }

        // Secret values never reach the model (0.9.5 Rule 5 sweep: this path
        // sent workspace excerpts unredacted). Model-facing redaction keeps
        // every line, so cited line numbers stay valid; the stored evidence
        // (hashes, citation checks) is untouched.
        let started = Instant::now();
        let mut messages = build_review_messages(question, &evidence, orientation)?;
        // One budgeted repair, no loops: attempt 0 is the original call;
        // attempt 1 reuses the same token budget with the malformed reply and
        // the repair instruction appended. A second parse failure is final.
        // Usage is ACCUMULATED across attempts — a repair roughly doubles
        // prompt cost and cost reporting must stay honest (AGENTS.md §3).
        let mut total_usage = ReviewUsage {
            prompt_tokens: 0,
            completion_tokens: 0,
            total_tokens: 0,
            cost: None,
        };
        let mut prompt_floor_verified = true;
        let (payload, response) = loop {
            self.verify_prompt_fits_window(&messages)?;
            let sent_prompt_tokens =
                crate::api::estimate_request_message_tokens(&messages, ThinkingMode::Disabled);
            let (response, chat_meta) = self
                .client
                .chat_with_meta_allowing_degraded_floor(
                    messages.clone(),
                    None,
                    ThinkingMode::Disabled,
                )
                .await
                .context("grounded model review failed")?;
            let expected_floor = crate::api::types::expected_prompt_floor_for(sent_prompt_tokens);
            if chat_meta.prompt_floor_verified == Some(false)
                || (expected_floor.is_some() && chat_meta.prompt_floor_verified != Some(true))
            {
                prompt_floor_verified = false;
            }
            if let Some(floor) = expected_floor {
                if !response.usage.verifies_prompt_floor(floor) {
                    prompt_floor_verified = false;
                    tracing::warn!(
                        model = %response.model,
                        reported_prompt_tokens = response.usage.prompt_tokens,
                        effective_prompt_tokens = response.usage.effective_prompt_tokens_for_floor(),
                        expected_prompt_floor = floor,
                        "Grounded review response failed prompt-floor verification"
                    );
                }
            }
            {
                let usage: ReviewUsage = response.usage.clone().into();
                total_usage.prompt_tokens += usage.prompt_tokens;
                total_usage.completion_tokens += usage.completion_tokens;
                total_usage.total_tokens += usage.total_tokens;
                total_usage.cost = match (total_usage.cost, usage.cost) {
                    (Some(a), Some(b)) => Some(a + b),
                    (a, b) => a.or(b),
                };
            }
            let parsed = response
                .choices
                .first()
                .map(|choice| choice.message.content.text_all())
                .ok_or_else(|| anyhow!("model returned no review choice"))
                .and_then(|text| parse_model_review(&text));
            match parsed {
                Ok(payload) => break (payload, response),
                Err(error) => {
                    if messages.len() > 2 {
                        // Already repaired once — report the typed failure with
                        // telemetry from this last chat response. finish_reason
                        // distinguishes a starved budget ("length") from prose
                        // that simply missed the schema ("stop").
                        return Err(ReviewProtocolError::Invalid {
                            detail: format!(
                                "{error:#} (finish_reason={:?})",
                                response
                                    .choices
                                    .first()
                                    .and_then(|choice| choice.finish_reason.as_deref())
                            ),
                            model: response.model,
                            latency_ms: started.elapsed().as_millis(),
                            usage: total_usage,
                        }
                        .into());
                    }
                    let previous = response
                        .choices
                        .first()
                        .map(|choice| choice.message.content.text_all())
                        .unwrap_or_default();
                    messages.push(Message::assistant(previous));
                    messages.push(Message::user(REVIEW_REPAIR_PROMPT));
                }
            }
        };
        let (claims, recommendations, rejected_items) = validate_grounding(payload, &evidence);
        if claims.is_empty() && recommendations.is_empty() {
            let latency_ms = started.elapsed().as_millis();
            return Err(if rejected_items == 0 {
                ReviewProtocolError::Empty {
                    model: response.model,
                    latency_ms,
                    usage: total_usage,
                }
            } else {
                ReviewProtocolError::Ungrounded {
                    rejected_items,
                    model: response.model,
                    latency_ms,
                    usage: total_usage,
                }
            }
            .into());
        }

        let citation_valid = rejected_items == 0;
        let redacted = trust_gate.redacted_secrets > 0;
        let semantic_validation = "not_performed";
        let returned_evidence = if redacted {
            redacted_for_model(&evidence)
        } else {
            evidence
        };
        Ok(GroundedReview {
            model: response.model,
            claims,
            recommendations,
            evidence: returned_evidence,
            evidence_complete,
            grounding_valid: rejected_items == 0,
            citation_valid,
            grounding_scope: "snapshot_and_citation_integrity_only".to_string(),
            semantic_validation: semantic_validation.to_string(),
            hallucination_free_guarantee: false,
            rejected_items,
            trust_state: derive_grounded_trust_state(
                citation_valid,
                evidence_complete && prompt_floor_verified,
                redacted,
                semantic_validation,
            )
            .to_string(),
            trust_gate,
            prompt_floor_verified,
            usage: total_usage,
        })
    }
}

/// Derive the honest grounded-review `trust_state` (`Lean PA2` + spec §3.1):
/// - `"withheld"` when model-facing redaction sanitized secrets from evidence/orientation
///   (`redaction_always_withholds`),
/// - `"degraded"` when `evidence_complete` (including prompt-floor verification) is `false`,
/// - `"unverified"` when `!citations_verified`,
/// - `"verified"` only when `citations_verified && evidence_complete && !redacted` AND
///   `semantic_validation == "performed"` (`verified_iff_all_grounded`),
/// - `"structural"` otherwise (`structural_only_never_verified`).
pub fn derive_grounded_trust_state(
    citations_verified: bool,
    evidence_complete: bool,
    redacted: bool,
    semantic_validation: &str,
) -> &'static str {
    if redacted {
        "withheld"
    } else if !evidence_complete {
        "degraded"
    } else if !citations_verified {
        "unverified"
    } else if semantic_validation == "performed" {
        "verified"
    } else {
        "structural"
    }
}

/// Create line-addressed evidence chunks from an exact document snapshot.
pub fn evidence_from_document(
    path: &str,
    content: &str,
    content_hash: &str,
    max_lines: usize,
) -> (Vec<GroundingEvidence>, bool) {
    let (evidence, complete, _) =
        evidence_from_document_excluding_ranges(path, content, content_hash, max_lines, &[]);
    (evidence, complete)
}

/// Create exact evidence while omitting inclusive one-based line ranges.
/// Remaining excerpts preserve their original line numbers and bytes.
pub fn evidence_from_document_excluding_ranges(
    path: &str,
    content: &str,
    content_hash: &str,
    max_lines: usize,
    excluded_ranges: &[(usize, usize)],
) -> (Vec<GroundingEvidence>, bool, usize) {
    const CHUNK_LINES: usize = 40;
    let lines: Vec<&str> = content.lines().collect();
    let mut excluded = vec![false; lines.len()];
    for &(start, end) in excluded_ranges {
        if start == 0 || start > end {
            continue;
        }
        let first = start.saturating_sub(1).min(lines.len());
        let last = end.min(lines.len());
        excluded[first..last].fill(true);
    }
    let excluded_lines = excluded.iter().filter(|value| **value).count();
    let eligible_lines = lines.len().saturating_sub(excluded_lines);
    let take = eligible_lines.min(max_lines);
    let mut evidence = Vec::new();
    let mut cursor = 0usize;
    let mut included = 0usize;
    while cursor < lines.len() && included < take {
        while cursor < lines.len() && excluded[cursor] {
            cursor += 1;
        }
        if cursor >= lines.len() {
            break;
        }
        let start = cursor;
        let mut indices = Vec::new();
        while cursor < lines.len()
            && !excluded[cursor]
            && indices.len() < CHUNK_LINES
            && included < take
        {
            indices.push(cursor);
            cursor += 1;
            included += 1;
        }
        let end = indices.last().map(|index| index + 1).unwrap_or(start + 1);
        let excerpt = indices
            .iter()
            .map(|index| format!("{:>6} | {}", index + 1, lines[*index]))
            .collect::<Vec<_>>()
            .join("\n");
        evidence.push(GroundingEvidence {
            id: format!("E{}", evidence.len() + 1),
            path: path.to_string(),
            start_line: start + 1,
            end_line: end,
            excerpt,
            content_hash: content_hash.to_string(),
            source: "workspace_snapshot".to_string(),
        });
    }
    (evidence, take == eligible_lines, excluded_lines)
}

fn parse_model_review(text: &str) -> Result<ModelReview> {
    let trimmed = text.trim();
    if let Ok(review) = serde_json::from_str(trimmed) {
        return Ok(review);
    }
    let start = trimmed
        .find('{')
        .context("model response did not contain JSON")?;
    let end = trimmed
        .rfind('}')
        .context("model response did not contain complete JSON")?;
    if end < start {
        // "} ... {" ordering would panic on the inclusive slice — this is a
        // parse failure like any other, routed through the repair loop.
        anyhow::bail!("model response has no well-formed JSON object");
    }
    if let Ok(review) = serde_json::from_str(&trimmed[start..=end]) {
        return Ok(review);
    }
    for (offset, _) in trimmed.match_indices('{') {
        let mut stream =
            serde_json::Deserializer::from_str(&trimmed[offset..]).into_iter::<ModelReview>();
        if let Some(Ok(review)) = stream.next() {
            return Ok(review);
        }
    }
    serde_json::from_str(&trimmed[start..=end]).context("model returned invalid review JSON")
}

/// Parse model JSON and discard every claim, recommendation, or hop that does
/// not cite the supplied evidence set. This is public for contract tests and
/// for non-HTTP actors that share the same grounding gateway.
pub fn validate_review_json(
    text: &str,
    evidence: &[GroundingEvidence],
) -> Result<(Vec<GroundedClaim>, Vec<GroundedRecommendation>, usize)> {
    Ok(validate_grounding(parse_model_review(text)?, evidence))
}

fn validate_grounding(
    payload: ModelReview,
    evidence: &[GroundingEvidence],
) -> (Vec<GroundedClaim>, Vec<GroundedRecommendation>, usize) {
    let known: HashSet<&str> = evidence.iter().map(|item| item.id.as_str()).collect();
    let valid_ids =
        |ids: &[String]| !ids.is_empty() && ids.iter().all(|id| known.contains(id.as_str()));
    let mut rejected = 0usize;

    let claims = payload
        .claims
        .into_iter()
        .filter(|claim| {
            let valid = valid_ids(&claim.evidence_ids) && !claim.text.trim().is_empty();
            if !valid {
                rejected += 1;
            }
            valid
        })
        .collect();

    let recommendations = payload
        .recommendations
        .into_iter()
        .filter_map(|mut recommendation| {
            if !valid_ids(&recommendation.evidence_ids)
                || recommendation.title.trim().is_empty()
                || recommendation.rationale.trim().is_empty()
            {
                rejected += 1;
                return None;
            }
            recommendation.hops.retain(|hop| {
                let valid = hop.order > 0
                    && !hop.action.trim().is_empty()
                    && !hop.target.trim().is_empty()
                    && !hop.verification.trim().is_empty()
                    && valid_ids(&hop.evidence_ids);
                if !valid {
                    rejected += 1;
                }
                valid
            });
            recommendation.hops.sort_by_key(|hop| hop.order);
            let contiguous = recommendation.hops.len() >= 2
                && recommendation
                    .hops
                    .iter()
                    .enumerate()
                    .all(|(index, hop)| hop.order == index + 1);
            if !contiguous {
                rejected += 1;
                return None;
            }
            Some(recommendation)
        })
        .collect();

    (claims, recommendations, rejected)
}

#[cfg(test)]
#[path = "../../tests/unit/evolve/assistant_trust_gate_test.rs"]
mod assistant_trust_gate_test;
