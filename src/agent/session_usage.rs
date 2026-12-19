//! Session-scope token and cost totals for the interactive REPL.
//!
//! The per-task accumulators (`cumulative_token_usage`, `cumulative_cost_usd`
//! and the API client's usage ledger) are reset at every task boundary, so
//! in a REPL they describe only the LAST message. `/cost` used to mix that
//! per-task total with the process-global main-loop counter
//! (`output::get_total_tokens`), and `/quit` printed the global counter
//! alone — three different "totals" for one session (0.9.1 field test:
//! 139287 / 156657 / 207115). Every session number now comes from one fold
//! of the same per-task accumulators the run summary reads, plus a
//! main-loop share measured at the same call sites that feed the stream
//! usage display.

pub use crate::api::usage::{PricingProvenance, PRICING_TABLE_VERSION};

/// One task's measured usage, read from the same accumulators as
/// `RunSummary::total_tokens` / `RunSummary::cost_usd`.
#[derive(Debug, Clone, Copy, Default, PartialEq)]
pub(crate) struct TaskUsage {
    pub prompt_tokens: usize,
    pub completion_tokens: usize,
    pub total_tokens: usize,
    /// Provider-reported USD cost; `None` when the endpoint reported none.
    pub cost_usd: Option<f64>,
    /// Every attempt's cost is known.
    pub cost_complete: bool,
    /// Attempts that did not report a provider cost.
    pub unmetered_attempts: usize,
    /// Every attempt reported complete, reconciled provider token counts
    /// (including positive `total_tokens`) with zero fallback estimates.
    pub token_accounting_complete: bool,
}

#[derive(Debug, Clone, Copy, PartialEq)]
struct FoldedCatalogAccumulator {
    uncached_input_tokens: usize,
    cached_input_tokens: usize,
    output_tokens: usize,
    uncached_input_usd: f64,
    cached_input_usd: f64,
    prefix_cache_saved_usd: f64,
    output_usd: f64,
    actual_cost_usd: f64,
    pricing: OpenRouterReferencePricing,
    catalog_provenance: PricingProvenance,
    multi_model_rates: bool,
    speed_completion_tokens: u64,
    speed_elapsed_ms: u64,
}

/// Session totals: every finished task folded together with the current one.
#[derive(Debug, Clone, Copy, PartialEq)]
pub(crate) struct SessionUsage {
    pub prompt_tokens: usize,
    pub completion_tokens: usize,
    /// All model calls this session (main loop and side calls).
    pub total_tokens: usize,
    /// Provider-reported USD cost, `None` when no call reported one.
    pub cost_usd: Option<f64>,
    /// Every attempt of every task reported its cost.
    pub cost_complete: bool,
    pub unmetered_attempts: usize,
    /// Tasks that consumed tokens.
    pub tasks: usize,
    /// True strictly when every token-consuming task in the session had complete,
    /// reconciled provider-reported token counts (including positive `total_tokens`)
    /// with zero fallback estimates.
    pub usage_complete: bool,
    /// True when any folded task included tokenizer fallback estimates instead
    /// of complete provider-reported token counts.
    pub has_estimated_fallback: bool,
    /// Folded session-wide pricing provenance across all token-consuming tasks.
    /// Downgrades permanently to [`PricingProvenance::Unpriced`] if any
    /// token-consuming task ran on an unpriced model or had unreported cost.
    pub pricing_provenance: PricingProvenance,
    savings_acc: Option<FoldedCatalogAccumulator>,
    savings_poisoned: bool,
}

impl Default for SessionUsage {
    fn default() -> Self {
        Self {
            prompt_tokens: 0,
            completion_tokens: 0,
            total_tokens: 0,
            cost_usd: None,
            // Nothing has been billed yet, so nothing is missing.
            cost_complete: true,
            unmetered_attempts: 0,
            tasks: 0,
            usage_complete: true,
            has_estimated_fallback: false,
            pricing_provenance: PricingProvenance::Unpriced,
            savings_acc: None,
            savings_poisoned: false,
        }
    }
}

impl SessionUsage {
    /// Fold one task's usage into the session totals.
    #[cfg_attr(not(test), allow(dead_code))]
    pub(crate) fn with_task(&self, task: &TaskUsage) -> Self {
        self.with_task_estimated(task, false)
    }

    /// Fold one task's usage into the session totals, recording whether any
    /// component of `task` came from a tokenizer fallback estimate.
    #[cfg_attr(not(test), allow(dead_code))]
    pub(crate) fn with_task_estimated(
        &self,
        task: &TaskUsage,
        task_has_estimated_fallback: bool,
    ) -> Self {
        self.with_task_and_endpoint(task, task_has_estimated_fallback, "")
    }

    /// Fold one task's usage into the session totals.
    ///
    /// Note: `_endpoint` is never used to infer `$0.00` billing or
    /// `cost_complete = true` — loopback URLs (`127.0.0.1`, `localhost`, `[::1]`)
    /// frequently front billed proxies, tunnels, or gateways that omit billing
    /// fields (`AGENTS.md` Rules 3 & 4).
    #[cfg_attr(not(test), allow(dead_code))]
    pub(crate) fn with_task_and_endpoint(
        &self,
        task: &TaskUsage,
        task_has_estimated_fallback: bool,
        endpoint: &str,
    ) -> Self {
        self.with_task_and_coverage(
            task,
            crate::api::usage::UsageCoverage::all(),
            task_has_estimated_fallback,
            endpoint,
        )
    }

