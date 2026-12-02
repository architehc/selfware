//! Guardrail Enforcer
//!
//! Enforces guardrails at various execution checkpoints during workflow execution.

use super::engine::GuardrailEngine;
use super::types::*;
use crate::errors::{SafetyError, SelfwareError};
use crate::observability::telemetry;
use crate::swl::parser::ast::{GuardCondition, Guardrail};
use std::collections::HashMap;
use std::sync::Arc;
use tokio::sync::Mutex;
use tracing::{debug, info, warn};

/// Enforces guardrails during workflow execution
pub struct GuardrailEnforcer {
    /// Engine for evaluating conditions
    engine: GuardrailEngine,
    /// Active guardrails by type
    guardrails: HashMap<GuardrailType, Vec<GuardrailDef>>,
    /// Telemetry events
    telemetry_events: Arc<Mutex<Vec<GuardrailTelemetryEvent>>>,
    /// Enable verbose logging
    verbose: bool,
}

impl GuardrailEnforcer {
    /// Create a new guardrail enforcer
    pub fn new() -> Self {
        Self {
            engine: GuardrailEngine::new(),
            guardrails: HashMap::new(),
            telemetry_events: Arc::new(Mutex::new(Vec::new())),
            verbose: false,
        }
    }

    /// Create with verbose logging
    pub fn new_verbose() -> Self {
        Self {
            engine: GuardrailEngine::new_verbose(),
            guardrails: HashMap::new(),
            telemetry_events: Arc::new(Mutex::new(Vec::new())),
            verbose: true,
        }
    }

    /// Register guardrails from SWL document, returning an error if any
    /// guardrail has an unknown/missing type or unknown violation action.
    pub fn try_register_guardrails(
        &mut self,
        guardrails: &[Guardrail],
    ) -> Result<(), SelfwareError> {
        let mut defs = Vec::with_capacity(guardrails.len());
        for (idx, guardrail) in guardrails.iter().enumerate() {
            let name = guardrail
                .name
                .clone()
                .unwrap_or_else(|| format!("unnamed_{idx}"));
            let raw_type = guardrail.guardrail_type.as_deref().ok_or_else(|| {
                SelfwareError::Safety(SafetyError::DangerousCommandPattern {
                    description: format!("Guardrail '{name}' is missing required 'type'"),
                })
            })?;
            let guardrail_type = GuardrailType::parse_str(raw_type).ok_or_else(|| {
                SelfwareError::Safety(SafetyError::DangerousCommandPattern {
                    description: format!("Guardrail '{name}' has unknown type '{raw_type}'"),
                })
            })?;
            let on_violation =
                ViolationAction::parse_str(&guardrail.on_violation).ok_or_else(|| {
                    SelfwareError::Safety(SafetyError::DangerousCommandPattern {
                        description: format!(
                            "Guardrail '{name}' has unknown on_violation action '{}'",
                            guardrail.on_violation
                        ),
                    })
                })?;

            defs.push(GuardrailDef {
                name,
                guardrail_type,
                condition: self.convert_condition(&guardrail.condition),
                on_violation,
                description: None,
                severity: None,
                tags: Vec::new(),
            });
        }

        for def in defs {
            if self.verbose {
                info!(
                    "Registered guardrail: {} ({})",
                    def.name, def.guardrail_type
                );
            }
            self.register_guardrail(def);
        }
        Ok(())
    }

    /// Convert a step-level `Guardrail` AST node into a `GuardrailDef`,
    /// defaulting `type` to `default_type` when omitted and rejecting unknown
    /// types or `on_violation` actions.
    pub fn build_step_guardrail_def(
        &self,
        guardrail: &Guardrail,
        default_type: GuardrailType,
        fallback_name: &str,
    ) -> Result<GuardrailDef, SelfwareError> {
        let name = guardrail
            .name
            .clone()
            .unwrap_or_else(|| fallback_name.to_string());
        let guardrail_type = match guardrail.guardrail_type.as_deref() {
            Some(raw_type) => GuardrailType::parse_str(raw_type).ok_or_else(|| {
                SelfwareError::Safety(SafetyError::DangerousCommandPattern {
                    description: format!("Step guardrail '{name}' has unknown type '{raw_type}'"),
                })
            })?,
            None => default_type,
        };
        let on_violation =
            ViolationAction::parse_str(&guardrail.on_violation).ok_or_else(|| {
                SelfwareError::Safety(SafetyError::DangerousCommandPattern {
                    description: format!(
                        "Step guardrail '{name}' has unknown on_violation action '{}'",
                        guardrail.on_violation
                    ),
                })
            })?;
        Ok(GuardrailDef {
            name,
            guardrail_type,
            condition: self.convert_condition(&guardrail.condition),
            on_violation,
            description: None,
            severity: None,
            tags: Vec::new(),
        })
    }

