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
    /// True when any folded task included tokenizer fallback estimates instead
    /// of complete provider-reported token counts.
    pub has_estimated_fallback: bool,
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
            has_estimated_fallback: false,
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
    pub(crate) fn with_task_and_endpoint(
        &self,
        task: &TaskUsage,
        task_has_estimated_fallback: bool,
        _endpoint: &str,
    ) -> Self {
        let cost_usd = match (self.cost_usd, task.cost_usd) {
            (None, None) => None,
            (a, b) => Some(a.unwrap_or(0.0) + b.unwrap_or(0.0)),
        };
        let used = task.total_tokens > 0;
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
            has_estimated_fallback: self.has_estimated_fallback
                || (used && task_has_estimated_fallback),
        }
    }

    /// Session-level cost provenance across all folded tasks (`AGENTS.md` Rules 3 & 4).
    ///
    /// Requires explicit provider-reported cost provenance across every
    /// token-consuming task; never infers `$0.00` from a loopback URL.
    pub(crate) fn cost_provenance(&self) -> CostProvenance {
        if self.tasks == 0 {
            return CostProvenance::Unreported;
        }
        CostProvenance::from_usage(self.cost_usd, self.cost_complete)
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
        if self.total_tokens == 0 {
            return None;
        }
        let fallback_clause = if self.has_estimated_fallback {
            " (includes tokenizer fallback estimates — not provider-measured)"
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

impl OpenRouterReferencePricing {
    /// Look up OpenRouter reference pricing for an explicitly identified model family.
    ///
    /// Returns `None` for unknown, custom, or local models so monetary savings
    /// are never fabricated from an assumed default price tier (`AGENTS.md` Rules 3 & 4).
    pub fn for_model(model: &str) -> Option<Self> {
        let lower = model.trim().to_ascii_lowercase();
        if lower.is_empty() {
            return None;
        }
        if lower.contains("deepseek-r1") || lower.ends_with("/r1") {
            Some(Self {
                input_per_million: 0.55,
                cached_input_per_million: 0.14,
                output_per_million: 2.19,
            })
        } else if lower.contains("deepseek-v3")
            || lower.contains("deepseek-v4")
            || lower.contains("deepseek-chat")
        {
            Some(Self {
                input_per_million: 0.27,
                cached_input_per_million: 0.07,
                output_per_million: 1.10,
            })
        } else if lower.contains("qwen") {
            Some(Self {
                input_per_million: 0.30,
                cached_input_per_million: 0.075,
                output_per_million: 1.20,
            })
        } else if lower.contains("glm") {
            Some(Self {
                input_per_million: 0.50,
                cached_input_per_million: 0.125,
                output_per_million: 2.00,
            })
        } else if lower.contains("opus") {
            Some(Self {
                input_per_million: 15.00,
                cached_input_per_million: 1.50,
                output_per_million: 75.00,
            })
        } else if lower.contains("sonnet") {
            Some(Self {
                input_per_million: 3.00,
                cached_input_per_million: 0.30,
                output_per_million: 15.00,
            })
        } else {
            None
        }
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
}

impl OpenRouterSavings {
    /// Compute measured OpenRouter-equivalent savings strictly when ALL hold:
    /// 1) `cost_provenance` establishes explicit `ProviderReported(actual)` cost
    ///    (`cost_complete == true`, finite, `>= 0.0`),
    /// 2) `model` has an explicit entry in [`OpenRouterReferencePricing::for_model`],
    /// 3) `cached_prompt_tokens > 0` was reported by actual provider wire usage receipts, AND
    /// 4) positive dollar value was saved relative to `actual_cost_usd`.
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
        let pricing = OpenRouterReferencePricing::for_model(model)?;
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
        })
    }

    /// Detailed line for `RunSummary`, `/cost`, and `/quit`.
    pub fn summary_line(&self) -> String {
        let speed_clause = match self.tok_per_sec {
            Some(tps) => format!(" · speed: {tps:.1} tok/s"),
            None => String::new(),
        };
        format!(
            "openrouter value saved: ~${:.4} (${:.4} input + ${:.4} prefix-cache [saved ${:.4}] + ${:.4} output @ ${:.2}/${:.2}/${:.2}/1M){}",
            self.total_saved_usd,
            self.uncached_input_usd,
            self.cached_input_usd,
            self.prefix_cache_saved_usd,
            self.output_usd,
            self.pricing.input_per_million,
            self.pricing.cached_input_per_million,
            self.pricing.output_per_million,
            speed_clause,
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

/// Measure provider-reported prefix-cached prompt tokens and average decode speed
/// (`tok/s`) from the API client's recorded call shapes and completed wire attempts.
///
/// Never infers or fabricates `cached_tokens` from consecutive `CallShape`
/// prompt-length overlap: only completed provider wire receipts that explicitly
/// reported `prompt_tokens_details.cached_tokens > 0` contribute (`AGENTS.md` Rules 3 & 4).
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