    /// Fold one task's usage and explicit wire field coverage into the session totals.
    ///
    /// Marks `usage_complete = false` whenever `total_tokens` was omitted/zero on a
    /// token-consuming task, `total_tokens < prompt_tokens + completion_tokens`,
    /// `!coverage.is_complete()`, or fallback estimates contributed — never fabricating
    /// a provider-reported complete total from `prompt_tokens + completion_tokens`.
    pub(crate) fn with_task_and_coverage(
        &self,
        task: &TaskUsage,
        coverage: crate::api::usage::UsageCoverage,
        task_has_estimated_fallback: bool,
        _endpoint: &str,
    ) -> Self {
        let cost_usd = match (self.cost_usd, task.cost_usd) {
            (None, None) => None,
            (a, b) => Some(a.unwrap_or(0.0) + b.unwrap_or(0.0)),
        };
        let used = task.total_tokens > 0 || task.prompt_tokens > 0 || task.completion_tokens > 0;
        let component_sum = task.prompt_tokens.saturating_add(task.completion_tokens);
        let missing_or_unreconciled_total =
            used && (task.total_tokens == 0 || task.total_tokens < component_sum);
        let task_usage_complete = !used
            || (!task_has_estimated_fallback
                && !missing_or_unreconciled_total
                && coverage.is_complete()
                && task.token_accounting_complete);
        let savings_poisoned = self.savings_poisoned || used;
        let pricing_provenance = if used {
            PricingProvenance::Unpriced
        } else {
            self.pricing_provenance
        };
        Self {
            prompt_tokens: self.prompt_tokens.saturating_add(task.prompt_tokens),
            completion_tokens: self
                .completion_tokens
                .saturating_add(task.completion_tokens),
            total_tokens: self.total_tokens.saturating_add(task.total_tokens),
            cost_usd,
            cost_complete: self.cost_complete && (task.cost_complete || !used),
            unmetered_attempts: self
                .unmetered_attempts
                .saturating_add(task.unmetered_attempts),
            tasks: self.tasks + usize::from(used),
            usage_complete: self.usage_complete && task_usage_complete,
            has_estimated_fallback: self.has_estimated_fallback
                || (used && task_has_estimated_fallback),
            pricing_provenance,
            savings_acc: if savings_poisoned {
                None
            } else {
                self.savings_acc
            },
            savings_poisoned,
        }
    }

    /// Fold one task's usage together with its recorded wire [`UsageAttempt`]s so
    /// omitted `total_tokens` (`!attempt.usage_complete()`) marks `usage_complete = false`
    /// even when the internal budget ledger derived `prompt + completion`.
    #[cfg_attr(not(test), allow(dead_code))]
    pub(crate) fn with_task_and_attempts(
        &self,
        task: &TaskUsage,
        attempts: &[crate::api::usage::UsageAttempt],
        task_has_estimated_fallback: bool,
        endpoint: &str,
    ) -> Self {
        self.with_task_attempts_and_shapes(
            task,
            attempts,
            &[],
            task_has_estimated_fallback,
            endpoint,
        )
    }

    /// Fold one task's usage, wire [`UsageAttempt`]s, and [`CallShape`]s into
    /// session totals, verifying per-attempt `PINNED_PRICING_CATALOG` rates and
    /// per-task `cached_tokens` so `/model` switches never retroactively re-price
    /// earlier tasks' tokens at the new model's rates.
    pub(crate) fn with_task_attempts_and_shapes(
        &self,
        task: &TaskUsage,
        attempts: &[crate::api::usage::UsageAttempt],
        shapes: &[crate::api::usage::CallShape],
        task_has_estimated_fallback: bool,
        endpoint: &str,
    ) -> Self {
        let coverage = if attempts.is_empty() {
            crate::api::usage::UsageCoverage::default()
        } else if attempts
            .iter()
            .all(crate::api::usage::UsageAttempt::usage_complete)
        {
            crate::api::usage::UsageCoverage::all()
        } else {
            attempts
                .iter()
                .fold(crate::api::usage::UsageCoverage::all(), |cov, a| {
                    cov.intersect(a.reported_fields)
                })
        };
        let prior_poisoned = self.savings_poisoned;
        let prior_acc = self.savings_acc;
        let prior_prov = self.pricing_provenance;

        let mut next =
            self.with_task_and_coverage(task, coverage, task_has_estimated_fallback, endpoint);
        let used = task.total_tokens > 0
            || task.prompt_tokens > 0
            || task.completion_tokens > 0
            || attempts.iter().any(|a| {
                a.usage
                    .as_ref()
                    .is_some_and(crate::api::types::Usage::has_any_tokens)
            });
        if used
            && (!task.token_accounting_complete
                || attempts.is_empty()
                || attempts
                    .iter()
                    .any(|a| !crate::api::usage::UsageAttempt::usage_complete(a)))
        {
            next.usage_complete = false;
        }

        if !used {
            next.savings_poisoned = prior_poisoned;
            next.savings_acc = prior_acc;
            next.pricing_provenance = prior_prov;
            return next;
        }

        if prior_poisoned {
            next.savings_poisoned = true;
            next.savings_acc = None;
            next.pricing_provenance = PricingProvenance::Unpriced;
            return next;
        }

        match compute_task_catalog_accumulator(task, attempts, shapes, task_has_estimated_fallback)
        {
            Some(task_acc) => {
                let merged = match prior_acc {
                    None => task_acc,
                    Some(prev) => {
                        let same_single_model = !prev.multi_model_rates
                            && !task_acc.multi_model_rates
                            && prev.catalog_provenance == task_acc.catalog_provenance;
                        FoldedCatalogAccumulator {
                            uncached_input_tokens: prev
                                .uncached_input_tokens
                                .saturating_add(task_acc.uncached_input_tokens),
                            cached_input_tokens: prev
                                .cached_input_tokens
                                .saturating_add(task_acc.cached_input_tokens),
                            output_tokens: prev
                                .output_tokens
                                .saturating_add(task_acc.output_tokens),
                            uncached_input_usd: prev.uncached_input_usd
                                + task_acc.uncached_input_usd,
                            cached_input_usd: prev.cached_input_usd + task_acc.cached_input_usd,
                            prefix_cache_saved_usd: prev.prefix_cache_saved_usd
                                + task_acc.prefix_cache_saved_usd,
                            output_usd: prev.output_usd + task_acc.output_usd,
                            actual_cost_usd: prev.actual_cost_usd + task_acc.actual_cost_usd,
                            pricing: if same_single_model {
                                prev.pricing
                            } else {
                                task_acc.pricing
                            },
                            catalog_provenance: if same_single_model {
                                prev.catalog_provenance
                            } else {
                                PricingProvenance::ProviderReported
                            },
                            multi_model_rates: !same_single_model,
                            speed_completion_tokens: prev
                                .speed_completion_tokens
                                .saturating_add(task_acc.speed_completion_tokens),
                            speed_elapsed_ms: prev
                                .speed_elapsed_ms
                                .saturating_add(task_acc.speed_elapsed_ms),
                        }
                    }
                };
                next.savings_poisoned = false;
                next.savings_acc = Some(merged);
                next.pricing_provenance =
                    if next.cost_usd.is_some_and(|c| c > 0.0) || merged.multi_model_rates {
                        PricingProvenance::ProviderReported
                    } else {
                        merged.catalog_provenance
                    };
            }
            None => {
                next.savings_poisoned = true;
                next.savings_acc = None;
                next.pricing_provenance = PricingProvenance::Unpriced;
            }
        }
        next
    }