    /// Register guardrails from SWL document.
    ///
    /// If called directly bypassing `validate_document` / `try_register_guardrails`,
    /// unknown `on_violation` actions fail closed as `Block` (never downgraded to
    /// `Log`), and an unknown/missing `guardrail_type` registers a fail-closed
    /// blocking guard across all checkpoints rather than silently dropping it.
    pub fn register_guardrails(&mut self, guardrails: &[Guardrail]) {
        for guardrail in guardrails {
            let name = guardrail
                .name
                .clone()
                .unwrap_or_else(|| "unnamed".to_string());
            let on_violation =
                ViolationAction::parse_str(&guardrail.on_violation).unwrap_or_else(|| {
                    warn!(
                        guardrail = %name,
                        on_violation = %guardrail.on_violation,
                        "Unknown guardrail on_violation action; failing closed as 'block'"
                    );
                    ViolationAction::Block
                });

            match guardrail
                .guardrail_type
                .as_deref()
                .and_then(GuardrailType::parse_str)
            {
                Some(guardrail_type) => {
                    let def = GuardrailDef {
                        name,
                        guardrail_type,
                        condition: self.convert_condition(&guardrail.condition),
                        on_violation,
                        description: None,
                        severity: None,
                        tags: Vec::new(),
                    };

                    if self.verbose {
                        info!(
                            "Registered guardrail: {} ({})",
                            def.name, def.guardrail_type
                        );
                    }

                    self.register_guardrail(def);
                }
                None => {
                    let raw = guardrail.guardrail_type.as_deref().unwrap_or("<missing>");
                    warn!(
                        guardrail = %name,
                        guardrail_type = %raw,
                        "Unknown or missing guardrail type; registering fail-closed block across all checkpoints"
                    );
                    for gt in GuardrailType::all() {
                        self.register_guardrail(GuardrailDef {
                            name: name.clone(),
                            guardrail_type: gt,
                            condition: Condition::Code {
                                language: format!("invalid_guardrail_type:{raw}"),
                                content: String::new(),
                            },
                            on_violation: ViolationAction::Block,
                            description: Some(format!("Invalid guardrail type '{raw}'")),
                            severity: Some(GuardrailSeverity::Critical),
                            tags: Vec::new(),
                        });
                    }
                }
            }
        }
    }

    /// Register a single guardrail definition (deduplicated)
    pub fn register_guardrail(&mut self, guardrail: GuardrailDef) {
        let guardrail_type = guardrail.guardrail_type;
        let entry = self.guardrails.entry(guardrail_type).or_default();
        if !entry.contains(&guardrail) {
            entry.push(guardrail);
        }
    }

    /// Evaluate a single ad-hoc / step-level guardrail definition and record telemetry.
    pub async fn check_single(
        &self,
        guardrail: &GuardrailDef,
        context: &GuardrailContext,
    ) -> GuardrailSummary {
        let outcome = self.evaluate_guardrail(guardrail, context).await;
        let mut summary = GuardrailSummary {
            total_checked: 1,
            ..Default::default()
        };
        match &outcome.result {
            EvaluationResult::Pass => summary.passed = 1,
            EvaluationResult::Fail { .. } => {
                summary.failed = 1;
                match outcome.action {
                    ViolationAction::Block => summary.blocked = 1,
                    ViolationAction::Warn => summary.warnings = 1,
                    _ => {}
                }
            }
            EvaluationResult::Error { .. } => {
                summary.errors = 1;
                match outcome.action {
                    ViolationAction::Block => summary.blocked = 1,
                    ViolationAction::Warn => summary.warnings = 1,
                    _ => {}
                }
            }
        }
        summary.outcomes.push(outcome);
        self.emit_telemetry(&summary, guardrail.guardrail_type, context)
            .await;
        increment_guardrail_checks(1);
        increment_guardrail_violations(summary.failed as u64);
        summary
    }

    /// Check guardrails of a specific type
    pub async fn check(
        &self,
        guardrail_type: GuardrailType,
        context: &GuardrailContext,
    ) -> Result<GuardrailSummary, SelfwareError> {
        let start = std::time::Instant::now();
        let mut summary = GuardrailSummary::default();

        let guardrails = self
            .guardrails
            .get(&guardrail_type)
            .cloned()
            .unwrap_or_default();

        if guardrails.is_empty() {
            return Ok(summary);
        }

        debug!(
            "Checking {} guardrails for type: {:?}",
            guardrails.len(),
            guardrail_type
        );

        for guardrail in &guardrails {
            let outcome = self.evaluate_guardrail(guardrail, context).await;

            // Update summary
            summary.total_checked += 1;
            match &outcome.result {
                EvaluationResult::Pass => summary.passed += 1,
                EvaluationResult::Fail { .. } => {
                    summary.failed += 1;
                    match outcome.action {
                        ViolationAction::Block => summary.blocked += 1,
                        ViolationAction::Warn => summary.warnings += 1,
                        _ => {}
                    }
                }
                EvaluationResult::Error { .. } => {
                    summary.errors += 1;
                    match outcome.action {
                        ViolationAction::Block => summary.blocked += 1,
                        ViolationAction::Warn => summary.warnings += 1,
                        _ => {}
                    }
                }
            }

            summary.outcomes.push(outcome);
        }

        let total_duration_ms = start.elapsed().as_millis() as u64;
        debug!(
            "Guardrail check completed in {}ms: {} passed, {} failed, {} errors",
            total_duration_ms, summary.passed, summary.failed, summary.errors
        );

        // Emit telemetry
        self.emit_telemetry(&summary, guardrail_type, context).await;

        // Record metrics
        increment_guardrail_checks(summary.total_checked as u64);
        increment_guardrail_violations(summary.failed as u64);

        Ok(summary)
    }

    /// Check if execution should be blocked
    pub async fn should_block(
        &self,
        guardrail_type: GuardrailType,
        context: &GuardrailContext,
    ) -> Result<Option<Vec<GuardrailOutcome>>, SelfwareError> {
        let summary = self.check(guardrail_type, context).await?;

        if summary.should_block() {
            Ok(Some(summary.outcomes))
        } else {
            Ok(None)
        }
    }

    /// Evaluate a single guardrail
    async fn evaluate_guardrail(
        &self,
        guardrail: &GuardrailDef,
        context: &GuardrailContext,
    ) -> GuardrailOutcome {
        let start = std::time::Instant::now();

        let result = self
            .engine
            .evaluate_condition(&guardrail.condition, context);

        let duration_ms = start.elapsed().as_millis() as u64;

        // Handle the action based on result
        match &result {
            EvaluationResult::Fail { .. } => match guardrail.on_violation {
                ViolationAction::Block => {
                    warn!(
                        guardrail = %guardrail.name,
                        guardrail_type = %guardrail.guardrail_type,
                        "Guardrail violation - BLOCKING execution"
                    );
                }
                ViolationAction::Warn => {
                    warn!(
                        guardrail = %guardrail.name,
                        guardrail_type = %guardrail.guardrail_type,
                        "Guardrail violation - WARNING issued"
                    );
                }
                ViolationAction::Log => {
                    info!(
                        guardrail = %guardrail.name,
                        guardrail_type = %guardrail.guardrail_type,
                        "Guardrail violation - logged"
                    );
                }
                ViolationAction::Alert => {
                    warn!(
                        guardrail = %guardrail.name,
                        guardrail_type = %guardrail.guardrail_type,
                        "Guardrail violation - ALERT triggered"
                    );
                }
            },
            EvaluationResult::Error { message } => match guardrail.on_violation {
                ViolationAction::Block => {
                    warn!(
                        guardrail = %guardrail.name,
                        guardrail_type = %guardrail.guardrail_type,
                        error = %message,
                        "Guardrail evaluation error - BLOCKING execution (fail closed)"
                    );
                }
                ViolationAction::Warn => {
                    warn!(
                        guardrail = %guardrail.name,
                        guardrail_type = %guardrail.guardrail_type,
                        error = %message,
                        "Guardrail evaluation error - WARNING issued"
                    );
                }
                ViolationAction::Log => {
                    info!(
                        guardrail = %guardrail.name,
                        guardrail_type = %guardrail.guardrail_type,
                        error = %message,
                        "Guardrail evaluation error - logged"
                    );
                }
                ViolationAction::Alert => {
                    warn!(
                        guardrail = %guardrail.name,
                        guardrail_type = %guardrail.guardrail_type,
                        error = %message,
                        "Guardrail evaluation error - ALERT triggered"
                    );
                }
            },
            EvaluationResult::Pass => {
                if self.verbose {
                    debug!(
                        guardrail = %guardrail.name,
                        guardrail_type = %guardrail.guardrail_type,
                        "Guardrail check passed"
                    );
                }
            }
        }

        GuardrailOutcome {
            guardrail_name: guardrail.name.clone(),
            guardrail_type: guardrail.guardrail_type,
            result,
            action: guardrail.on_violation,
            timestamp: start,
            evaluation_duration_ms: duration_ms,
        }
    }