    /// Cumulative verified OpenRouter-equivalent dollar value saved across every
    /// folded task in this session, priced strictly per attempt/task model ID and
    /// per-task `cached_tokens`, or `None` if any token-consuming task ran on an
    /// `Unpriced` model, had `CostProvenance::Unreported`, used fallback estimates,
    /// or reported zero cumulative `cached_tokens`.
    pub(crate) fn openrouter_savings(&self) -> Option<OpenRouterSavings> {
        if self.savings_poisoned || self.has_estimated_fallback {
            return None;
        }
        let acc = self.savings_acc?;
        materialize_openrouter_savings(&acc)
    }

    /// Session-level cost provenance across all folded tasks (`AGENTS.md` Rules 3 & 4).
    ///
    /// Requires explicit provider-reported cost provenance across every
    /// token-consuming task; never infers `$0.00` from a loopback URL.
    #[cfg_attr(not(test), allow(dead_code))]
    pub(crate) fn cost_provenance(&self) -> CostProvenance {
        if self.tasks == 0 {
            return CostProvenance::Unreported;
        }
        CostProvenance::from_usage(self.cost_usd, self.cost_complete)
    }

    /// Explicit [`PricingProvenance`] for this session. Never retroactively applies
    /// a newly switched `model` to prior tasks that ran on an `Unpriced` model or
    /// had `CostProvenance::Unreported`.
    #[cfg_attr(not(test), allow(dead_code))]
    pub(crate) fn pricing_provenance_for(
        &self,
        _endpoint: &str,
        _model: &str,
    ) -> PricingProvenance {
        if self.tasks == 0 || self.savings_poisoned {
            return PricingProvenance::Unpriced;
        }
        self.pricing_provenance
    }

    /// Tokens not attributable to main-loop calls: side calls (compaction,
    /// requirements audit, verification, planning, synthesis) plus estimated
    /// usage for calls whose endpoint reported none.
    pub(crate) fn side_tokens(&self, main_loop_tokens: u64) -> usize {
        self.total_tokens
            .saturating_sub(usize::try_from(main_loop_tokens).unwrap_or(usize::MAX))
    }

    /// `cost $X` / `known cost $X (incomplete …)` / `cost not tracked …`.
    pub(crate) fn cost_phrase(&self) -> String {
        cost_phrase(self.cost_usd, self.cost_complete, self.unmetered_attempts)
    }

    /// Compact status-bar cost: only a provider-reported amount, prefixed
    /// with `≥` when billing is incomplete; `None` when nothing was reported
    /// (the status bar then shows no dollar figure at all).
    pub(crate) fn status_bar_cost(&self) -> Option<String> {
        let cost = self.cost_usd?;
        Some(if self.cost_complete {
            format!("${cost:.2}")
        } else {
            format!("≥${cost:.2}")
        })
    }

    /// `/cost` body: one measured total with its breakdowns.
    pub(crate) fn render_cost_lines(&self, main_loop_tokens: u64) -> Vec<String> {
        let tasks = match self.tasks {
            1 => "1 task".to_string(),
            n => format!("{n} tasks"),
        };
        let mut lines = vec![
            format!("Token usage (session, {tasks})"),
            format!("Prompt:     {:>10}", self.prompt_tokens),
            format!("Completion: {:>10}", self.completion_tokens),
        ];
        let split = self.prompt_tokens.saturating_add(self.completion_tokens);
        if self.total_tokens > split {
            lines.push(format!(
                "Unsplit:    {:>10}  (restored or estimated usage without a prompt/completion split)",
                self.total_tokens - split
            ));
        }
        let total_label = if self.has_estimated_fallback {
            "includes tokenizer fallback estimates — not provider-measured"
        } else if !self.usage_complete {
            "partial provider token accounting — total_tokens unreported or incomplete"
        } else {
            "all model calls, measured"
        };
        lines.push(format!(
            "Total:      {:>10}  ({total_label})",
            self.total_tokens
        ));
        lines.push(format!(
            "  main loop:  {:>10}",
            main_loop_tokens.min(self.total_tokens as u64)
        ));
        lines.push(format!(
            "  side calls: {:>10}  (compaction, audit, verification, planning; incl. estimates for calls without a usage report)",
            self.side_tokens(main_loop_tokens)
        ));
        lines.push(self.cost_phrase());
        lines
    }

    /// `/quit` line: the same numbers as `/cost`, on one line. `None` when
    /// the session consumed no tokens.
    pub(crate) fn render_quit_line(&self, main_loop_tokens: u64) -> Option<String> {
        if self.total_tokens == 0 && self.prompt_tokens == 0 && self.completion_tokens == 0 {
            return None;
        }
        let fallback_clause = if self.has_estimated_fallback {
            " (includes tokenizer fallback estimates — not provider-measured)"
        } else if !self.usage_complete {
            " (partial provider token accounting — total_tokens unreported)"
        } else {
            ""
        };
        Some(format!(
            "session tokens: {} prompt + {} completion = {} total (main loop {} · side calls {}) · {}{}",
            self.prompt_tokens,
            self.completion_tokens,
            self.total_tokens,
            main_loop_tokens.min(self.total_tokens as u64),
            self.side_tokens(main_loop_tokens),
            self.cost_phrase(),
            fallback_clause
        ))
    }
}

/// Cost wording shared by `/cost`, `/quit` and the run summary's cost line:
/// a dollar amount only when the provider reported one (AGENTS.md rule 3).
pub(crate) fn cost_phrase(cost_usd: Option<f64>, complete: bool, unmetered: usize) -> String {
    match cost_usd {
        Some(cost) if complete => format!("cost ${cost:.4}"),
        Some(cost) => format!(
            "known cost ${cost:.4} (incomplete billing; {unmetered} attempts without reported cost)"
        ),
        None => "cost not tracked (provider billing unavailable)".to_string(),
    }
}

/// OpenRouter reference pricing per 1M tokens (USD) for input, prefix/cached
/// input, and output tokens. Used to surface equivalent OpenRouter dollar
/// value saved when running against a self-hosted or unmetered endpoint.
#[derive(Debug, Clone, Copy, PartialEq)]
pub struct OpenRouterReferencePricing {
    pub input_per_million: f64,
    pub cached_input_per_million: f64,
    pub output_per_million: f64,
}

/// Normalize a model identifier strictly by trimming ASCII whitespace and
/// ASCII-lowercasing, without stripping prefixes/suffixes or matching substrings.
pub fn normalize_canonical_model_id(model: &str) -> String {
    model.trim().to_ascii_lowercase()
}

struct PinnedCatalogEntry {
    canonical_model_id: &'static str,
    exact_aliases: &'static [&'static str],
    pricing: OpenRouterReferencePricing,
}

/// Versioned exact-ID OpenRouter reference pricing catalog (`PRICING_TABLE_VERSION`).
///
/// Lookup uses **exact** canonical `provider/model` slugs or exact canonical normalized
/// model IDs only — never `.contains(...)` substrings that could misprice finetunes,
/// LoRAs, quantized local checkpoints, or new model releases (`AGENTS.md` Rules 3 & 4).
const PINNED_PRICING_CATALOG: &[PinnedCatalogEntry] = &[
    PinnedCatalogEntry {
        canonical_model_id: "deepseek/deepseek-r1",
        exact_aliases: &[
            "deepseek-r1",
            "deepseek/deepseek-r1-0528",
            "deepseek-r1-0528",
        ],
        pricing: OpenRouterReferencePricing {
            input_per_million: 0.55,
            cached_input_per_million: 0.14,
            output_per_million: 2.19,
        },
    },
    PinnedCatalogEntry {
        canonical_model_id: "deepseek/deepseek-v4.1-flash",
        exact_aliases: &["deepseek-v4.1-flash"],
        pricing: OpenRouterReferencePricing {
            input_per_million: 0.27,
            cached_input_per_million: 0.07,
            output_per_million: 1.10,
        },
    },
    PinnedCatalogEntry {
        canonical_model_id: "deepseek/deepseek-v3",
        exact_aliases: &[
            "deepseek-v3",
            "deepseek/deepseek-v3-0324",
            "deepseek-v3-0324",
            "deepseek/deepseek-chat",
            "deepseek-chat",
        ],
        pricing: OpenRouterReferencePricing {
            input_per_million: 0.27,
            cached_input_per_million: 0.07,
            output_per_million: 1.10,
        },
    },
    PinnedCatalogEntry {
        canonical_model_id: "qwen/qwen3-coder-next",
        exact_aliases: &[
            "qwen3-coder-next",
            "qwen/qwen3-coder",
            "qwen3-coder",
            "qwen/qwen3.8-flash-next",
            "qwen3.8-flash-next",
            "qwen38-flash-next",
        ],
        pricing: OpenRouterReferencePricing {
            input_per_million: 0.30,
            cached_input_per_million: 0.075,
            output_per_million: 1.20,
        },
    },
    PinnedCatalogEntry {
        canonical_model_id: "z-ai/glm-5.2",
        exact_aliases: &[
            "glm-5.2",
            "z-ai/glm-5",
            "glm-5",
            "thudm/glm-4-plus",
            "glm-4-plus",
        ],
        pricing: OpenRouterReferencePricing {
            input_per_million: 0.50,
            cached_input_per_million: 0.125,
            output_per_million: 2.00,
        },
    },
    PinnedCatalogEntry {
        canonical_model_id: "anthropic/claude-opus-4",
        exact_aliases: &[
            "claude-opus-4",
            "claude-opus-4-0",
            "claude-opus-4-20250514",
            "anthropic/claude-opus-4.1",
            "claude-opus-4-1",
            "claude-opus-4-1-20250805",
            "anthropic/claude-3-opus",
            "claude-3-opus-20240229",
        ],
        pricing: OpenRouterReferencePricing {
            input_per_million: 15.00,
            cached_input_per_million: 1.50,
            output_per_million: 75.00,
        },
    },
    PinnedCatalogEntry {
        canonical_model_id: "anthropic/claude-sonnet-4",
        exact_aliases: &[
            "claude-sonnet-4",
            "claude-sonnet-4-0",
            "claude-sonnet-4-20250514",
            "anthropic/claude-3.7-sonnet",
            "claude-3-7-sonnet-20250219",
            "anthropic/claude-3.5-sonnet",
            "claude-3-5-sonnet-20241022",
        ],
        pricing: OpenRouterReferencePricing {
            input_per_million: 3.00,
            cached_input_per_million: 0.30,
            output_per_million: 15.00,
        },
    },
    PinnedCatalogEntry {
        canonical_model_id: "openai/gpt-4o",
        exact_aliases: &["gpt-4o", "gpt-4o-2024-11-20", "gpt-4o-2024-08-06"],
        pricing: OpenRouterReferencePricing {
            input_per_million: 2.50,
            cached_input_per_million: 1.25,
            output_per_million: 10.00,
        },
    },
    PinnedCatalogEntry {
        canonical_model_id: "openai/gpt-4.1",
        exact_aliases: &["gpt-4.1", "gpt-4.1-2025-04-14"],
        pricing: OpenRouterReferencePricing {
            input_per_million: 2.00,
            cached_input_per_million: 0.50,
            output_per_million: 8.00,
        },
    },
];