    /// Convert AST condition to engine condition
    fn convert_condition(&self, condition: &GuardCondition) -> Condition {
        match condition {
            GuardCondition::Inline(expr) => Condition::Inline(expr.clone()),
            GuardCondition::Code(block) => Condition::Code {
                language: match block.language {
                    crate::swl::parser::ast::CodeLanguage::Rust => "rust".to_string(),
                    crate::swl::parser::ast::CodeLanguage::Python => "python".to_string(),
                },
                content: block.code.clone(),
            },
        }
    }

    /// Emit telemetry events for guardrail evaluations
    async fn emit_telemetry(
        &self,
        summary: &GuardrailSummary,
        guardrail_type: GuardrailType,
        context: &GuardrailContext,
    ) {
        let timestamp = chrono::Utc::now().to_rfc3339();
        let workflow_name = context
            .state
            .get("workflow_name")
            .and_then(|v| v.as_str())
            .map(|s| s.to_string());

        let events: Vec<GuardrailTelemetryEvent> = summary
            .outcomes
            .iter()
            .map(|outcome| GuardrailTelemetryEvent {
                timestamp: timestamp.clone(),
                guardrail_name: outcome.guardrail_name.clone(),
                guardrail_type: outcome.guardrail_type.to_string(),
                result: match &outcome.result {
                    EvaluationResult::Pass => "pass".to_string(),
                    EvaluationResult::Fail { .. } => "fail".to_string(),
                    EvaluationResult::Error { .. } => "error".to_string(),
                },
                action: outcome.action.to_string(),
                duration_ms: outcome.evaluation_duration_ms,
                error_message: match &outcome.result {
                    EvaluationResult::Error { message } => Some(message.clone()),
                    _ => None,
                },
                failure_reason: match &outcome.result {
                    EvaluationResult::Fail { reason } => Some(reason.clone()),
                    _ => None,
                },
                agent_name: context.current_agent.clone(),
                tool_name: context.current_tool.clone(),
                workflow_name: workflow_name.clone(),
            })
            .collect();

        // Store events
        let mut stored = self.telemetry_events.lock().await;
        stored.extend(events.clone());
    }

    /// Get all telemetry events
    pub async fn get_telemetry_events(&self) -> Vec<GuardrailTelemetryEvent> {
        self.telemetry_events.lock().await.clone()
    }

    /// Clear telemetry events
    pub async fn clear_telemetry(&self) {
        self.telemetry_events.lock().await.clear();
    }

    /// Export telemetry as JSON
    pub async fn export_telemetry_json(&self) -> Result<String, SelfwareError> {
        let events = self.get_telemetry_events().await;
        serde_json::to_string_pretty(&events)
            .map_err(|e| SelfwareError::Internal(format!("Failed to serialize telemetry: {}", e)))
    }

    /// Get guardrail statistics
    pub fn get_stats(&self) -> GuardrailStats {
        let total = self.guardrails.values().map(|v| v.len()).sum();
        let by_type: HashMap<String, usize> = self
            .guardrails
            .iter()
            .map(|(k, v)| (k.to_string(), v.len()))
            .collect();

        GuardrailStats {
            total_guardrails: total,
            by_type,
        }
    }
}

impl Default for GuardrailEnforcer {
    fn default() -> Self {
        Self::new()
    }
}

/// Statistics about registered guardrails
#[derive(Debug, Clone)]
pub struct GuardrailStats {
    /// Total number of guardrails
    pub total_guardrails: usize,
    /// Count by guardrail type
    pub by_type: HashMap<String, usize>,
}

/// Helper functions for guardrail telemetry
fn increment_guardrail_checks(count: u64) {
    metrics::counter!("swl_guardrail_checks_total", count);
}

fn increment_guardrail_violations(count: u64) {
    metrics::counter!("swl_guardrail_violations_total", count);
}

#[cfg(test)]
#[path = "../../../tests/unit/swl/guardrails/enforcer/enforcer_test.rs"]
mod tests;