impl OpenRouterReferencePricing {
    /// Exact canonical lookup against [`PINNED_PRICING_CATALOG`] (`PRICING_TABLE_VERSION`),
    /// returning `(pricing, PricingProvenance::PinnedCatalog { version, model_id })`.
    ///
    /// Never matches substrings: near-miss names like `my-custom-claude-finetune` or
    /// `local-deepseek-lora` return `None`.
    pub fn lookup(model: &str) -> Option<(Self, PricingProvenance)> {
        let norm = normalize_canonical_model_id(model);
        if norm.is_empty() {
            return None;
        }
        PINNED_PRICING_CATALOG.iter().find_map(|entry| {
            let exact_match =
                entry.canonical_model_id == norm || entry.exact_aliases.contains(&norm.as_str());
            exact_match.then_some((
                entry.pricing,
                PricingProvenance::PinnedCatalog {
                    version: PRICING_TABLE_VERSION,
                    model_id: entry.canonical_model_id,
                },
            ))
        })
    }

    /// Return [`PricingProvenance::PinnedCatalog`] for an exact versioned catalog model ID,
    /// or [`PricingProvenance::Unpriced`] otherwise.
    #[cfg(test)]
    pub fn provenance_for_model(model: &str) -> PricingProvenance {
        Self::lookup(model)
            .map(|(_, prov)| prov)
            .unwrap_or(PricingProvenance::Unpriced)
    }

    /// Look up OpenRouter reference pricing for an exact canonical model ID in
    /// [`PINNED_PRICING_CATALOG`].
    ///
    /// Returns `None` for unknown, custom, fine-tuned, or local models so monetary
    /// savings are never fabricated from substring heuristics (`AGENTS.md` Rules 3 & 4).
    #[cfg(test)]
    pub fn for_model(model: &str) -> Option<Self> {
        Self::lookup(model).map(|(pricing, _)| pricing)
    }
}

/// True strictly when `endpoint` is an `http`/`https` URL without embedded
/// userinfo (`user[:pass]@`) or sentinel port `0`, whose parsed host is a
/// local loopback address (`localhost`, `127.0.0.0/8`, or `[::1]`).
///
/// Transport/topology helper only: MUST NOT be used to infer `$0.00` billing
/// or `cost_complete = true`, because loopback ports commonly front billed
/// proxies, SSH tunnels, or gateways.
#[cfg(test)]
pub fn is_verified_local_loopback_endpoint(endpoint: &str) -> bool {
    let Ok(url) = url::Url::parse(endpoint.trim()) else {
        return false;
    };
    if !matches!(url.scheme(), "http" | "https") {
        return false;
    };
    if !url.username().is_empty() || url.password().is_some() {
        return false;
    }
    if url.port() == Some(0) {
        return false;
    }
    match url.host() {
        Some(url::Host::Domain(h)) => h.eq_ignore_ascii_case("localhost"),
        Some(url::Host::Ipv4(ip)) => ip.is_loopback(),
        Some(url::Host::Ipv6(ip)) => ip.is_loopback(),
        None => false,
    }
}

/// Explicit provenance of the actual inference cost behind an
/// [`OpenRouterSavings`] comparison (`AGENTS.md` Rules 3 & 4).
///
/// Zero billing is never inferred from a loopback URL (`127.0.0.1`, `[::1]`,
/// `localhost`); actual cost requires explicit provider cost receipts on every
/// completed attempt.
#[derive(Debug, Clone, Copy, PartialEq)]
pub enum CostProvenance {
    /// Complete provider-reported actual USD cost (`cost_complete == true`,
    /// finite, `>= 0.0`, including explicit `0.0` from free/local runtimes).
    ProviderReported(f64),
    /// Provider omitted `cost_usd` on one or more attempts (`cost_complete == false`
    /// or `cost_usd == None`).
    Unreported,
}

impl CostProvenance {
    /// Derive cost provenance strictly from explicit provider usage receipts.
    pub fn from_usage(cost_usd: Option<f64>, cost_complete: bool) -> Self {
        if cost_complete {
            if let Some(actual) = cost_usd.filter(|c| c.is_finite() && *c >= 0.0) {
                return Self::ProviderReported(actual);
            }
        }
        Self::Unreported
    }

    /// Derive cost provenance for one task. `_endpoint` is intentionally
    /// ignored so a loopback URL never infers `$0.00` billing without explicit
    /// provider cost metadata.
    #[cfg(test)]
    pub fn from_endpoint_and_usage(
        _endpoint: &str,
        cost_usd: Option<f64>,
        cost_complete: bool,
    ) -> Self {
        Self::from_usage(cost_usd, cost_complete)
    }
}

/// Resolve explicit [`PricingProvenance`] for an endpoint, model ID, and provider cost report.
///
/// Rules (`AGENTS.md` Rules 3 & 4):
/// 1. Complete finite non-negative provider cost -> [`PricingProvenance::ProviderReported`].
/// 2. Local loopback endpoints (`127.0.0.1`, `localhost`, `[::1]`) without explicit provider
///    cost NEVER infer `$0.00` and NEVER assume remote catalog billing -> [`PricingProvenance::Unpriced`].
/// 3. Exact canonical normalized model ID in [`PINNED_PRICING_CATALOG`] on a non-loopback
///    endpoint -> [`PricingProvenance::PinnedCatalog`].
/// 4. Near-miss substring names, custom finetunes, or unknown models -> [`PricingProvenance::Unpriced`].
#[cfg(test)]
pub fn resolve_pricing_provenance(
    endpoint: &str,
    model: &str,
    provider_cost_usd: Option<f64>,
    provider_cost_complete: bool,
) -> PricingProvenance {
    if provider_cost_complete && provider_cost_usd.is_some_and(|c| c.is_finite() && c >= 0.0) {
        return PricingProvenance::ProviderReported;
    }
    if is_verified_local_loopback_endpoint(endpoint) {
        return PricingProvenance::Unpriced;
    }
    OpenRouterReferencePricing::provenance_for_model(model)
}

/// Evaluate call/task billing honesty `(reported_cost_usd, cost_complete, provenance)`.
///
/// Whenever provider cost is absent or incomplete, `cost_complete` remains `false` (never
/// inferring `$0.00` from loopback and never fabricating provider receipts from substrings).
#[cfg(test)]
pub fn evaluate_call_pricing(
    endpoint: &str,
    model: &str,
    provider_cost_usd: Option<f64>,
    provider_cost_complete: bool,
) -> (Option<f64>, bool, PricingProvenance) {
    let valid_cost = provider_cost_usd.filter(|c| c.is_finite() && *c >= 0.0);
    if provider_cost_complete {
        if let Some(cost) = valid_cost {
            return (Some(cost), true, PricingProvenance::ProviderReported);
        }
    }
    (
        valid_cost,
        false,
        resolve_pricing_provenance(endpoint, model, None, false),
    )
}

/// Breakdown of OpenRouter-equivalent dollar value saved and token speed.
#[derive(Debug, Clone, Copy, PartialEq)]
pub struct OpenRouterSavings {
    pub uncached_input_tokens: usize,
    pub cached_input_tokens: usize,
    pub output_tokens: usize,
    pub uncached_input_usd: f64,
    pub cached_input_usd: f64,
    pub prefix_cache_saved_usd: f64,
    pub output_usd: f64,
    pub total_saved_usd: f64,
    pub tok_per_sec: Option<f64>,
    pub pricing: OpenRouterReferencePricing,
    pub catalog_provenance: PricingProvenance,
    pub multi_model_rates: bool,
}

impl OpenRouterSavings {
    /// Compute measured OpenRouter-equivalent savings strictly when ALL hold:
    /// 1) `cost_provenance` establishes explicit `ProviderReported(actual)` cost
    ///    (`cost_complete == true`, finite, `>= 0.0`),
    /// 2) `model` has an exact canonical entry in [`OpenRouterReferencePricing::lookup`],
    /// 3) `cached_prompt_tokens > 0` was reported by actual provider wire usage receipts, AND
    /// 4) positive dollar value was saved relative to `actual_cost_usd`.
    #[cfg_attr(not(test), allow(dead_code))]
    pub fn compute(
        model: &str,
        prompt_tokens: usize,
        cached_prompt_tokens: usize,
        completion_tokens: usize,
        cost_provenance: CostProvenance,
        tok_per_sec: Option<f64>,
    ) -> Option<Self> {
        let actual_cost_usd = match cost_provenance {
            CostProvenance::ProviderReported(actual) if actual.is_finite() && actual >= 0.0 => {
                actual
            }
            CostProvenance::ProviderReported(_) | CostProvenance::Unreported => {
                return None;
            }
        };
        let (pricing, catalog_provenance) = OpenRouterReferencePricing::lookup(model)?;
        let cached = cached_prompt_tokens.min(prompt_tokens);
        if cached == 0 {
            return None;
        }
        let uncached = prompt_tokens.saturating_sub(cached);
        let uncached_input_usd = (uncached as f64 / 1_000_000.0) * pricing.input_per_million;
        let cached_input_usd = (cached as f64 / 1_000_000.0) * pricing.cached_input_per_million;
        let full_uncached_input_usd =
            (prompt_tokens as f64 / 1_000_000.0) * pricing.input_per_million;
        let prefix_cache_saved_usd =
            (full_uncached_input_usd - (uncached_input_usd + cached_input_usd)).max(0.0);
        let output_usd = (completion_tokens as f64 / 1_000_000.0) * pricing.output_per_million;
        let openrouter_equiv_usd = uncached_input_usd + cached_input_usd + output_usd;
        let total_saved_usd = openrouter_equiv_usd - actual_cost_usd;
        if !total_saved_usd.is_finite() || total_saved_usd <= 0.0 {
            return None;
        }
        Some(Self {
            uncached_input_tokens: uncached,
            cached_input_tokens: cached,
            output_tokens: completion_tokens,
            uncached_input_usd,
            cached_input_usd,
            prefix_cache_saved_usd,
            output_usd,
            total_saved_usd,
            tok_per_sec: tok_per_sec.filter(|v| v.is_finite() && *v >= 0.1),
            pricing,
            catalog_provenance,
            multi_model_rates: false,
        })
    }

    /// Detailed line for `RunSummary`, `/cost`, and `/quit`.
    pub fn summary_line(&self) -> String {
        let speed_clause = match self.tok_per_sec {
            Some(tps) => format!(" · speed: {tps:.1} tok/s"),
            None => String::new(),
        };
        let rates_clause = if self.multi_model_rates {
            "per-task pinned catalog rates".to_string()
        } else {
            format!(
                "${:.2}/${:.2}/${:.2}/1M",
                self.pricing.input_per_million,
                self.pricing.cached_input_per_million,
                self.pricing.output_per_million
            )
        };
        format!(
            "openrouter value saved: ~${:.4} (${:.4} input + ${:.4} prefix-cache [saved ${:.4}] + ${:.4} output @ {rates_clause}){speed_clause}",
            self.total_saved_usd,
            self.uncached_input_usd,
            self.cached_input_usd,
            self.prefix_cache_saved_usd,
            self.output_usd,
        )
    }

    /// Compact badge for the interactive status bar.
    pub fn status_bar_badge(&self) -> String {
        let saved = if self.total_saved_usd >= 0.01 {
            format!("saved ~${:.2} OR", self.total_saved_usd)
        } else {
            format!("saved ~${:.4} OR", self.total_saved_usd)
        };
        match self.tok_per_sec {
            Some(tps) => format!("{saved} · {tps:.1} tok/s"),
            None => saved,
        }
    }
}

fn materialize_openrouter_savings(acc: &FoldedCatalogAccumulator) -> Option<OpenRouterSavings> {
    if acc.cached_input_tokens == 0 {
        return None;
    }
    let openrouter_equiv_usd = acc.uncached_input_usd + acc.cached_input_usd + acc.output_usd;
    let total_saved_usd = openrouter_equiv_usd - acc.actual_cost_usd;
    if !total_saved_usd.is_finite() || total_saved_usd <= 0.0 {
        return None;
    }
    let tok_per_sec = if acc.speed_completion_tokens > 0 && acc.speed_elapsed_ms > 0 {
        let tps = acc.speed_completion_tokens as f64 / (acc.speed_elapsed_ms as f64 / 1000.0);
        (tps.is_finite() && tps >= 0.1).then_some(tps)
    } else {
        None
    };
    Some(OpenRouterSavings {
        uncached_input_tokens: acc.uncached_input_tokens,
        cached_input_tokens: acc.cached_input_tokens,
        output_tokens: acc.output_tokens,
        uncached_input_usd: acc.uncached_input_usd,
        cached_input_usd: acc.cached_input_usd,
        prefix_cache_saved_usd: acc.prefix_cache_saved_usd,
        output_usd: acc.output_usd,
        total_saved_usd,
        tok_per_sec,
        pricing: acc.pricing,
        catalog_provenance: acc.catalog_provenance,
        multi_model_rates: acc.multi_model_rates,
    })
}

fn compute_task_catalog_accumulator(
    task: &TaskUsage,
    attempts: &[crate::api::usage::UsageAttempt],
    shapes: &[crate::api::usage::CallShape],
    task_has_estimated_fallback: bool,
) -> Option<FoldedCatalogAccumulator> {
    if (task.prompt_tokens == 0 && task.completion_tokens == 0 && task.total_tokens == 0)
        || task_has_estimated_fallback
    {
        return None;
    }
    let actual_cost_usd = match CostProvenance::from_usage(task.cost_usd, task.cost_complete) {
        CostProvenance::ProviderReported(actual) if actual.is_finite() && actual >= 0.0 => actual,
        CostProvenance::ProviderReported(_) | CostProvenance::Unreported => return None,
    };
    if attempts.is_empty()
        || attempts.iter().any(|a| {
            a.estimated_usage
                .as_ref()
                .is_some_and(crate::api::types::Usage::has_any_tokens)
        })
    {
        return None;
    }

    let mut uncached_input_tokens = 0usize;
    let mut cached_input_tokens = 0usize;
    let mut output_tokens = 0usize;
    let mut accounted_prompt_sum = 0usize;
    let mut accounted_completion_sum = 0usize;
    let mut uncached_input_usd = 0.0f64;
    let mut cached_input_usd = 0.0f64;
    let mut prefix_cache_saved_usd = 0.0f64;
    let mut output_usd = 0.0f64;
    let mut first_model: Option<(OpenRouterReferencePricing, PricingProvenance)> = None;
    let mut multi_model_rates = false;
    let mut saw_token_attempt = false;

    for attempt in attempts {
        let has_raw_tokens = attempt
            .raw_usage
            .as_ref()
            .is_some_and(crate::api::types::Usage::has_any_tokens);
        let Some(usage) = attempt.usage.as_ref() else {
            if has_raw_tokens {
                return None;
            }
            continue;
        };
        if !usage.has_any_tokens() && !has_raw_tokens {
            continue;
        }
        saw_token_attempt = true;
        let (pricing, prov) = OpenRouterReferencePricing::lookup(&attempt.model)?;
        match first_model {
            None => first_model = Some((pricing, prov)),
            Some((_, existing_prov)) if existing_prov != prov => {
                multi_model_rates = true;
            }
            Some(_) => {}
        }

        let prompt = usage.prompt_tokens;
        let completion = usage.completion_tokens;
        accounted_prompt_sum = accounted_prompt_sum.saturating_add(prompt);
        accounted_completion_sum = accounted_completion_sum.saturating_add(completion);

        let cached = if attempt.outcome == crate::api::usage::AttemptOutcome::Completed {
            usage
                .prompt_tokens_details
                .as_ref()
                .and_then(|d| d.cached_tokens)
                .filter(|&c| c > 0)
                .unwrap_or(0)
                .min(prompt)
        } else {
            0
        };
        let uncached = prompt.saturating_sub(cached);
        let u_usd = (uncached as f64 / 1_000_000.0) * pricing.input_per_million;
        let c_usd = (cached as f64 / 1_000_000.0) * pricing.cached_input_per_million;
        let full_u_usd = (prompt as f64 / 1_000_000.0) * pricing.input_per_million;
        let saved_prefix_usd = (full_u_usd - (u_usd + c_usd)).max(0.0);
        let o_usd = (completion as f64 / 1_000_000.0) * pricing.output_per_million;

        uncached_input_tokens = uncached_input_tokens.saturating_add(uncached);
        cached_input_tokens = cached_input_tokens.saturating_add(cached);
        output_tokens = output_tokens.saturating_add(completion);
        uncached_input_usd += u_usd;
        cached_input_usd += c_usd;
        prefix_cache_saved_usd += saved_prefix_usd;
        output_usd += o_usd;
    }

    if !saw_token_attempt
        || accounted_prompt_sum != task.prompt_tokens
        || accounted_completion_sum != task.completion_tokens
    {
        return None;
    }
    let (pricing, single_prov) = first_model?;
    let (speed_completion_tokens, speed_elapsed_ms) = shapes
        .iter()
        .filter(|s| s.completion_tokens > 0 && s.elapsed_ms > 0)
        .fold((0u64, 0u64), |(c, ms), s| {
            (
                c.saturating_add(s.completion_tokens),
                ms.saturating_add(s.elapsed_ms),
            )
        });

    Some(FoldedCatalogAccumulator {
        uncached_input_tokens,
        cached_input_tokens,
        output_tokens,
        uncached_input_usd,
        cached_input_usd,
        prefix_cache_saved_usd,
        output_usd,
        actual_cost_usd,
        pricing,
        catalog_provenance: if multi_model_rates {
            PricingProvenance::ProviderReported
        } else {
            single_prov
        },
        multi_model_rates,
        speed_completion_tokens,
        speed_elapsed_ms,
    })
}

/// Compute single-task [`OpenRouterSavings`] strictly from that task's own recorded
/// wire [`UsageAttempt`]s (verifying every token-consuming attempt's `model` against
/// [`PINNED_PRICING_CATALOG`] and subtracting each attempt's own `cached_tokens`).
pub(crate) fn compute_task_openrouter_savings_from_attempts(
    task: &TaskUsage,
    attempts: &[crate::api::usage::UsageAttempt],
    shapes: &[crate::api::usage::CallShape],
    task_has_estimated_fallback: bool,
) -> Option<OpenRouterSavings> {
    let acc =
        compute_task_catalog_accumulator(task, attempts, shapes, task_has_estimated_fallback)?;
    materialize_openrouter_savings(&acc)
}

/// Measure provider-reported prefix-cached prompt tokens and average decode speed
/// (`tok/s`) from the API client's recorded call shapes and completed wire attempts.
///
/// Never infers or fabricates `cached_tokens` from consecutive `CallShape`
/// prompt-length overlap: only completed provider wire receipts that explicitly
/// reported `prompt_tokens_details.cached_tokens > 0` contribute (`AGENTS.md` Rules 3 & 4).
#[cfg_attr(not(test), allow(dead_code))]
pub(crate) fn measure_cache_and_speed(
    shapes: &[crate::api::usage::CallShape],
    attempts: &[crate::api::usage::UsageAttempt],
) -> (usize, Option<f64>) {
    let cached_prompt_tokens: usize = attempts
        .iter()
        .filter(|a| a.outcome == crate::api::usage::AttemptOutcome::Completed)
        .filter_map(|a| a.usage.as_ref())
        .filter_map(|u| u.prompt_tokens_details.as_ref())
        .filter_map(|d| d.cached_tokens)
        .filter(|&c| c > 0)
        .fold(0usize, usize::saturating_add);
    let (total_comp, total_ms) = shapes
        .iter()
        .filter(|s| s.completion_tokens > 0 && s.elapsed_ms > 0)
        .fold((0u64, 0u64), |(c, ms), s| {
            (
                c.saturating_add(s.completion_tokens),
                ms.saturating_add(s.elapsed_ms),
            )
        });
    let tok_per_sec = if total_comp > 0 && total_ms > 0 {
        Some(total_comp as f64 / (total_ms as f64 / 1000.0))
    } else {
        None
    };
    (cached_prompt_tokens, tok_per_sec)
}

#[cfg(test)]
#[path = "../../tests/unit/agent/session_usage/session_usage_test.rs"]
mod tests;

fn estimated_fallback_agents() -> &'static std::sync::Mutex<std::collections::VecDeque<usize>> {
    static STORE: std::sync::OnceLock<std::sync::Mutex<std::collections::VecDeque<usize>>> =
        std::sync::OnceLock::new();
    STORE.get_or_init(|| std::sync::Mutex::new(std::collections::VecDeque::new()))
}

pub(crate) fn mark_agent_task_estimated_fallback(agent_key: usize) {
    let mut q = estimated_fallback_agents()
        .lock()
        .unwrap_or_else(|e| e.into_inner());
    if !q.contains(&agent_key) {
        if q.len() >= 4_096 {
            q.pop_front();
        }
        q.push_back(agent_key);
    }
}

pub(crate) fn clear_agent_task_estimated_fallback(agent_key: usize) {
    let mut q = estimated_fallback_agents()
        .lock()
        .unwrap_or_else(|e| e.into_inner());
    q.retain(|&k| k != agent_key);
}

pub(crate) fn agent_task_has_estimated_fallback(agent_key: usize) -> bool {
    let q = estimated_fallback_agents()
        .lock()
        .unwrap_or_else(|e| e.into_inner());
    q.contains(&agent_key)
}

#[cfg(test)]
mod fallback_cost_label_tests {
    use super::*;

    #[test]
    fn render_cost_lines_withholds_measured_label_when_fallback_estimates_contributed() {
        let task = TaskUsage {
            prompt_tokens: 1_200,
            completion_tokens: 300,
            total_tokens: 1_500,
            cost_usd: None,
            cost_complete: false,
            unmetered_attempts: 1,
            token_accounting_complete: true,
        };
        let measured_lines = SessionUsage::default()
            .with_task_estimated(&task, false)
            .render_cost_lines(1_500)
            .join("\n");
        assert!(
            measured_lines.contains("all model calls, measured"),
            "{measured_lines}"
        );

        let fallback_lines = SessionUsage::default()
            .with_task_estimated(&task, true)
            .render_cost_lines(1_500)
            .join("\n");
        assert!(
            !fallback_lines.contains("all model calls, measured"),
            "fallback estimate must not claim provider-measured total: {fallback_lines}"
        );
        assert!(
            fallback_lines
                .contains("includes tokenizer fallback estimates — not provider-measured"),
            "{fallback_lines}"
        );
    }

    #[test]
    fn render_quit_line_appends_fallback_estimate_disclosure_when_present() {
        let task = TaskUsage {
            prompt_tokens: 1_200,
            completion_tokens: 300,
            total_tokens: 1_500,
            cost_usd: None,
            cost_complete: false,
            unmetered_attempts: 1,
            token_accounting_complete: true,
        };
        let measured_quit = SessionUsage::default()
            .with_task_estimated(&task, false)
            .render_quit_line(1_500)
            .expect("non-zero usage renders quit line");
        assert!(
            !measured_quit
                .contains(" (includes tokenizer fallback estimates — not provider-measured)"),
            "measured usage must not include fallback disclosure: {measured_quit}"
        );

        let fallback_quit = SessionUsage::default()
            .with_task_estimated(&task, true)
            .render_quit_line(1_500)
            .expect("non-zero usage renders quit line");
        assert!(
            fallback_quit
                .ends_with(" (includes tokenizer fallback estimates — not provider-measured)"),
            "fallback usage must disclose tokenizer fallback estimates in /quit line: {fallback_quit}"
        );
    }
}
