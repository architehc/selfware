//! Interactive `selfware boot` wizard: recommend a recipe card, emit its
//! config, then verify it with `llm-doctor` and loop on failure.
//!
//! The question/answer flow goes through the [`BootIo`] abstraction so tests
//! can script answers headlessly ([`ScriptedIo`]). The doctor invocation is
//! injected as a closure for the same reason.

use std::io::{BufRead, IsTerminal, Write};
use std::path::{Path, PathBuf};

use anyhow::{bail, Context, Result};

use super::cards::{find_card, RecipeCard};

/// Max doctor rounds before the wizard stops retrying.
const MAX_VERIFY_ATTEMPTS: usize = 3;

/// Terminal I/O abstraction for the wizard.
pub trait BootIo {
    /// Print a line to the user.
    fn say(&mut self, message: &str);
    /// Show `prompt` and return the user's answer (trimmed; empty on EOF,
    /// mirroring `read_line` behaviour so defaults apply).
    fn ask(&mut self, prompt: &str) -> Result<String>;
}

/// Real stdin/stdout implementation.
pub struct StdinIo;

impl BootIo for StdinIo {
    fn say(&mut self, message: &str) {
        println!("{}", message);
    }

    fn ask(&mut self, prompt: &str) -> Result<String> {
        print!("{}", prompt);
        std::io::stdout().flush()?;
        let mut line = String::new();
        std::io::stdin().lock().read_line(&mut line)?;
        Ok(line.trim().to_string())
    }
}

/// Scripted answers for headless tests. Answers are consumed FIFO; running
/// out behaves like EOF (empty answer → the default branch), and everything
/// `say` prints is captured in `said` for assertions.
#[derive(Default)]
pub struct ScriptedIo {
    answers: std::collections::VecDeque<String>,
    pub said: Vec<String>,
}

impl ScriptedIo {
    pub fn new(answers: impl IntoIterator<Item = impl Into<String>>) -> Self {
        Self {
            answers: answers.into_iter().map(Into::into).collect(),
            said: Vec::new(),
        }
    }
}

impl BootIo for ScriptedIo {
    fn say(&mut self, message: &str) {
        self.said.push(message.to_string());
    }

    fn ask(&mut self, _prompt: &str) -> Result<String> {
        Ok(self.answers.pop_front().unwrap_or_default())
    }
}

/// Model info reported by a running server's `/v1/models`.
pub struct DetectedModel {
    pub id: String,
    pub context_length: Option<usize>,
}

/// What the interview decided: the card plus any user/server overrides.
pub struct WizardPlan {
    pub card: &'static RecipeCard,
    pub model_override: Option<String>,
    pub context_override: Option<usize>,
    /// OpenRouter key to store in the OS keyring (never written to config).
    pub api_key: Option<String>,
    pub config_path: PathBuf,
}

/// Where boot writes its config by default — the GLOBAL config path, not
/// `./selfware.toml`: boot is recovery/onboarding, not project setup, and a
/// checkout-local file would be subject to untrusted-repo stripping.
pub fn default_config_path() -> PathBuf {
    dirs::home_dir()
        .map(|h| h.join(".config").join("selfware").join("config.toml"))
        .unwrap_or_else(|| PathBuf::from("selfware.toml"))
}

/// Select the highest-tier verified recipe card for `env` whose measured RAM /
/// VRAM and disk readiness pass (`local-inkling-2-mini` -> `local-bonsai-27b`
/// -> `local-lfm3-64k` -> `local-bundled`), falling back honestly to
/// `openrouter-free` when the host cannot satisfy even Tier 1 local resources.
pub fn select_best_verified_card_for_environment(
    env: &crate::boot::chat::BootChatEnvironment,
) -> &'static RecipeCard {
    const LOCAL_TIER_PRIORITY: &[(&str, &str)] = &[
        (
            crate::boot::model::INKLING_2_MINI_MODEL_ID,
            "local-inkling-2-mini",
        ),
        (crate::boot::model::BONSAI_27B_MODEL_ID, "local-bonsai-27b"),
        ("lfm3-1.7b-gsq-1gb", "local-lfm3-64k"),
        (crate::boot::model::SHIPPED_BOOT_MODEL_ID, "local-bundled"),
    ];

    for &(model_id, card_name) in LOCAL_TIER_PRIORITY {
        if let Some(tier) = env.tiers.iter().find(|t| t.spec.id == model_id) {
            let disk_ready = tier.readiness.disk_measured && tier.readiness.disk_ok;
            if tier.hardware_fits && disk_ready {
                if let Some(card) = find_card(card_name) {
                    return card;
                }
            }
        }
    }

    find_card("openrouter-free").unwrap()
}

/// Build a deterministic [`WizardPlan`] for `selfware boot --auto` from a probed
/// [`crate::boot::chat::BootChatEnvironment`] and optional explicit config path.
pub fn build_auto_wizard_plan(
    env: &crate::boot::chat::BootChatEnvironment,
    config_path: Option<PathBuf>,
) -> WizardPlan {
    let card = select_best_verified_card_for_environment(env);
    WizardPlan {
        card,
        model_override: None,
        context_override: None,
        api_key: None,
        config_path: config_path.unwrap_or_else(default_config_path),
    }
}

/// Format a compact Measured PC Capability Summary block for the wizard header.
fn format_wizard_capability_summary(
    env: &crate::boot::chat::BootChatEnvironment,
    rec_card: &RecipeCard,
) -> Vec<String> {
    let caps = &env.capabilities;
    let hw = &caps.hardware;
    let ram_desc = if env.memory.measured {
        format!(
            "{} MiB free / {} MiB total",
            env.memory.system_available_mb, env.memory.system_total_mb
        )
    } else {
        format!("unmeasured free / {} MiB total", hw.ram_total_mb)
    };
    let gpu_desc = match hw.primary_gpu() {
        Some(g) if g.unified_memory => {
            let usable = hw.effective_accelerator_memory_mb();
            if g.vram_free_measured && usable > 0 {
                format!(
                    "{} ({} MiB unified, {} MiB usable)",
                    g.name, g.vram_total_mb, usable
                )
            } else {
                format!(
                    "{} ({} MiB unified, working set unmeasured)",
                    g.name, g.vram_total_mb
                )
            }
        }
        Some(g) if g.vram_free_measured => format!(
            "{} ({} / {} MiB free VRAM)",
            g.name, g.vram_free_mb, g.vram_total_mb
        ),
        Some(g) => format!("{} ({} MiB VRAM, free unmeasured)", g.name, g.vram_total_mb),
        None => format!("none (CPU SIMD: {})", hw.cpu_isa.label()),
    };
    let disk_desc = if env.disk_measured {
        format!(
            "{} MiB ({:.1} GiB) free",
            env.disk_available_mb,
            env.disk_available_mb as f64 / 1024.0
        )
    } else {
        "unmeasured".to_string()
    };
    vec![
        "Measured PC Capability Summary:".to_string(),
        format!(
            "  CPU: {} ({} cores, {}) | Pure-Rust Backend: {} | KV Precision: {}",
            hw.cpu_brand,
            hw.cpu_cores,
            hw.cpu_isa.label(),
            caps.selected_compute_backend.as_str(),
            caps.recommended_kv_precision.as_str(),
        ),
        format!("  RAM: {ram_desc} | GPU: {gpu_desc} | Disk: {disk_desc}"),
        format!(
            "  Recommended zero-key card: `{}` (`{}`) — {}",
            rec_card.name, rec_card.model, caps.rationale
        ),
    ]
}

/// Run the question/answer flow. `detect` probes a local server's
/// `/v1/models` for cards that don't pin a model id; tests inject a stub.
///
/// Returns `Ok(None)` when the user declines setup ("nothing yet" branch).
pub fn interview(
    io: &mut dyn BootIo,
    detect: &dyn Fn(&RecipeCard) -> Option<DetectedModel>,
) -> Result<Option<WizardPlan>> {
    interview_with_readiness(io, detect, None)
}

pub(crate) fn interview_with_readiness(
    io: &mut dyn BootIo,
    detect: &dyn Fn(&RecipeCard) -> Option<DetectedModel>,
    readiness_override: Option<crate::boot::model::ModelResourceReadiness>,
) -> Result<Option<WizardPlan>> {
    let boot_dir = crate::boot::model::boot_dir();
    let boot_env = crate::boot::chat::probe_boot_chat_environment(&boot_dir);
    let rec_card = select_best_verified_card_for_environment(&boot_env);

    io.say("selfware boot — recovery setup assistant");
    io.say("Every config here comes from a verified recipe card, never from a model's guess.");
    io.say("");
    for line in format_wizard_capability_summary(&boot_env, rec_card) {
        io.say(&line);
    }
    io.say("");
    io.say("What do you have to run models with?");
    if crate::config::is_local_endpoint(rec_card.endpoint) {
        io.say(&format!(
            "  [0] Recommended for this PC — {} (zero-key pure-Rust engine, auto-configured)",
            rec_card.name
        ));
    } else {
        io.say(&format!(
            "  [0] Recommended for this PC — {} (host RAM/disk below local floor)",
            rec_card.name
        ));
    }
    io.say("  [1] An OpenRouter API key");
    io.say("  [2] A local server (Ollama / vLLM / SGLang / LM Studio / Bundled)");
    io.say("  [3] Nothing yet");
    io.say(
        "  [4] Selfware Cloud (https://llm.selfware.design/v1 — deepseek-v4.1-flash, 1M context)",
    );
    let choice = io.ask("  > ")?;

    let (card, model_override, context_override, api_key) = match choice.trim() {
        "0" => (rec_card, None, None, None),
        "1" => {
            io.say("Which OpenRouter recipe?");
            io.say("  [1] openrouter-free  — nemotron-3-ultra free slug, 1M context (recommended)");
            io.say("  [2] openrouter-inkling — inkling free slug, 256k output budget");
            let pick = io.ask("  > ")?;
            let card = if pick.trim() == "2" {
                find_card("openrouter-inkling").unwrap()
            } else {
                find_card("openrouter-free").unwrap()
            };
            let key = io.ask(
                "  Paste your OpenRouter API key (stored in your OS keyring, blank to skip): ",
            )?;
            let api_key = (!key.is_empty()).then_some(key);
            (card, None, None, api_key)
        }
        "2" => {
            let readiness = readiness_override.clone().unwrap_or_else(|| {
                crate::boot::model::check_model_resource_readiness(
                    Some(crate::boot::model::SHIPPED_BOOT_MODEL_ID),
                    None,
                    &crate::boot::model::boot_dir(),
                )
            });
            let ram_str = if readiness.ram_measured {
                format!("{} MiB free RAM", readiness.available_ram_mb)
            } else {
                "unmeasured RAM".to_string()
            };
            let disk_str = if readiness.disk_measured {
                format!("{} MiB free disk", readiness.available_disk_mb)
            } else {
                "unmeasured disk".to_string()
            };
            io.say("Which local server?");
            if readiness.is_ready() {
                io.say(&format!(
                    "  Host resources: {ram_str}, {disk_str} — recommended local fit: {} (ctx {})",
                    readiness.recommended_model_id, readiness.recommended_context_length
                ));
            } else {
                io.say(&format!(
                    "  Host resources: {ram_str}, {disk_str} — local bundled fit not verified"
                ));
            }
            for tip in &readiness.tips {
                io.say(&format!("  {}", tip));
            }
            io.say("  [1] Ollama (http://localhost:11434/v1)");
            io.say("  [2] vLLM / SGLang (http://localhost:8000/v1)");
            io.say("  [3] LM Studio (http://localhost:1234/v1)");
            io.say("  [4] Bundled local engine (pure-Rust in-process + functiongemma-270m-it-UD-Q6_K_XL.gguf on http://127.0.0.1:8787/v1 — 273 MB, ~476 MiB RAM, 32k ctx)");
            io.say("  [5] LFM3-1.7B GSQ 1GB CPU runner (LFM3-1.7B-GSQ-1GB-IQ4_XS_RCO.gguf on http://127.0.0.1:8787/v1 — 64k/128k/256k ctx)");
            io.say("  [6] LFM3-1.7B GSQ+SLQ 1.58GB CPU runner (LFM3-1.7B-GSQ-Q6_K_SLQ.gguf on http://127.0.0.1:8787/v1 — 64k/128k/256k ctx)");
            io.say("  [7] LFM3-1.7B GSQ 64k  (65,536 ctx, ~1.49 GiB RAM)");
            io.say("  [8] LFM3-1.7B GSQ 128k (131,072 ctx, ~1.89 GiB RAM)");
            io.say("  [9] LFM3-1.7B GSQ 256k (262,144 ctx, ~1.95 GiB RAM)");
            io.say("  [10] Ternary-Bonsai-2.5-27B (<8 GiB tier — PTQ1_0 5.58 GiB on http://127.0.0.1:8787/v1, 32k ctx)");
            io.say("  [11] Inkling-2-Mini GSQ-RCO (12+ GiB VRAM / 16+ GiB unified flagship MoE on http://127.0.0.1:8787/v1, 32k ctx)");
            io.say(
                "  [12] FunctionGemma 270M IT (explicit 32k GGUF card on http://127.0.0.1:8787/v1)",
            );
            io.say("  [13] Apple Silicon MLX server (mlx_lm.server on http://127.0.0.1:8080/v1)");
            let pick = io.ask("  > ")?;
            match pick.trim() {
                "4" => (find_card("local-bundled").unwrap(), None, None, None),
                "5" | "6" => {
                    let card = if pick.trim() == "6" {
                        find_card("local-lfm3-slq").unwrap()
                    } else {
                        find_card("local-lfm3-1gb").unwrap()
                    };
                    io.say("  Which context window for LFM3-1.7B-GSQ?");
                    io.say("    [1] 64k  (65,536 tokens, ~1.49 GiB RAM — default)");
                    io.say("    [2] 128k (131,072 tokens, ~1.89 GiB RAM)");
                    io.say("    [3] 256k (262,144 tokens, ~1.95 GiB RAM)");
                    let ctx_pick = io.ask("  > ")?;
                    let ctx_override = match ctx_pick.trim() {
                        "2" | "128k" | "131072" => Some(crate::boot::model::LFM3_CTX_128K),
                        "3" | "256k" | "262144" => Some(crate::boot::model::LFM3_CTX_256K),
                        _ => None,
                    };
                    (card, None, ctx_override, None)
                }
                "7" => (find_card("local-lfm3-64k").unwrap(), None, None, None),
                "8" => (find_card("local-lfm3-128k").unwrap(), None, None, None),
                "9" => (find_card("local-lfm3-256k").unwrap(), None, None, None),
                "10" => (find_card("local-bonsai-27b").unwrap(), None, None, None),
                "11" => (find_card("local-inkling-2-mini").unwrap(), None, None, None),
                "12" => (
                    find_card("local-functiongemma-270m").unwrap(),
                    None,
                    None,
                    None,
                ),
                _ => {
                    let card = match pick.trim() {
                        "2" => find_card("vllm").unwrap(),
                        "3" => find_card("lmstudio").unwrap(),
                        "13" => find_card("local-mlx").unwrap(),
                        _ => find_card("ollama").unwrap(),
                    };
                    if card.needs_model_detection() {
                        match detect(card) {
                            Some(detected) => {
                                io.say(&format!("  Detected served model: {}", detected.id));
                                (card, Some(detected.id), detected.context_length, None)
                            }
                            None => {
                                io.say("  Could not query /v1/models — is the server running?");
                                let mut model = String::new();
                                for _ in 0..3 {
                                    model = io.ask("  Model id to use (exactly as served): ")?;
                                    if !model.is_empty() {
                                        break;
                                    }
                                    io.say("  A model id is required for this card.");
                                }
                                if model.is_empty() {
                                    bail!(
                                        "card '{}' needs a model id and none was given",
                                        card.name
                                    );
                                }
                                (card, Some(model), None, None)
                            }
                        }
                    } else {
                        let answer = io.ask(&format!("  Model tag to use [{}]: ", card.model))?;
                        let model_override = (!answer.is_empty()).then_some(answer);
                        (card, model_override, None, None)
                    }
                }
            }
        }
        "4" => (find_card("selfware-design").unwrap(), None, None, None),
        _ => {
            let hw = crate::engine::probe_hardware();
            let boot_dir = crate::boot::model::boot_dir();
            let rec_model_id = hw.recommended_cohort_model_id();
            let readiness = readiness_override.unwrap_or_else(|| {
                crate::boot::model::check_model_resource_readiness(
                    Some(rec_model_id),
                    None,
                    &boot_dir,
                )
            });
            let ram_free_str = if readiness.ram_measured {
                format!("{} MiB free", readiness.available_ram_mb)
            } else {
                "unmeasured".to_string()
            };
            let disk_free_str = if readiness.disk_measured {
                format!("{} MiB free disk", readiness.available_disk_mb)
            } else {
                "unmeasured disk".to_string()
            };
            let total_ram_str = if hw.ram_total_mb > 0 {
                format!(
                    "{:.1} GiB total RAM ({ram_free_str})",
                    hw.ram_total_mb as f64 / 1024.0
                )
            } else {
                format!("unmeasured total RAM ({ram_free_str})")
            };
            let local_card_name: Option<&'static str> = if readiness.is_ready() {
                Some(match rec_model_id {
                    crate::boot::model::INKLING_2_MINI_MODEL_ID => "local-inkling-2-mini",
                    crate::boot::model::BONSAI_27B_MODEL_ID => "local-bonsai-27b",
                    "lfm3-1.7b-gsq-slq" => "local-lfm3-slq",
                    "lfm3-1.7b-gsq-1gb" => "local-lfm3-64k",
                    _ => "local-bundled",
                })
            } else {
                None
            };
            io.say("");
            if let Some(card_name) = local_card_name {
                io.say(&format!(
                    "Measured hardware fit: {total_ram_str}, backend {}, {disk_free_str} → recommended zero-key local card: `{card_name}` (`{rec_model_id}`).",
                    hw.preferred_backend().as_str(),
                ));
                io.say("No server and no key yet — three quick options:");
                io.say("  • [y] OpenRouter free tier (`openrouter-free`) — create a free key at https://openrouter.ai/keys");
                io.say(&format!(
                    "  • [l] Zero-key local bundled engine (`{card_name}` on http://127.0.0.1:8787/v1)"
                ));
                io.say("  • [c] Selfware Cloud (`selfware-design` — https://llm.selfware.design/v1, deepseek-v4.1-flash, 1M ctx)");
            } else {
                io.say(&format!(
                    "Local bundled readiness check failed ({total_ram_str}, backend {}, {disk_free_str}) — zero-key local engine is not recommended; choose a remote provider.",
                    hw.preferred_backend().as_str(),
                ));
                for tip in &readiness.tips {
                    io.say(&format!("  {}", tip));
                }
                io.say("No server and no key yet — remote options:");
                io.say("  • [y] OpenRouter free tier (`openrouter-free`) — create a free key at https://openrouter.ai/keys");
                io.say("  • [c] Selfware Cloud (`selfware-design` — https://llm.selfware.design/v1, deepseek-v4.1-flash, 1M ctx)");
            }
            let prompt = if local_card_name.is_some() {
                "  Set up openrouter-free [y], zero-key local [l], selfware-design [c], or cancel [N]: "
            } else {
                "  Set up openrouter-free [y], selfware-design [c], or cancel [N]: "
            };
            let go = io.ask(prompt)?;
            match go.trim().to_ascii_lowercase().as_str() {
                "y" | "yes" | "openrouter" => {
                    let key = io.ask(
                        "  Paste your OpenRouter API key (stored in your OS keyring, blank to skip): ",
                    )?;
                    let api_key = (!key.is_empty()).then_some(key);
                    (find_card("openrouter-free").unwrap(), None, None, api_key)
                }
                "l" | "local" | "bundled" if local_card_name.is_some() => (
                    find_card(local_card_name.unwrap()).unwrap(),
                    None,
                    None,
                    None,
                ),
                "c" | "cloud" | "selfware" | "selfware-design" => {
                    (find_card("selfware-design").unwrap(), None, None, None)
                }
                _ => {
                    io.say("  No problem. Re-run `selfware boot` any time; `selfware boot --check` self-tests.");
                    return Ok(None);
                }
            }
        }
    };

    io.say("");
    io.say(&format!(
        "  Recipe card '{}' → {} (model: {})",
        card.name,
        card.endpoint,
        model_override.as_deref().unwrap_or(card.model)
    ));
    io.say(&format!("  {}", card.notes));

    Ok(Some(WizardPlan {
        card,
        model_override,
        context_override,
        api_key,
        config_path: default_config_path(),
    }))
}

/// Merge a newly rendered backend/model TOML body onto an existing config TOML while
/// preserving ALL unrelated user sections and settings (`[safety]`, `[ui]`, `[yolo]`,
/// `[continuous_work]`, `[mcp]`, `[phi]`, `[[hooks]]`, `[retry]`, `[qa]`, `execution_mode`,
/// `compact_mode`, unrelated `[agent]` keys, and non-default `[models.*]` profiles).
pub fn merge_config_preserving_unrelated_settings(
    existing_toml: &str,
    rendered_toml: &str,
) -> Result<String> {
    let Ok(toml::Value::Table(existing_table)) = toml::from_str::<toml::Value>(existing_toml)
    else {
        return Ok(rendered_toml.to_string());
    };
    let toml::Value::Table(rendered_table) = toml::from_str::<toml::Value>(rendered_toml)
        .context("parsing rendered config TOML while merging existing settings")?
    else {
        return Ok(rendered_toml.to_string());
    };

    let mut merged = existing_table.clone();

    let existing_ep = existing_table.get("endpoint").and_then(|v| v.as_str());
    let rendered_ep = rendered_table.get("endpoint").and_then(|v| v.as_str());
    if existing_ep != rendered_ep && !rendered_table.contains_key("api_key") {
        merged.remove("api_key");
    }

    for key in [
        "endpoint",
        "model",
        "max_tokens",
        "context_length",
        "temperature",
    ] {
        if let Some(val) = rendered_table.get(key) {
            merged.insert(key.to_string(), val.clone());
        } else {
            merged.remove(key);
        }
    }

    for (k, v) in &rendered_table {
        if matches!(
            k.as_str(),
            "endpoint"
                | "model"
                | "max_tokens"
                | "context_length"
                | "temperature"
                | "safety"
                | "agent"
                | "models"
        ) {
            continue;
        }
        merged.insert(k.clone(), v.clone());
    }

    // Merge `[agent]`: update card-specified `[agent]` keys (e.g. `native_function_calling`)
    // while keeping every unrelated user `[agent]` key (`max_iterations`, `step_timeout_secs`, etc.).
    match rendered_table.get("agent") {
        Some(toml::Value::Table(rendered_agent)) => {
            let entry = merged
                .entry("agent".to_string())
                .or_insert_with(|| toml::Value::Table(toml::map::Map::new()));
            if let Some(agent_tbl) = entry.as_table_mut() {
                for (k, v) in rendered_agent {
                    agent_tbl.insert(k.clone(), v.clone());
                }
            } else {
                *entry = toml::Value::Table(rendered_agent.clone());
            }
        }
        _ => {
            if let Some(toml::Value::Table(agent_tbl)) = merged.get_mut("agent") {
                agent_tbl.remove("native_function_calling");
                if agent_tbl.is_empty() {
                    merged.remove("agent");
                }
            }
        }
    }

    if let Some(new_ctx) = merged
        .get("context_length")
        .and_then(|v| v.as_integer())
        .and_then(|n| usize::try_from(n).ok())
        .filter(|&c| c > 0)
    {
        if let Some(toml::Value::Table(agent_tbl)) = merged.get_mut("agent") {
            let stale_budget = agent_tbl
                .get("token_budget")
                .and_then(|v| v.as_integer())
                .and_then(|n| usize::try_from(n).ok())
                .is_some_and(|tb| tb == 0 || tb > new_ctx);
            if stale_budget {
                agent_tbl.remove("token_budget");
            }
            let effective_budget = agent_tbl
                .get("token_budget")
                .and_then(|v| v.as_integer())
                .and_then(|n| usize::try_from(n).ok())
                .unwrap_or(new_ctx * 3 / 5);
            if agent_tbl
                .get("token_safety_margin")
                .and_then(|v| v.as_integer())
                .and_then(|n| usize::try_from(n).ok())
                .is_some_and(|m| m >= effective_budget)
            {
                agent_tbl.remove("token_safety_margin");
            }
            if agent_tbl.is_empty() {
                merged.remove("agent");
            }
        }
    }

    // Merge `[safety]`: existing user `[safety]` keys (`allowed_paths`, `denied_paths`,
    // `protected_branches`, `strict_permissions`, etc.) ALWAYS win over card boilerplate.
    if let Some(toml::Value::Table(rendered_safety)) = rendered_table.get("safety") {
        let entry = merged
            .entry("safety".to_string())
            .or_insert_with(|| toml::Value::Table(toml::map::Map::new()));
        if let Some(safety_tbl) = entry.as_table_mut() {
            for (k, v) in rendered_safety {
                safety_tbl.entry(k.clone()).or_insert_with(|| v.clone());
            }
        }
    }

    // Preserve all non-default `[models.*]` user profiles while clearing stale `[models.default]`
    // unless `rendered_table` explicitly provided one, so `Config::load` synthesizes `"default"`
    // from the updated top-level `endpoint` and `model`.
    let rendered_models = rendered_table.get("models").and_then(|v| v.as_table());
    if let Some(toml::Value::Table(existing_models)) = merged.get_mut("models") {
        if !rendered_models.is_some_and(|rm| rm.contains_key("default")) {
            existing_models.remove("default");
        }
        if let Some(rm) = rendered_models {
            for (name, profile) in rm {
                existing_models.insert(name.clone(), profile.clone());
            }
        }
        if existing_models.is_empty() {
            merged.remove("models");
        }
    } else if let Some(rm) = rendered_models {
        merged.insert("models".to_string(), toml::Value::Table(rm.clone()));
    }

    let header_comments: Vec<&str> = rendered_toml
        .lines()
        .take_while(|l| {
            let t = l.trim();
            t.is_empty() || t.starts_with('#')
        })
        .collect();
    let serialize_with_header = |tbl: &toml::map::Map<String, toml::Value>| -> Result<String> {
        let body = toml::to_string_pretty(&toml::Value::Table(tbl.clone()))
            .context("serializing merged config TOML")?;
        if header_comments.is_empty() {
            Ok(body)
        } else {
            let hdr = header_comments.join("\n");
            Ok(format!("{}\n\n{}", hdr.trim_end(), body))
        }
    };

    let candidate = serialize_with_header(&merged)?;
    if !rendered_table.contains_key("extra_body")
        && merged.contains_key("extra_body")
        && crate::config::Config::validate_generated_toml(&candidate).is_err()
    {
        let mut without_stale_extra = merged.clone();
        without_stale_extra.remove("extra_body");
        let retried = serialize_with_header(&without_stale_extra)?;
        if crate::config::Config::validate_generated_toml(&retried).is_ok() {
            return Ok(retried);
        }
    }
    Ok(candidate)
}

/// Backwards-compatible alias for [`merge_config_preserving_unrelated_settings`]:
/// preserves `[safety]` AND all other unrelated user settings (`P0.2`).
pub fn merge_preserved_safety_section(existing_toml: &str, rendered_toml: &str) -> Result<String> {
    merge_config_preserving_unrelated_settings(existing_toml, rendered_toml)
}

/// Exact backup path (`<config_path>.prev.bak`) where prior config bytes are saved before replacement.
pub fn previous_config_backup_path(config_path: &Path) -> PathBuf {
    let mut os = config_path.as_os_str().to_os_string();
    os.push(".prev.bak");
    PathBuf::from(os)
}

fn read_regular_file_bytes_nofollow(path: &Path, max_bytes: u64) -> Result<Vec<u8>> {
    use std::io::Read;

    crate::boot::model::validate_safe_host_target_path(path)?;
    let meta = std::fs::symlink_metadata(path)
        .with_context(|| format!("inspecting {}", path.display()))?;
    if meta.file_type().is_symlink() {
        bail!(
            "refusing to read config through symlink at {}",
            path.display()
        );
    }
    if !meta.file_type().is_file() {
        bail!("refusing to read non-regular file at {}", path.display());
    }
    if meta.len() > max_bytes {
        bail!(
            "refusing to read oversized config file ({} bytes > {} cap) at {}",
            meta.len(),
            max_bytes,
            path.display()
        );
    }

    let mut opts = std::fs::OpenOptions::new();
    opts.read(true);
    #[cfg(unix)]
    {
        use std::os::unix::fs::OpenOptionsExt;
        opts.custom_flags(libc::O_NOFOLLOW | libc::O_CLOEXEC | libc::O_NONBLOCK);
    }
    let file = opts
        .open(path)
        .with_context(|| format!("opening {}", path.display()))?;
    if !file
        .metadata()
        .with_context(|| format!("reading metadata for {}", path.display()))?
        .file_type()
        .is_file()
    {
        bail!("refusing non-regular file handle at {}", path.display());
    }
    let mut buf = Vec::with_capacity(meta.len() as usize);
    file.take(max_bytes + 1)
        .read_to_end(&mut buf)
        .with_context(|| format!("reading {}", path.display()))?;
    if buf.len() as u64 > max_bytes {
        bail!(
            "config file grew past {} byte cap while reading {}",
            max_bytes,
            path.display()
        );
    }
    Ok(buf)
}

/// Restore the exact prior raw bytes saved at `<config_path>.prev.bak` back into `config_path`
/// atomically (`0o600`), refusing symlinks and preserving any existing trust status.
pub fn restore_previous_config_bytes(config_path: &Path) -> Result<PathBuf> {
    crate::boot::model::validate_safe_host_target_path(config_path)?;
    if let Ok(meta) = std::fs::symlink_metadata(config_path) {
        if meta.file_type().is_symlink() {
            bail!(
                "refusing to restore config through symlink at {}",
                config_path.display()
            );
        }
        if !meta.file_type().is_file() {
            bail!(
                "refusing to overwrite non-regular destination at {}",
                config_path.display()
            );
        }
    }

    let bak_path = previous_config_backup_path(config_path);
    if std::fs::symlink_metadata(&bak_path).is_err() {
        bail!("no previous config backup found at {}", bak_path.display());
    }
    let prior_bytes = read_regular_file_bytes_nofollow(&bak_path, 1024 * 1024)?;
    let was_trusted_before_restore = crate::config::trust::is_config_trusted(config_path);

    if let Some(parent) = config_path.parent() {
        if !parent.as_os_str().is_empty() {
            std::fs::create_dir_all(parent)
                .with_context(|| format!("creating {}", parent.display()))?;
        }
    }
    crate::session::checkpoint::write_bytes_atomically(config_path, &prior_bytes, 0o600)
        .with_context(|| format!("restoring {}", config_path.display()))?;

    if was_trusted_before_restore && !crate::config::trust::is_config_trusted(config_path) {
        let _ = crate::config::trust::add_trusted_config(config_path);
    }
    Ok(config_path.to_path_buf())
}

/// Validate, optionally preserve existing unrelated settings (`[safety]`, `[ui]`, `[yolo]`, etc.),
/// atomically back up prior raw bytes to `<config_path>.prev.bak` (`0o600`), refuse symlinks,
/// write atomically (`0o600`), and touch workspace trust ONLY when `trust_confirmed` is `true`.
pub fn write_validated_config_atomically_with_trust(
    config_path: &Path,
    body: &str,
    preserve_existing_safety: bool,
    trust_confirmed: bool,
) -> Result<PathBuf> {
    crate::boot::model::validate_safe_host_target_path(config_path)?;
    let prior_bytes = match std::fs::symlink_metadata(config_path) {
        Ok(meta) => {
            if meta.file_type().is_symlink() {
                bail!(
                    "refusing to write config through symlink at {}",
                    config_path.display()
                );
            }
            if !meta.file_type().is_file() {
                bail!(
                    "refusing to overwrite non-regular file at {}",
                    config_path.display()
                );
            }
            Some(read_regular_file_bytes_nofollow(config_path, 1024 * 1024)?)
        }
        Err(e) if e.kind() == std::io::ErrorKind::NotFound => None,
        Err(e) => {
            return Err(e)
                .with_context(|| format!("inspecting existing config {}", config_path.display()));
        }
    };

    let final_body = if preserve_existing_safety {
        if let Some(ref raw) = prior_bytes {
            if let Ok(existing_str) = std::str::from_utf8(raw) {
                merge_config_preserving_unrelated_settings(existing_str, body)?
            } else {
                body.to_string()
            }
        } else {
            body.to_string()
        }
    } else {
        body.to_string()
    };

    crate::config::Config::validate_generated_toml(&final_body)?;
    if let Some(parent) = config_path.parent() {
        if !parent.as_os_str().is_empty() {
            std::fs::create_dir_all(parent)
                .with_context(|| format!("creating {}", parent.display()))?;
        }
    }

    if let Some(ref raw) = prior_bytes {
        let bak_path = previous_config_backup_path(config_path);
        crate::boot::model::validate_safe_host_target_path(&bak_path)?;
        if let Ok(bak_meta) = std::fs::symlink_metadata(&bak_path) {
            if bak_meta.file_type().is_symlink() || !bak_meta.file_type().is_file() {
                bail!(
                    "refusing to write backup through non-regular path at {}",
                    bak_path.display()
                );
            }
        }
        crate::session::checkpoint::write_bytes_atomically(&bak_path, raw, 0o600)
            .with_context(|| format!("saving prior config backup to {}", bak_path.display()))?;
    }

    crate::session::checkpoint::write_bytes_atomically(config_path, final_body.as_bytes(), 0o600)
        .with_context(|| format!("writing {}", config_path.display()))?;
    if trust_confirmed {
        let _ = crate::config::trust::add_trusted_config(config_path);
    }
    Ok(config_path.to_path_buf())
}

/// Validate, refuse symlinks, write atomically (`0o600`), and register trust
/// for a generated `selfware.toml` configuration body.
pub fn write_validated_config_atomically(config_path: &Path, body: &str) -> Result<PathBuf> {
    write_validated_config_atomically_with_trust(config_path, body, false, true)
}

/// Render, validate, and write the plan's config. Preserves all unrelated user
/// settings, backs up prior bytes to `<config_path>.prev.bak`, and preserves
/// existing workspace trust without silently auto-trusting unconfirmed configs.
pub fn emit_config(plan: &WizardPlan) -> Result<PathBuf> {
    let body = plan
        .card
        .render_config(plan.model_override.as_deref(), plan.context_override)?;
    let preserve_existing_trust = crate::config::trust::is_config_trusted(&plan.config_path);
    write_validated_config_atomically_with_trust(
        &plan.config_path,
        &body,
        true,
        preserve_existing_trust,
    )
}

/// Shared config search order helper re-exported from [`crate::config::Config::resolve_config_search_order`].
pub fn resolve_config_search_order(explicit_config: Option<&Path>, cwd: &Path) -> Vec<PathBuf> {
    crate::config::Config::resolve_config_search_order(explicit_config, cwd)
}

/// Shared config shadow inspector re-exported from [`crate::config::Config::inspect_config_shadowing`].
pub fn inspect_config_shadowing(
    written_path: &Path,
    explicit_config: Option<&Path>,
    cwd: &Path,
) -> crate::boot::state_machine::ConfigShadowReport {
    crate::config::Config::inspect_config_shadowing(written_path, explicit_config, cwd)
}

/// Structured multi-stage outcome of [`verify_coding_readiness_evidence`] (`P0.3`).
#[derive(Debug, Clone, PartialEq, Eq, serde::Serialize, serde::Deserialize)]
pub struct ReadinessVerificationOutcome {
    pub level: crate::boot::state_machine::ReadinessEvidenceLevel,
    pub served_model: Option<String>,
    pub context_length: Option<usize>,
    pub endpoint_verified: bool,
    pub tool_use_verified: bool,
    pub first_task_verified: bool,
    pub stub_rejected: bool,
    pub latency_ms: u64,
    pub detail: String,
    pub stage_notes: Vec<String>,
}

const ALLOWED_READONLY_PROBE_TOOLS: &[&str] = &["directory_tree", "file_read"];
const ALLOWED_SYNTHETIC_PROBE_SAMPLE_FILES: &[&str] =
    &["README.md", "./README.md", "src/lib.rs", "./src/lib.rs"];

struct PreparedProbeWorkspace {
    _temp_guard: tempfile::TempDir,
    root: PathBuf,
    sample_file: String,
}

fn prepare_readiness_probe_workspace(
    _workspace_dir: Option<&Path>,
) -> Result<PreparedProbeWorkspace> {
    // Security invariant (`P1-1`): ALWAYS run readiness probes inside a fresh,
    // isolated synthetic `TempDir` populated solely with deterministic non-secret
    // probe fixtures — NEVER against the caller's live checkout/workspace!
    let tmp = tempfile::tempdir().context("creating temporary readiness workspace")?;
    std::fs::write(
        tmp.path().join("README.md"),
        "# Selfware Readiness Probe\n\nSynthetic isolated workspace fixture (`readiness_probe_fixture_v1`) for verifying read-only tool calls.\n",
    )
    .context("writing temporary readiness README.md")?;
    std::fs::write(
        tmp.path().join("Cargo.toml"),
        "[package]\nname = \"selfware-readiness-probe\"\nversion = \"0.1.0\"\nedition = \"2021\"\n",
    )
    .context("writing temporary readiness Cargo.toml")?;
    let src_dir = tmp.path().join("src");
    std::fs::create_dir_all(&src_dir).context("creating temporary readiness src dir")?;
    std::fs::write(
        src_dir.join("lib.rs"),
        "pub fn readiness_probe_add(a: i32, b: i32) -> i32 {\n    a + b\n}\n",
    )
    .context("writing temporary readiness src/lib.rs")?;
    let root = std::fs::canonicalize(tmp.path()).unwrap_or_else(|_| tmp.path().to_path_buf());
    Ok(PreparedProbeWorkspace {
        _temp_guard: tmp,
        root,
        sample_file: "README.md".to_string(),
    })
}

fn validate_and_sanitize_probe_tool_args(
    tool_name: &str,
    args: &serde_json::Value,
) -> std::result::Result<serde_json::Value, String> {
    if !ALLOWED_READONLY_PROBE_TOOLS.contains(&tool_name) {
        return Err(format!(
            "Stage 2 rejected disallowed tool `{tool_name}` (only `directory_tree` and `file_read` are permitted)."
        ));
    }
    let Some(obj) = args.as_object() else {
        return Err(format!(
            "Stage 2 tool `{tool_name}` arguments must be a JSON object."
        ));
    };

    match tool_name {
        "file_read" => {
            for key in obj.keys() {
                if !matches!(
                    key.as_str(),
                    "path" | "offset" | "limit" | "start_line" | "end_line"
                ) {
                    return Err(format!(
                        "Stage 2 rejected unexpected `file_read` argument key `{key}`."
                    ));
                }
            }
            let Some(raw_path) = obj.get("path").and_then(|v| v.as_str()) else {
                return Err(
                    "Stage 2 `file_read` requires an explicit string `path` argument.".to_string(),
                );
            };
            if !ALLOWED_SYNTHETIC_PROBE_SAMPLE_FILES.contains(&raw_path) {
                return Err(format!(
                    "Stage 2 rejected `file_read` path `{raw_path}`: only synthetic probe fixtures (`README.md` or `src/lib.rs`) are allowed."
                ));
            }
            let canonical_rel = match raw_path {
                "README.md" | "./README.md" => "README.md",
                "src/lib.rs" | "./src/lib.rs" => "src/lib.rs",
                _ => unreachable!("checked against ALLOWED_SYNTHETIC_PROBE_SAMPLE_FILES"),
            };
            Ok(serde_json::json!({ "path": canonical_rel }))
        }
        "directory_tree" => {
            for key in obj.keys() {
                if !matches!(key.as_str(), "path" | "max_depth") {
                    return Err(format!(
                        "Stage 2 rejected unexpected `directory_tree` argument key `{key}`."
                    ));
                }
            }
            match obj.get("path") {
                None | Some(serde_json::Value::Null) => {}
                Some(serde_json::Value::String(s)) if matches!(s.as_str(), "." | "./") => {}
                Some(serde_json::Value::String(other)) => {
                    return Err(format!(
                        "Stage 2 rejected `directory_tree` path `{other}`: only `.` or `./` (or omitted `path`) is allowed."
                    ));
                }
                Some(_) => {
                    return Err(
                        "Stage 2 `directory_tree` `path` argument must be a string (`.` or `./`)."
                            .to_string(),
                    );
                }
            }
            let max_depth = obj
                .get("max_depth")
                .and_then(|v| v.as_u64())
                .unwrap_or(2)
                .clamp(1, 3);
            Ok(serde_json::json!({
                "path": ".",
                "max_depth": max_depth,
            }))
        }
        other => Err(format!(
            "Stage 2 rejected unsupported probe tool `{other}`."
        )),
    }
}

#[derive(Debug, Clone)]
enum ExtractedProbeToolCall {
    Native {
        id: String,
        tool_name: String,
        arguments: serde_json::Value,
        arguments_raw: String,
    },
    TextDialect {
        tool_name: String,
        arguments: serde_json::Value,
        raw_assistant_content: String,
    },
}

fn extract_readonly_workspace_tool_call(
    msg: &serde_json::Value,
) -> std::result::Result<ExtractedProbeToolCall, String> {
    if let Some(arr) = msg.get("tool_calls").and_then(|tc| tc.as_array()) {
        if !arr.is_empty() {
            for tc in arr {
                let name = tc
                    .get("function")
                    .and_then(|f| f.get("name"))
                    .and_then(|n| n.as_str())
                    .map(str::trim)
                    .unwrap_or("");
                if !ALLOWED_READONLY_PROBE_TOOLS.contains(&name) {
                    return Err(format!(
                        "Stage 2 rejected disallowed tool call `{name}` (only read-only workspace tools `directory_tree` and `file_read` are allowed)."
                    ));
                }
                let tc_args = match tc.get("function").and_then(|f| f.get("arguments")) {
                    Some(serde_json::Value::String(s)) => {
                        let trimmed = s.trim();
                        let raw = if trimmed.is_empty() { "{}" } else { trimmed };
                        serde_json::from_str::<serde_json::Value>(raw).map_err(|e| {
                            format!("Stage 2 tool `{name}` arguments were invalid JSON: {e}")
                        })?
                    }
                    Some(obj @ serde_json::Value::Object(_)) => obj.clone(),
                    None => serde_json::json!({}),
                    _ => {
                        return Err(format!(
                            "Stage 2 tool `{name}` arguments had non-object shape."
                        ));
                    }
                };
                validate_and_sanitize_probe_tool_args(name, &tc_args)?;
            }

            let tc = &arr[0];
            let tool_name = tc
                .get("function")
                .and_then(|f| f.get("name"))
                .and_then(|n| n.as_str())
                .map(str::trim)
                .unwrap_or("")
                .to_string();
            let args_val = tc.get("function").and_then(|f| f.get("arguments"));
            let (arguments, arguments_raw) = match args_val {
                Some(serde_json::Value::String(s)) => {
                    let trimmed = s.trim();
                    let raw = if trimmed.is_empty() { "{}" } else { trimmed };
                    let parsed: serde_json::Value = serde_json::from_str(raw).map_err(|e| {
                        format!("Stage 2 tool `{tool_name}` arguments were invalid JSON: {e}")
                    })?;
                    if !parsed.is_object() {
                        return Err(format!(
                            "Stage 2 tool `{tool_name}` arguments must be a JSON object."
                        ));
                    }
                    (parsed, raw.to_string())
                }
                Some(obj @ serde_json::Value::Object(_)) => (obj.clone(), obj.to_string()),
                None => (serde_json::json!({}), "{}".to_string()),
                _ => {
                    return Err(format!(
                        "Stage 2 tool `{tool_name}` arguments had non-object shape."
                    ));
                }
            };
            let id = tc
                .get("id")
                .and_then(|v| v.as_str())
                .filter(|s| !s.trim().is_empty())
                .unwrap_or("call_probe_1")
                .to_string();
            return Ok(ExtractedProbeToolCall::Native {
                id,
                tool_name,
                arguments,
                arguments_raw,
            });
        }
    }

    let content = msg.get("content").and_then(|c| c.as_str()).unwrap_or("");
    let stripped = strip_think_blocks(content);
    if stripped.is_empty() {
        return Err("Stage 2 tool probe did not emit a tool call.".to_string());
    }
    let parsed = crate::tool_parser::parse_tool_calls(&stripped);
    if !parsed.rejections.is_empty() || parsed.tool_calls.is_empty() {
        return Err(
            "Stage 2 tool probe did not emit a valid read-only workspace tool call.".to_string(),
        );
    }
    for call in &parsed.tool_calls {
        if !ALLOWED_READONLY_PROBE_TOOLS.contains(&call.tool_name.as_str()) {
            return Err(format!(
                "Stage 2 rejected disallowed text-dialect tool call `{}` (only `directory_tree` and `file_read` are allowed).",
                call.tool_name
            ));
        }
        validate_and_sanitize_probe_tool_args(&call.tool_name, &call.arguments)?;
    }
    let first = &parsed.tool_calls[0];
    if !first.arguments.is_object() {
        return Err(format!(
            "Stage 2 text-dialect tool `{}` arguments must be a JSON object.",
            first.tool_name
        ));
    }
    Ok(ExtractedProbeToolCall::TextDialect {
        tool_name: first.tool_name.clone(),
        arguments: first.arguments.clone(),
        raw_assistant_content: content.to_string(),
    })
}

fn collect_tree_node_names(node: &serde_json::Value, out: &mut Vec<String>) {
    if let Some(children) = node.get("children").and_then(|c| c.as_array()) {
        for child in children {
            if let Some(name) = child.get("name").and_then(|n| n.as_str()) {
                let trimmed = name.trim();
                if !trimmed.is_empty() && !out.iter().any(|m| m.eq_ignore_ascii_case(trimmed)) {
                    out.push(trimmed.to_string());
                }
            }
            collect_tree_node_names(child, out);
        }
    }
}

fn extract_discovered_workspace_markers(
    call_name: &str,
    call_args: &serde_json::Value,
    tool_output: &serde_json::Value,
) -> std::result::Result<Vec<String>, String> {
    let mut markers = Vec::new();
    match call_name {
        "directory_tree" => {
            if let Some(tree) = tool_output.get("tree") {
                collect_tree_node_names(tree, &mut markers);
            }
            if markers.is_empty() {
                return Err(
                    "Stage 2 `directory_tree` output contained zero readable workspace entries."
                        .to_string(),
                );
            }
        }
        "file_read" => {
            if let Some(req_path) = ["path", "file_path", "file", "filepath"]
                .into_iter()
                .find_map(|k| call_args.get(k).and_then(|v| v.as_str()))
            {
                let trimmed = req_path.trim();
                if !trimmed.is_empty() && trimmed != "." {
                    markers.push(trimmed.to_string());
                    if let Some(base) = Path::new(trimmed).file_name().and_then(|n| n.to_str()) {
                        if !base.is_empty() && !markers.iter().any(|m| m.eq_ignore_ascii_case(base))
                        {
                            markers.push(base.to_string());
                        }
                    }
                }
            }
            if let Some(content) = tool_output.get("content").and_then(|c| c.as_str()) {
                for tok in content
                    .split(|c: char| !(c.is_ascii_alphanumeric() || matches!(c, '_' | '-' | '.')))
                    .map(|t| t.trim_matches('.'))
                {
                    if tok.len() >= 4
                        && !markers.iter().any(|m| m.eq_ignore_ascii_case(tok))
                        && markers.len() < 32
                    {
                        markers.push(tok.to_string());
                    }
                }
            }
            if markers.is_empty() {
                return Err("Stage 2 `file_read` output yielded no groundable markers.".to_string());
            }
        }
        other => {
            return Err(format!("Unsupported readiness tool `{other}`."));
        }
    }

    let substantial: Vec<String> = markers
        .iter()
        .filter(|m| m.chars().count() >= 3)
        .cloned()
        .collect();
    if substantial.is_empty() {
        Ok(markers)
    } else {
        Ok(substantial)
    }
}

fn format_bounded_tool_output_json(tool_output: &serde_json::Value) -> String {
    const MAX_STAGE3_TOOL_JSON_BYTES: usize = 6_000;
    let raw = serde_json::to_string(tool_output).unwrap_or_else(|_| "{}".to_string());
    if raw.len() <= MAX_STAGE3_TOOL_JSON_BYTES {
        return raw;
    }
    if let Some(tree) = tool_output.get("tree") {
        let top_children: Vec<serde_json::Value> = tree
            .get("children")
            .and_then(|c| c.as_array())
            .map(|arr| {
                arr.iter()
                    .take(24)
                    .map(|child| {
                        serde_json::json!({
                            "name": child.get("name").cloned().unwrap_or(serde_json::Value::Null),
                            "type": child.get("type").or_else(|| child.get("type_")).cloned().unwrap_or(serde_json::Value::Null),
                        })
                    })
                    .collect()
            })
            .unwrap_or_default();
        return serde_json::json!({
            "root": tool_output.get("root").cloned().unwrap_or(serde_json::Value::Null),
            "total": tool_output.get("total").cloned().unwrap_or(serde_json::Value::Null),
            "truncated": true,
            "tree": {
                "name": tree.get("name").cloned().unwrap_or(serde_json::Value::Null),
                "type": "directory",
                "children": top_children,
            }
        })
        .to_string();
    }
    if let Some(content) = tool_output.get("content").and_then(|c| c.as_str()) {
        let excerpt: String = content.chars().take(3_500).collect();
        return serde_json::json!({
            "content": excerpt,
            "total_lines": tool_output.get("total_lines").cloned().unwrap_or(serde_json::Value::Null),
            "truncated": true,
        })
        .to_string();
    }
    raw.chars().take(MAX_STAGE3_TOOL_JSON_BYTES).collect()
}

fn strip_think_blocks(raw: &str) -> String {
    let mut rest = raw;
    let mut out = String::new();
    while let Some(start) = rest.find("<think>") {
        out.push_str(&rest[..start]);
        let after_open = &rest[start + "<think>".len()..];
        if let Some(end) = after_open.find("</think>") {
            rest = &after_open[end + "</think>".len()..];
        } else {
            return out.trim().to_string();
        }
    }
    out.push_str(rest);
    out.trim().to_string()
}

fn payload_has_stub_harness_metadata(v: &serde_json::Value) -> bool {
    if crate::boot::model::is_stub_json_value(v)
        || v.get("stub").and_then(|b| b.as_bool()) == Some(true)
        || v.get("engine")
            .and_then(|s| s.as_str())
            .is_some_and(|e| e.to_ascii_lowercase().contains("stub"))
    {
        return true;
    }
    if v.get("data").and_then(|d| d.as_array()).is_some_and(|arr| {
        arr.iter().any(|item| {
            item.get("stub").and_then(|b| b.as_bool()) == Some(true)
                || item
                    .get("owned_by")
                    .and_then(|s| s.as_str())
                    .is_some_and(|o| o.to_ascii_lowercase().contains("stub"))
        })
    }) {
        return true;
    }
    v.get("choices")
        .and_then(|c| c.as_array())
        .is_some_and(|arr| {
            arr.iter().any(|choice| {
                choice
                    .get("message")
                    .and_then(|m| m.get("content"))
                    .and_then(|c| c.as_str())
                    .is_some_and(|s| s.contains("EngineKind::StubHarness"))
            })
        })
}

pub(crate) async fn verify_tool_and_first_task_stages_in_workspace_with_client(
    client: &reqwest::Client,
    base_url: &str,
    served_model: &str,
    api_key: Option<&str>,
    workspace_dir: Option<&Path>,
    stage_notes: &mut Vec<String>,
) -> std::result::Result<(bool, bool), bool> {
    if let Err(off_err) =
        crate::boot::offline_fallback::ensure_endpoint_allowed_in_offline_mode(base_url)
    {
        stage_notes.push(off_err.to_string());
        return Ok((false, false));
    }
    let prepared_ws = match prepare_readiness_probe_workspace(workspace_dir) {
        Ok(ws) => ws,
        Err(e) => {
            stage_notes.push(format!("Stage 2 failed to prepare probe workspace: {e}"));
            return Ok((false, false));
        }
    };

    let mut reg = crate::tools::ToolRegistry::new();
    let probe_safety = crate::config::SafetyConfig::default();
    reg.register_critical(crate::tools::DirectoryTree::with_safety_config(
        probe_safety.clone(),
    ));
    reg.register_critical(crate::tools::FileRead::with_safety_config(probe_safety));

    let mut tool_defs = Vec::with_capacity(ALLOWED_READONLY_PROBE_TOOLS.len());
    for &tool_name in ALLOWED_READONLY_PROBE_TOOLS {
        let Some(tool) = reg.get(tool_name) else {
            stage_notes.push(format!(
                "Stage 2 required read-only tool `{tool_name}` missing from ToolRegistry."
            ));
            return Ok((false, false));
        };
        let meta = tool.metadata();
        if !meta.read_only || meta.network_access || meta.destructive {
            stage_notes.push(format!(
                "Stage 2 refused `{tool_name}`: metadata is not local read-only (read_only={}, network_access={}, destructive={}).",
                meta.read_only, meta.network_access, meta.destructive
            ));
            return Ok((false, false));
        }
        tool_defs.push(serde_json::json!({
            "type": "function",
            "function": {
                "name": tool.name(),
                "description": tool.description(),
                "parameters": tool.schema()
            }
        }));
    }
    let tools_schema = serde_json::Value::Array(tool_defs);

    let chat_url = format!("{}/chat/completions", base_url.trim_end_matches('/'));
    let auth_header = api_key
        .map(str::trim)
        .filter(|k| !k.is_empty())
        .map(|k| format!("Bearer {k}"));

    let sample_file = &prepared_ws.sample_file;
    let sys_prompt = format!(
        "You are a coding readiness verifier. Inspect the read-only workspace by calling `directory_tree` with `{{\"path\":\".\",\"max_depth\":2}}` (or `file_read` with `{{\"path\":\"{sample_file}\"}}`). If native tool calls are unavailable, emit `<start_function_call>call:directory_tree{{path:<escape>.<escape>,max_depth:2}}<end_function_call>` or `<tool_call>{{\"name\":\"directory_tree\",\"arguments\":{{\"path\":\".\",\"max_depth\":2}}}}</tool_call>`."
    );
    let user_prompt =
        "Call `directory_tree` with `{\"path\":\".\",\"max_depth\":2}` now to inspect the workspace files.";

    let with_tools_body = serde_json::json!({
        "model": served_model,
        "messages": [
            {"role": "system", "content": sys_prompt},
            {"role": "user", "content": user_prompt}
        ],
        "tools": tools_schema,
        "tool_choice": "auto",
        "max_tokens": 160,
        "temperature": 0.0,
        "stream": false
    });

    let send_chat = |body: serde_json::Value| {
        let mut req = client.post(&chat_url).json(&body);
        if let Some(ref bearer) = auth_header {
            req = req.header(reqwest::header::AUTHORIZATION, bearer);
        }
        req
    };

    let mut stage2_payload: Option<serde_json::Value> = None;
    match send_chat(with_tools_body).send().await {
        Ok(resp) => {
            let status = resp.status();
            if let Ok(json_val) = resp.json::<serde_json::Value>().await {
                if payload_has_stub_harness_metadata(&json_val) {
                    stage_notes
                        .push("Stage 2 rejected non-neural StubHarness payload.".to_string());
                    return Err(true);
                }
                if status.is_success() {
                    stage2_payload = Some(json_val);
                } else if status == reqwest::StatusCode::BAD_REQUEST {
                    let fallback_body = serde_json::json!({
                        "model": served_model,
                        "messages": [
                            {"role": "system", "content": sys_prompt},
                            {"role": "user", "content": user_prompt}
                        ],
                        "max_tokens": 160,
                        "temperature": 0.0,
                        "stream": false
                    });
                    if let Ok(fb_resp) = send_chat(fallback_body).send().await {
                        let fb_status = fb_resp.status();
                        if let Ok(fb_json) = fb_resp.json::<serde_json::Value>().await {
                            if payload_has_stub_harness_metadata(&fb_json) {
                                stage_notes.push(
                                    "Stage 2 fallback rejected non-neural StubHarness payload."
                                        .to_string(),
                                );
                                return Err(true);
                            }
                            if fb_status.is_success() {
                                stage2_payload = Some(fb_json);
                            } else {
                                stage_notes.push(format!(
                                    "Stage 2 tool probe failed with HTTP {fb_status}."
                                ));
                            }
                        }
                    }
                } else {
                    stage_notes.push(format!("Stage 2 tool probe failed with HTTP {status}."));
                }
            }
        }
        Err(e) => {
            let safe_err = crate::llm_doctor::redact_reqwest_error(&e, &[&chat_url, base_url]);
            stage_notes.push(format!("Stage 2 tool probe transport error: {safe_err}"));
            return Ok((false, false));
        }
    }

    let Some(s2_json) = stage2_payload else {
        return Ok((false, false));
    };
    let Some(s2_msg) = s2_json
        .get("choices")
        .and_then(|c| c.as_array())
        .and_then(|a| a.first())
        .and_then(|c0| c0.get("message"))
    else {
        stage_notes.push("Stage 2 tool probe returned no assistant message.".to_string());
        return Ok((false, false));
    };

    let extracted_call = match extract_readonly_workspace_tool_call(s2_msg) {
        Ok(call) => call,
        Err(reason) => {
            stage_notes.push(reason);
            return Ok((false, false));
        }
    };

    let (call_name, call_args) = match &extracted_call {
        ExtractedProbeToolCall::Native {
            tool_name,
            arguments,
            ..
        } => (tool_name.clone(), arguments.clone()),
        ExtractedProbeToolCall::TextDialect {
            tool_name,
            arguments,
            ..
        } => (tool_name.clone(), arguments.clone()),
    };

    let sanitized_args = match validate_and_sanitize_probe_tool_args(&call_name, &call_args) {
        Ok(args) => args,
        Err(reason) => {
            stage_notes.push(reason);
            return Ok((false, false));
        }
    };

    let Some(target_tool) = reg.get(&call_name) else {
        stage_notes.push(format!(
            "Stage 2 tool `{call_name}` is not in ToolRegistry."
        ));
        return Ok((false, false));
    };
    let target_meta = target_tool.metadata();
    if !target_meta.read_only || target_meta.network_access || target_meta.destructive {
        stage_notes.push(format!(
            "Stage 2 rejected `{call_name}`: tool is not local read-only."
        ));
        return Ok((false, false));
    }

    let ws_root = crate::tools::workspace_root::WorkspaceRoot::fixed(prepared_ws.root.clone());
    let tool_output = match crate::tools::workspace_root::scope(
        ws_root,
        reg.execute_any(&call_name, sanitized_args.clone()),
    )
    .await
    {
        Ok(val) => val,
        Err(exec_err) => {
            stage_notes.push(format!(
                "Stage 2 real ToolRegistry execution of `{call_name}` failed: {exec_err}"
            ));
            return Ok((false, false));
        }
    };

    let discovered_markers =
        match extract_discovered_workspace_markers(&call_name, &sanitized_args, &tool_output) {
            Ok(markers) => markers,
            Err(reason) => {
                stage_notes.push(reason);
                return Ok((false, false));
            }
        };

    stage_notes.push(format!(
        "Stage 2 real ToolRegistry `{call_name}` execution verified in `{}`.",
        prepared_ws.root.display()
    ));

    // Stage 3: feed back the redacted JSON result returned by ToolRegistry::execute_any
    // and verify a grounded summary referencing at least one real discovered entry.
    let raw_tool_result_json = format_bounded_tool_output_json(&tool_output);
    let real_tool_result_json = crate::safety::redact::redact_for_model(
        &raw_tool_result_json,
        crate::safety::redact::RedactionContext::Generic,
    )
    .content;
    let task_sys_prompt = "Summarize the workspace tool result concisely in plain text, naming at least one real file or directory entry discovered in the tool output, without calling any more tools.";

    let stage3_messages = match extracted_call {
        ExtractedProbeToolCall::Native {
            id,
            tool_name,
            arguments_raw,
            ..
        } => serde_json::json!([
            {"role": "system", "content": task_sys_prompt},
            {"role": "user", "content": user_prompt},
            {
                "role": "assistant",
                "content": null,
                "tool_calls": [{
                    "id": id,
                    "type": "function",
                    "function": {
                        "name": tool_name,
                        "arguments": arguments_raw
                    }
                }]
            },
            {
                "role": "tool",
                "tool_call_id": id,
                "content": real_tool_result_json
            }
        ]),
        ExtractedProbeToolCall::TextDialect {
            tool_name,
            raw_assistant_content,
            ..
        } => serde_json::json!([
            {"role": "system", "content": task_sys_prompt},
            {"role": "user", "content": user_prompt},
            {"role": "assistant", "content": raw_assistant_content},
            {
                "role": "user",
                "content": format!(
                    "<tool_result name=\"{tool_name}\">{real_tool_result_json}</tool_result>\nSummarize the workspace output concisely in plain text, naming at least one real file or directory entry from the result, without calling more tools."
                )
            }
        ]),
    };

    let stage3_body = serde_json::json!({
        "model": served_model,
        "messages": stage3_messages,
        "max_tokens": 192,
        "temperature": 0.0,
        "stream": false
    });

    let Ok(s3_resp) = send_chat(stage3_body).send().await else {
        stage_notes
            .push("Stage 3 read-only task round-trip failed to receive response.".to_string());
        return Ok((true, false));
    };
    let s3_status = s3_resp.status();
    let Ok(s3_json) = s3_resp.json::<serde_json::Value>().await else {
        stage_notes.push(format!(
            "Stage 3 read-only task returned non-JSON payload (HTTP {s3_status})."
        ));
        return Ok((true, false));
    };
    if payload_has_stub_harness_metadata(&s3_json) {
        stage_notes.push("Stage 3 rejected non-neural StubHarness payload.".to_string());
        return Err(true);
    }
    if !s3_status.is_success() {
        stage_notes.push(format!(
            "Stage 3 read-only task round-trip failed with HTTP {s3_status}."
        ));
        return Ok((true, false));
    }

    let raw_reply = s3_json
        .get("choices")
        .and_then(|c| c.as_array())
        .and_then(|a| a.first())
        .and_then(|c0| c0.get("message"))
        .and_then(|m| m.get("content"))
        .and_then(|c| c.as_str())
        .unwrap_or("");
    let cleaned_reply = strip_think_blocks(raw_reply);
    let lower_reply = cleaned_reply.to_ascii_lowercase();
    let has_unresolved_tool_loop = cleaned_reply.contains("<start_function_call>")
        || !crate::tool_parser::parse_tool_calls(&cleaned_reply)
            .tool_calls
            .is_empty()
        || s3_json
            .get("choices")
            .and_then(|c| c.as_array())
            .and_then(|a| a.first())
            .and_then(|c0| c0.get("message"))
            .and_then(|m| m.get("tool_calls"))
            .and_then(|tc| tc.as_array())
            .is_some_and(|arr| !arr.is_empty());

    let grounded = !cleaned_reply.is_empty()
        && !has_unresolved_tool_loop
        && discovered_markers
            .iter()
            .any(|marker| lower_reply.contains(&marker.to_ascii_lowercase()));

    if grounded {
        stage_notes.push(
            "Stage 3 real read-only ToolRegistry workspace summary verified with grounded output."
                .to_string(),
        );
        Ok((true, true))
    } else {
        stage_notes.push(
            "Stage 3 response did not produce a grounded non-empty summary referencing a real workspace entry."
                .to_string(),
        );
        Ok((true, false))
    }
}

/// Execute the 5-stage live coding-readiness evidence probe (`P0.1` / `P0.3`, `AGENTS.md` Rule 3):
/// 1. `/models` + basic completion -> [`crate::boot::state_machine::ReadinessEvidenceLevel::EndpointVerified`]
/// 2. Live read-only `ToolRegistry` call (`directory_tree` / `file_read`) -> [`crate::boot::state_machine::ReadinessEvidenceLevel::ToolUseVerified`]
/// 3. Grounded read-only workspace task summary -> [`crate::boot::state_machine::ReadinessEvidenceLevel::FirstTaskVerified`]
///
/// Rejects `StubHarness` metadata at every stage.
pub async fn verify_coding_readiness_evidence(
    endpoint_v1: &str,
    model_id: &str,
    api_key: Option<&str>,
    timeout: std::time::Duration,
) -> ReadinessVerificationOutcome {
    verify_coding_readiness_evidence_in_workspace(endpoint_v1, model_id, api_key, None, timeout)
        .await
}

/// Workspace-scoped 5-stage coding-readiness verifier dispatching Stage 2/3
/// through a real [`crate::tools::ToolRegistry`] (`directory_tree` / `file_read`)
/// inside [`crate::tools::workspace_root::scope`] (`P0.1`).
pub async fn verify_coding_readiness_evidence_in_workspace(
    endpoint_v1: &str,
    model_id: &str,
    api_key: Option<&str>,
    workspace_dir: Option<&Path>,
    timeout: std::time::Duration,
) -> ReadinessVerificationOutcome {
    verify_coding_readiness_evidence_in_workspace_with_offline(
        endpoint_v1,
        model_id,
        api_key,
        workspace_dir,
        timeout,
        false,
    )
    .await
}

/// Offline-policy-aware variant of [`verify_coding_readiness_evidence_in_workspace`]
/// refusing non-loopback probes fail-closed BEFORE building HTTP clients or sending
/// `/models` or `/chat/completions` probes whenever `config_offline` or
/// [`crate::boot::offline_fallback::is_process_offline_mode`] is active (`§2.1`).
pub async fn verify_coding_readiness_evidence_in_workspace_with_offline(
    endpoint_v1: &str,
    model_id: &str,
    api_key: Option<&str>,
    workspace_dir: Option<&Path>,
    timeout: std::time::Duration,
    config_offline: bool,
) -> ReadinessVerificationOutcome {
    use crate::boot::state_machine::ReadinessEvidenceLevel;

    let started = std::time::Instant::now();
    let trimmed = endpoint_v1.trim();
    let mut stage_notes = Vec::new();

    if trimmed.is_empty() || model_id.trim().is_empty() {
        return ReadinessVerificationOutcome {
            level: ReadinessEvidenceLevel::Unconfigured,
            served_model: None,
            context_length: None,
            endpoint_verified: false,
            tool_use_verified: false,
            first_task_verified: false,
            stub_rejected: false,
            latency_ms: 0,
            detail: "endpoint or model_id is empty".to_string(),
            stage_notes,
        };
    }

    if let Err(off_err) = crate::boot::offline_fallback::ensure_endpoint_allowed_for_offline_state(
        trimmed,
        config_offline,
    ) {
        let detail = off_err.to_string();
        return ReadinessVerificationOutcome {
            level: ReadinessEvidenceLevel::Unconfigured,
            served_model: None,
            context_length: None,
            endpoint_verified: false,
            tool_use_verified: false,
            first_task_verified: false,
            stub_rejected: false,
            latency_ms: 0,
            detail: detail.clone(),
            stage_notes: vec![detail],
        };
    }

    if crate::boot::model::is_boot_server_endpoint(trimmed)
        && crate::boot::model::active_boot_server_kind()
            == Some(crate::engine::EngineKind::StubHarness)
    {
        return ReadinessVerificationOutcome {
            level: ReadinessEvidenceLevel::ConfigWrittenUnverified,
            served_model: None,
            context_length: None,
            endpoint_verified: false,
            tool_use_verified: false,
            first_task_verified: false,
            stub_rejected: true,
            latency_ms: started.elapsed().as_millis() as u64,
            detail: "active boot server listener is non-neural StubHarness".to_string(),
            stage_notes: vec!["Rejected EngineKind::StubHarness before live probes.".to_string()],
        };
    }

    if crate::config::endpoint_has_userinfo(trimmed) {
        return ReadinessVerificationOutcome {
            level: ReadinessEvidenceLevel::ConfigWrittenUnverified,
            served_model: None,
            context_length: None,
            endpoint_verified: false,
            tool_use_verified: false,
            first_task_verified: false,
            stub_rejected: false,
            latency_ms: 0,
            detail: "refusing endpoint URL with embedded userinfo credentials".to_string(),
            stage_notes,
        };
    }

    let Ok(mut parsed) = url::Url::parse(trimmed) else {
        return ReadinessVerificationOutcome {
            level: ReadinessEvidenceLevel::ConfigWrittenUnverified,
            served_model: None,
            context_length: None,
            endpoint_verified: false,
            tool_use_verified: false,
            first_task_verified: false,
            stub_rejected: false,
            latency_ms: 0,
            detail: "malformed endpoint URL".to_string(),
            stage_notes,
        };
    };
    if !matches!(parsed.scheme(), "http" | "https") || parsed.host_str().is_none() {
        return ReadinessVerificationOutcome {
            level: ReadinessEvidenceLevel::ConfigWrittenUnverified,
            served_model: None,
            context_length: None,
            endpoint_verified: false,
            tool_use_verified: false,
            first_task_verified: false,
            stub_rejected: false,
            latency_ms: 0,
            detail: "unsupported endpoint URL scheme".to_string(),
            stage_notes,
        };
    }
    let has_key = api_key.is_some_and(|k| !k.trim().is_empty());
    if has_key
        && crate::config::is_insecure_remote_endpoint(trimmed)
        && !crate::config::plaintext_remote_allowed()
    {
        return ReadinessVerificationOutcome {
            level: ReadinessEvidenceLevel::ConfigWrittenUnverified,
            served_model: None,
            context_length: None,
            endpoint_verified: false,
            tool_use_verified: false,
            first_task_verified: false,
            stub_rejected: false,
            latency_ms: 0,
            detail: "refusing to send API key over plaintext HTTP to remote endpoint".to_string(),
            stage_notes,
        };
    }

    parsed.set_query(None);
    parsed.set_fragment(None);
    let base_path = parsed.path().trim_end_matches('/').to_string();
    parsed.set_path(&base_path);
    let clean_base = parsed.to_string().trim_end_matches('/').to_string();

    let mut builder = reqwest::Client::builder()
        .redirect(reqwest::redirect::Policy::none())
        .timeout(timeout);
    if parsed.scheme() == "https" {
        builder = builder.https_only(true);
    }
    if crate::config::is_local_endpoint(&clean_base) {
        builder = builder.no_proxy();
    }
    let Ok(client) = builder.build() else {
        return ReadinessVerificationOutcome {
            level: ReadinessEvidenceLevel::ConfigWrittenUnverified,
            served_model: None,
            context_length: None,
            endpoint_verified: false,
            tool_use_verified: false,
            first_task_verified: false,
            stub_rejected: false,
            latency_ms: started.elapsed().as_millis() as u64,
            detail: "failed to construct HTTP client".to_string(),
            stage_notes,
        };
    };

    let auth_header = api_key
        .map(str::trim)
        .filter(|k| !k.is_empty())
        .map(|k| format!("Bearer {k}"));

    // Stage 1a: GET /models
    let models_url = format!("{clean_base}/models");
    let mut models_req = client.get(&models_url);
    if let Some(ref bearer) = auth_header {
        models_req = models_req.header(reqwest::header::AUTHORIZATION, bearer);
    }
    let models_resp = match models_req.send().await {
        Ok(r) => r,
        Err(e) => {
            let safe_url = crate::llm_doctor::redact_url_for_display(&models_url);
            let safe_err = crate::llm_doctor::redact_reqwest_error(&e, &[&models_url, &clean_base]);
            return ReadinessVerificationOutcome {
                level: ReadinessEvidenceLevel::ConfigWrittenUnverified,
                served_model: None,
                context_length: None,
                endpoint_verified: false,
                tool_use_verified: false,
                first_task_verified: false,
                stub_rejected: false,
                latency_ms: started.elapsed().as_millis() as u64,
                detail: format!("GET {safe_url} failed: {safe_err}"),
                stage_notes,
            };
        }
    };
    let models_status = models_resp.status();
    let Ok(models_json) = models_resp.json::<serde_json::Value>().await else {
        return ReadinessVerificationOutcome {
            level: ReadinessEvidenceLevel::ConfigWrittenUnverified,
            served_model: None,
            context_length: None,
            endpoint_verified: false,
            tool_use_verified: false,
            first_task_verified: false,
            stub_rejected: false,
            latency_ms: started.elapsed().as_millis() as u64,
            detail: format!("invalid JSON from {models_url} (HTTP {models_status})"),
            stage_notes,
        };
    };
    if payload_has_stub_harness_metadata(&models_json) {
        return ReadinessVerificationOutcome {
            level: ReadinessEvidenceLevel::ConfigWrittenUnverified,
            served_model: None,
            context_length: None,
            endpoint_verified: false,
            tool_use_verified: false,
            first_task_verified: false,
            stub_rejected: true,
            latency_ms: started.elapsed().as_millis() as u64,
            detail: "rejected StubHarness payload on /models".to_string(),
            stage_notes: vec!["Stage 1 /models rejected StubHarness metadata.".to_string()],
        };
    }
    if !models_status.is_success() {
        return ReadinessVerificationOutcome {
            level: ReadinessEvidenceLevel::ConfigWrittenUnverified,
            served_model: None,
            context_length: None,
            endpoint_verified: false,
            tool_use_verified: false,
            first_task_verified: false,
            stub_rejected: false,
            latency_ms: started.elapsed().as_millis() as u64,
            detail: format!("HTTP {models_status} from {models_url}"),
            stage_notes,
        };
    }

    let Some(models_arr) = models_json.get("data").and_then(|d| d.as_array()) else {
        return ReadinessVerificationOutcome {
            level: ReadinessEvidenceLevel::ConfigWrittenUnverified,
            served_model: None,
            context_length: None,
            endpoint_verified: false,
            tool_use_verified: false,
            first_task_verified: false,
            stub_rejected: false,
            latency_ms: started.elapsed().as_millis() as u64,
            detail: "/models response missing `data` array".to_string(),
            stage_notes,
        };
    };

    let matched_entry = models_arr.iter().find_map(|entry| {
        let id = entry.get("id").and_then(|v| v.as_str())?.trim();
        if id.is_empty() {
            return None;
        }
        if id.eq_ignore_ascii_case(model_id.trim())
            || crate::boot::endpoint_scout::boot_model_ids_agree(id, model_id.trim())
        {
            let ctx = entry
                .get("max_model_len")
                .or_else(|| entry.get("context_length"))
                .or_else(|| entry.get("meta").and_then(|m| m.get("n_ctx")))
                .and_then(|v| v.as_u64())
                .and_then(|v| usize::try_from(v).ok())
                .filter(|&v| v > 0);
            Some((id.to_string(), ctx))
        } else {
            None
        }
    });

    let Some((served_model, detected_ctx)) = matched_entry else {
        return ReadinessVerificationOutcome {
            level: ReadinessEvidenceLevel::ConfigWrittenUnverified,
            served_model: None,
            context_length: None,
            endpoint_verified: false,
            tool_use_verified: false,
            first_task_verified: false,
            stub_rejected: false,
            latency_ms: started.elapsed().as_millis() as u64,
            detail: format!("model `{model_id}` not listed in {models_url}"),
            stage_notes,
        };
    };

    // Stage 1b: basic chat completion
    let chat_url = format!("{clean_base}/chat/completions");
    let cmpl_body = serde_json::json!({
        "model": served_model,
        "messages": [{"role": "user", "content": "Reply with OK"}],
        "max_tokens": 16,
        "temperature": 0.0,
        "stream": false
    });
    let mut cmpl_req = client.post(&chat_url).json(&cmpl_body);
    if let Some(ref bearer) = auth_header {
        cmpl_req = cmpl_req.header(reqwest::header::AUTHORIZATION, bearer);
    }
    let cmpl_resp = match cmpl_req.send().await {
        Ok(r) => r,
        Err(e) => {
            let safe_url = crate::llm_doctor::redact_url_for_display(&chat_url);
            let safe_err = crate::llm_doctor::redact_reqwest_error(&e, &[&chat_url, &clean_base]);
            return ReadinessVerificationOutcome {
                level: ReadinessEvidenceLevel::ConfigWrittenUnverified,
                served_model: Some(served_model),
                context_length: detected_ctx,
                endpoint_verified: false,
                tool_use_verified: false,
                first_task_verified: false,
                stub_rejected: false,
                latency_ms: started.elapsed().as_millis() as u64,
                detail: format!("POST {safe_url} failed: {safe_err}"),
                stage_notes,
            };
        }
    };
    let cmpl_status = cmpl_resp.status();
    let Ok(cmpl_json) = cmpl_resp.json::<serde_json::Value>().await else {
        return ReadinessVerificationOutcome {
            level: ReadinessEvidenceLevel::ConfigWrittenUnverified,
            served_model: Some(served_model),
            context_length: detected_ctx,
            endpoint_verified: false,
            tool_use_verified: false,
            first_task_verified: false,
            stub_rejected: false,
            latency_ms: started.elapsed().as_millis() as u64,
            detail: format!("invalid JSON from {chat_url} (HTTP {cmpl_status})"),
            stage_notes,
        };
    };
    if payload_has_stub_harness_metadata(&cmpl_json) {
        return ReadinessVerificationOutcome {
            level: ReadinessEvidenceLevel::ConfigWrittenUnverified,
            served_model: Some(served_model),
            context_length: detected_ctx,
            endpoint_verified: false,
            tool_use_verified: false,
            first_task_verified: false,
            stub_rejected: true,
            latency_ms: started.elapsed().as_millis() as u64,
            detail: "rejected StubHarness payload on basic completion".to_string(),
            stage_notes: vec!["Stage 1 completion rejected StubHarness metadata.".to_string()],
        };
    }
    if !cmpl_status.is_success() {
        return ReadinessVerificationOutcome {
            level: ReadinessEvidenceLevel::ConfigWrittenUnverified,
            served_model: Some(served_model),
            context_length: detected_ctx,
            endpoint_verified: false,
            tool_use_verified: false,
            first_task_verified: false,
            stub_rejected: false,
            latency_ms: started.elapsed().as_millis() as u64,
            detail: format!("HTTP {cmpl_status} from {chat_url}"),
            stage_notes,
        };
    }

    let resp_model_ok = cmpl_json
        .get("model")
        .and_then(|m| m.as_str())
        .map(str::trim)
        .filter(|m| !m.is_empty())
        .is_some_and(|rm| {
            rm.eq_ignore_ascii_case(&served_model)
                || rm.eq_ignore_ascii_case(model_id.trim())
                || crate::boot::endpoint_scout::boot_model_ids_agree(rm, &served_model)
        });
    if !resp_model_ok {
        return ReadinessVerificationOutcome {
            level: ReadinessEvidenceLevel::ConfigWrittenUnverified,
            served_model: Some(served_model),
            context_length: detected_ctx,
            endpoint_verified: false,
            tool_use_verified: false,
            first_task_verified: false,
            stub_rejected: false,
            latency_ms: started.elapsed().as_millis() as u64,
            detail: "completion response missing agreeing `model` field".to_string(),
            stage_notes,
        };
    }

    let cmpl_msg = cmpl_json
        .get("choices")
        .and_then(|c| c.as_array())
        .and_then(|a| a.first())
        .and_then(|c0| c0.get("message"));
    let non_empty_basic = cmpl_msg.is_some_and(|m| {
        let text_ok = m
            .get("content")
            .and_then(|c| c.as_str())
            .is_some_and(|s| !s.trim().is_empty());
        let tc_ok = m
            .get("tool_calls")
            .and_then(|tc| tc.as_array())
            .is_some_and(|a| !a.is_empty());
        text_ok || tc_ok
    });
    if !non_empty_basic {
        return ReadinessVerificationOutcome {
            level: ReadinessEvidenceLevel::ConfigWrittenUnverified,
            served_model: Some(served_model),
            context_length: detected_ctx,
            endpoint_verified: false,
            tool_use_verified: false,
            first_task_verified: false,
            stub_rejected: false,
            latency_ms: started.elapsed().as_millis() as u64,
            detail: "basic completion returned empty content".to_string(),
            stage_notes,
        };
    }
    stage_notes.push(format!(
        "Stage 1 `/models` + completion verified for `{served_model}`."
    ));

    // Stages 2 & 3: real ToolRegistry tool invocation + grounded read-only workspace task summary
    match verify_tool_and_first_task_stages_in_workspace_with_client(
        &client,
        &clean_base,
        &served_model,
        api_key,
        workspace_dir,
        &mut stage_notes,
    )
    .await
    {
        Err(true) => ReadinessVerificationOutcome {
            level: ReadinessEvidenceLevel::ConfigWrittenUnverified,
            served_model: Some(served_model),
            context_length: detected_ctx,
            endpoint_verified: false,
            tool_use_verified: false,
            first_task_verified: false,
            stub_rejected: true,
            latency_ms: started.elapsed().as_millis() as u64,
            detail: "rejected StubHarness payload during tool/task verification".to_string(),
            stage_notes,
        },
        Err(false) | Ok((false, _)) => ReadinessVerificationOutcome {
            level: ReadinessEvidenceLevel::EndpointVerified,
            served_model: Some(served_model),
            context_length: detected_ctx,
            endpoint_verified: true,
            tool_use_verified: false,
            first_task_verified: false,
            stub_rejected: false,
            latency_ms: started.elapsed().as_millis() as u64,
            detail: "endpoint verified; tool-use round-trip did not emit a valid tool call"
                .to_string(),
            stage_notes,
        },
        Ok((true, false)) => ReadinessVerificationOutcome {
            level: ReadinessEvidenceLevel::ToolUseVerified,
            served_model: Some(served_model),
            context_length: detected_ctx,
            endpoint_verified: true,
            tool_use_verified: true,
            first_task_verified: false,
            stub_rejected: false,
            latency_ms: started.elapsed().as_millis() as u64,
            detail: "endpoint + tool call verified; read-only first-task summary not grounded"
                .to_string(),
            stage_notes,
        },
        Ok((true, true)) => ReadinessVerificationOutcome {
            level: ReadinessEvidenceLevel::FirstTaskVerified,
            served_model: Some(served_model),
            context_length: detected_ctx,
            endpoint_verified: true,
            tool_use_verified: true,
            first_task_verified: true,
            stub_rejected: false,
            latency_ms: started.elapsed().as_millis() as u64,
            detail: "endpoint, tool call, and read-only first-task summary all verified"
                .to_string(),
            stage_notes,
        },
    }
}

/// Structured outcome of one doctor round against the emitted config.
pub struct DoctorOutcome {
    pub ok: bool,
    /// "name: detail" lines for every FAIL-level check.
    pub failing_checks: Vec<String>,
}

/// Run the doctor against the emitted config and loop on failure: show the
/// failing checks plus the card's troubleshooting hint, then offer retry /
/// edit model settings / quit. `doctor` is injected so tests never touch the
/// network; it receives the config path.
///
/// Returns `Ok(true)` when the config verifies.
pub async fn verify_loop<F, Fut>(
    io: &mut dyn BootIo,
    plan: &mut WizardPlan,
    doctor: &F,
) -> Result<bool>
where
    F: Fn(PathBuf) -> Fut,
    Fut: std::future::Future<Output = Result<DoctorOutcome>>,
{
    for attempt in 1..=MAX_VERIFY_ATTEMPTS {
        io.say("");
        io.say(&format!(
            "  Verifying {} with llm-doctor (attempt {}/{})...",
            plan.config_path.display(),
            attempt,
            MAX_VERIFY_ATTEMPTS
        ));
        let outcome = doctor(plan.config_path.clone()).await?;
        if outcome.ok {
            io.say("  Config verified — you're set. Run `selfware` to start.");
            return Ok(true);
        }
        io.say("  Doctor found problems:");
        for line in &outcome.failing_checks {
            io.say(&format!("    FAIL {}", line));
        }
        io.say(&format!("  Hint: {}", plan.card.hint));
        if attempt == MAX_VERIFY_ATTEMPTS {
            io.say("  Out of retries. The config stays on disk — fix the backend and run");
            io.say("  `selfware llm-doctor` to re-verify, or `selfware boot` to start over.");
            return Ok(false);
        }
        let action = io.ask("  [r]etry, [e]dit model/context, [q]uit: ")?;
        match action.to_ascii_lowercase().as_str() {
            "e" => {
                let current_model = plan
                    .model_override
                    .clone()
                    .unwrap_or_else(|| plan.card.model.to_string());
                let model = io.ask(&format!("  Model id [{}]: ", current_model))?;
                if !model.is_empty() {
                    plan.model_override = Some(model);
                }
                let current_ctx = plan.context_override.unwrap_or(plan.card.context_length);
                let ctx = io.ask(&format!("  Context length [{}]: ", current_ctx))?;
                if !ctx.is_empty() {
                    let parsed: usize = ctx
                        .parse()
                        .context("context length must be a positive integer")?;
                    plan.context_override = Some(parsed);
                }
                emit_config(plan)?;
                io.say("  Config updated; re-running doctor.");
            }
            "r" => {}
            _ => {
                io.say(
                    "  Stopping. The config stays on disk; `selfware llm-doctor` re-verifies it.",
                );
                return Ok(false);
            }
        }
    }
    Ok(false)
}

/// Real `/v1/models` probe for local-server cards: 2s budget, first listed
/// model wins. Any failure (server down, non-JSON, empty list) is `None` and
/// the wizard falls back to asking.
fn detect_served_model(card: &RecipeCard) -> Option<DetectedModel> {
    detect_model_at(card.endpoint)
}

fn detect_model_at(endpoint: &str) -> Option<DetectedModel> {
    let trimmed = endpoint.trim();
    crate::boot::offline_fallback::ensure_endpoint_allowed_in_offline_mode(trimmed).ok()?;
    if crate::config::endpoint_has_userinfo(trimmed) {
        return None;
    }
    let mut parsed = url::Url::parse(trimmed).ok()?;
    if !matches!(parsed.scheme(), "http" | "https")
        || parsed.host_str().is_none()
        || !parsed.username().is_empty()
        || parsed.password().is_some()
    {
        return None;
    }
    parsed.set_query(None);
    parsed.set_fragment(None);
    let base_path = parsed.path().trim_end_matches('/').to_string();
    parsed.set_path(&format!("{base_path}/models"));
    let url = parsed.to_string();

    let mut builder = reqwest::blocking::Client::builder()
        .redirect(reqwest::redirect::Policy::none())
        .timeout(std::time::Duration::from_secs(2));
    if parsed.scheme() == "https" {
        builder = builder.https_only(true);
    }
    if crate::config::api_key::is_local_endpoint(parsed.as_str()) {
        builder = builder.no_proxy();
    }
    let client = builder.build().ok()?;
    let body: serde_json::Value = client
        .get(&url)
        .send()
        .ok()?
        .error_for_status()
        .ok()?
        .json()
        .ok()?;
    if crate::boot::model::is_stub_json_value(&body) {
        return None;
    }
    let models = body.get("data")?.as_array()?;
    let (model, id) = crate::config::unpack::select_openai_chat_model_entry(models)?;
    Some(DetectedModel {
        id,
        context_length: model
            .get("max_model_len")
            .or_else(|| model.get("context_length"))
            .or_else(|| model.get("meta").and_then(|m| m.get("n_ctx")))
            .and_then(|value| value.as_u64())
            .and_then(|value| usize::try_from(value).ok())
            .filter(|value| *value > 0),
    })
}

// Both terminal input and reqwest's blocking detector must execute outside
// the Tokio runtime. Keep this adapter shared by the real wizard and tests.
async fn interview_off_runtime<I, D>(mut io: I, detect: D) -> Result<(I, Option<WizardPlan>)>
where
    I: BootIo + Send + 'static,
    D: Fn(&RecipeCard) -> Option<DetectedModel> + Send + 'static,
{
    tokio::task::spawn_blocking(move || {
        let plan = interview(&mut io, &detect)?;
        Ok((io, plan))
    })
    .await
    .context("running the setup interview")?
}

/// Load the config boot just wrote and run the full doctor + 5-stage coding
/// readiness verification against it. Doctor tool-call warnings (`NoToolCall` /
/// `Broken`) are NEVER treated as `"ready"` (`P0.1`, `AGENTS.md` Rule 3).
#[allow(dead_code)]
async fn doctor_for_path(path: &Path) -> Result<DoctorOutcome> {
    doctor_for_path_with_readiness(path).await.map(|(d, _)| d)
}

pub(crate) async fn doctor_for_path_with_readiness(
    path: &Path,
) -> Result<(
    DoctorOutcome,
    crate::boot::state_machine::ReadinessEvidenceLevel,
)> {
    use crate::boot::state_machine::ReadinessEvidenceLevel;

    let mut config = crate::config::Config::load(Some(path.to_string_lossy().as_ref()))
        .context("loading the config boot just wrote")?;
    crate::boot::offline_fallback::ensure_endpoint_allowed_for_offline_state(
        &config.endpoint,
        config.agent.offline_mode,
    )?;
    if crate::boot::model::is_boot_server_endpoint(&config.endpoint) {
        let context_explicit =
            crate::config::unpack::provenance_is_user_set(&config, "context_length");
        match crate::boot::model::ensure_background_boot_server_for_model_with_context_provenance(
            Some(&config.model),
            Some(config.context_length),
            context_explicit,
        )
        .await
        {
            Ok(base_url) => {
                if !context_explicit {
                    if let Some(actual_ctx) =
                        crate::boot::model::active_native_boot_server_context()
                    {
                        config.context_length = actual_ctx;
                    }
                }
                if crate::boot::model::active_boot_server_kind()
                    == Some(crate::engine::EngineKind::StubHarness)
                {
                    return Ok((
                        DoctorOutcome {
                            ok: false,
                            failing_checks: vec![
                                "local-bundled server: active listener is non-neural StubHarness (EngineKind::StubHarness), not a neural inference engine".to_string(),
                            ],
                        },
                        ReadinessEvidenceLevel::ConfigWrittenUnverified,
                    ));
                }
                config.endpoint = base_url;
            }
            Err(e) => {
                return Ok((
                    DoctorOutcome {
                        ok: false,
                        failing_checks: vec![format!("local-bundled server: {:#}", e)],
                    },
                    ReadinessEvidenceLevel::ConfigWrittenUnverified,
                ));
            }
        }
    }
    match crate::llm_doctor::run_llm_doctor_report(&config).await {
        Ok(report) => {
            let connection_failed = matches!(
                report.connection_test.as_ref().map(|c| &c.status),
                Some(crate::llm_doctor::CheckOutcome::Fail)
            );
            let mut failing_checks: Vec<String> = report
                .config_checks
                .iter()
                .chain(report.endpoint_reachable.iter())
                .chain(report.model_available.iter())
                .chain(report.connection_test.iter())
                .chain(report.capabilities.iter())
                .chain(report.server_capacity_checks.iter())
                .filter(|c| matches!(c.status, crate::llm_doctor::CheckOutcome::Fail))
                .map(|c| format!("{}: {}", c.name, c.detail))
                .collect();

            if !report.coding_ready || !report.readiness_level.is_coding_ready() {
                for warn_cap in report.capabilities.iter().filter(|c| {
                    matches!(c.status, crate::llm_doctor::CheckOutcome::Warn)
                        && (c.name == "tool calling" || c.name == "streamed tool calling")
                }) {
                    failing_checks.push(format!(
                        "{} (WARN — blocks coding readiness): {}",
                        warn_cap.name, warn_cap.detail
                    ));
                }
                failing_checks.push(format!(
                    "readiness evidence: reached `{}` (coding_ready=false; full coding readiness requires `first_task_verified`)",
                    report.readiness_level.as_str()
                ));
            }

            let ok = !report.had_failures
                && !connection_failed
                && report.coding_ready
                && report.readiness_level.is_coding_ready();
            Ok((DoctorOutcome { ok, failing_checks }, report.readiness_level))
        }
        Err(e) => Ok((
            DoctorOutcome {
                ok: false,
                failing_checks: vec![format!("{:#}", e)],
            },
            ReadinessEvidenceLevel::ConfigWrittenUnverified,
        )),
    }
}

pub(crate) fn finalize_boot_setup_readiness(
    io: &mut dyn BootIo,
    config_path: &Path,
    verify_ok: bool,
    verified_level: crate::boot::state_machine::ReadinessEvidenceLevel,
    shadow: &crate::boot::state_machine::ConfigShadowReport,
) -> Result<()> {
    use crate::boot::state_machine::ReadinessEvidenceLevel;

    let effective_level = if shadow.shadowed {
        ReadinessEvidenceLevel::ConfigWrittenUnverified
    } else if !verify_ok && verified_level.is_coding_ready() {
        ReadinessEvidenceLevel::ToolUseVerified
    } else {
        verified_level
    };

    if !verify_ok || !effective_level.is_coding_ready() || shadow.shadowed {
        io.say(&format!(
            "  Readiness stage: `{}` (coding_ready=false, shadowed={})",
            effective_level.as_str(),
            shadow.shadowed
        ));
        let detail = if shadow.shadowed {
            format!(
                "boot: `{}` is shadowed in this directory by [{}] (readiness = `{}`). Re-run with `--config ./selfware.toml` or clear the shadowing override.",
                config_path.display(),
                shadow.shadowed_by.join(", "),
                effective_level.as_str()
            )
        } else {
            format!(
                "boot: setup for `{}` finished at `{}` (coding_ready=false) — config did not reach `first_task_verified` (see hints above)",
                config_path.display(),
                effective_level.as_str()
            )
        };
        return Err(anyhow::Error::new(crate::errors::SetupReadinessError {
            readiness_level: effective_level.as_str().to_string(),
            shadowed: shadow.shadowed,
            live_endpoint_failure: !shadow.shadowed
                && matches!(
                    effective_level,
                    ReadinessEvidenceLevel::EndpointVerified
                        | ReadinessEvidenceLevel::ToolUseVerified
                ),
            detail,
        }));
    }

    io.say("  Readiness stage: `first_task_verified` (coding_ready=true, shadowed=false)");
    Ok(())
}

pub(crate) async fn run_bounded_onboarding_advisory_with<Prep, PrepFut, Boot, BootFut>(
    boot_timeout: std::time::Duration,
    already_healthy: bool,
    prepare: Prep,
    boot: Boot,
) -> std::result::Result<String, (&'static str, String)>
where
    Prep: FnOnce() -> PrepFut,
    PrepFut: std::future::Future<Output = Result<()>>,
    Boot: FnOnce() -> BootFut,
    BootFut: std::future::Future<Output = Result<String>>,
{
    if !already_healthy {
        if let Err(err) = prepare().await {
            return Err(("prepare", format!("{err:#}")));
        }
    }
    match tokio::time::timeout(boot_timeout, boot()).await {
        Ok(Ok(base_url)) => Ok(base_url),
        Ok(Err(err)) => Err(("boot", format!("{err:#}"))),
        Err(_) => Err((
            "timeout",
            format!(
                "local FunctionGemma 270M server did not become healthy within {}s",
                boot_timeout.as_secs()
            ),
        )),
    }
}

fn peek_toml_file_offline_mode(path: &Path) -> bool {
    let Ok(meta) = std::fs::symlink_metadata(path) else {
        return false;
    };
    if !meta.file_type().is_file() || meta.len() > 1024 * 1024 {
        return false;
    }
    let Ok(raw) = std::fs::read_to_string(path) else {
        return false;
    };
    let Ok(parsed) = toml::from_str::<toml::Value>(&raw) else {
        return false;
    };
    parsed
        .get("agent")
        .and_then(|a| a.get("offline_mode"))
        .and_then(toml::Value::as_bool)
        .unwrap_or(false)
}

/// `selfware boot --auto`: probe host PC capabilities, consult local
/// FunctionGemma 270M in-process (when available, falling back cleanly to the
/// deterministic hardware profiler), pick the best verified recipe card that
/// passes RAM & disk readiness, write and validate the TOML atomically, and
/// verify readiness honestly (`AGENTS.md` Rule 3).
pub async fn run_boot_auto_for_path(config_path: Option<PathBuf>) -> Result<PathBuf> {
    let boot_dir = crate::boot::model::boot_dir();
    let env = crate::boot::chat::probe_boot_chat_environment(&boot_dir);
    let explicit_cfg = config_path.clone();
    let cwd = std::env::current_dir().unwrap_or_else(|_| PathBuf::from("."));
    let plan = build_auto_wizard_plan(&env, config_path);
    let offline_active = crate::boot::offline_fallback::is_process_offline_mode()
        || peek_toml_file_offline_mode(&plan.config_path)
        || peek_toml_file_offline_mode(&cwd.join("selfware.toml"));

    // Enforce offline zero-egress BEFORE writing hosted config or performing any network I/O (`§2.1`).
    crate::boot::offline_fallback::ensure_endpoint_allowed_for_offline_state(
        plan.card.endpoint,
        offline_active,
    )?;

    println!("selfware boot --auto — autonomous pure-Rust PC discovery & setup");
    println!();
    println!(
        "{}",
        crate::boot::chat::execute_boot_chat_action(
            crate::boot::chat::BootChatAction::DiagnoseHardware,
            &env,
        )
    );
    println!();
    println!(
        "{}",
        crate::boot::chat::execute_boot_chat_action(
            crate::boot::chat::BootChatAction::RecommendModel,
            &env,
        )
    );

    const ONBOARDING_ADVISORY_CTX: usize = 4_096;
    let fg_path = crate::boot::model::model_path_in(&boot_dir);
    let fg_spec = crate::boot::model::shipped_boot_model_spec();
    let fg_cached = !env.hw.simulated
        && (crate::boot::model::verify_model_file_spec(&fg_path, fg_spec).unwrap_or(false)
            || crate::boot::model::find_bundled_model().is_some_and(|p| {
                crate::boot::model::verify_model_file_spec(&p, fg_spec).unwrap_or(false)
            }));
    let fg_tier_ready = env
        .tiers
        .iter()
        .any(|t| t.spec.id == crate::boot::model::SHIPPED_BOOT_MODEL_ID && t.readiness.disk_ok);
    let fg_can_boot = !env.hw.simulated
        && (fg_cached
            || (!offline_active
                && env.memory.measured
                && env.disk_measured
                && fg_tier_ready
                && env.hw.can_fit_cohort_model(
                    crate::boot::model::SHIPPED_BOOT_MODEL_ID,
                    ONBOARDING_ADVISORY_CTX,
                )));
    let mut started_fg_server = false;
    if fg_can_boot {
        println!();
        println!(
            "  Consulting local FunctionGemma 270M in-process (pure-Rust backend: {})...",
            env.capabilities.selected_compute_backend.as_str()
        );
        let already_healthy = crate::boot::model::find_healthy_boot_server_port(Some(
            crate::boot::model::SHIPPED_BOOT_MODEL_ID,
        ))
        .await
        .is_some();
        let boot_dir_prep = boot_dir.clone();
        match run_bounded_onboarding_advisory_with(
            std::time::Duration::from_secs(20),
            already_healthy,
            move || async move {
                crate::boot::model::ensure_model_spec(&boot_dir_prep, fg_spec)
                    .await
                    .map(|_| ())
            },
            || async move {
                crate::boot::model::ensure_background_boot_server_for_model_with_context(
                    Some(crate::boot::model::SHIPPED_BOOT_MODEL_ID),
                    Some(ONBOARDING_ADVISORY_CTX),
                )
                .await
            },
        )
        .await
        {
            Ok(base_url)
                if crate::boot::model::active_boot_server_kind()
                    != Some(crate::engine::EngineKind::StubHarness) =>
            {
                started_fg_server = !already_healthy;
                if let Some(advisory) =
                    crate::boot::chat::consult_functiongemma_onboarding_advisory(&env, &base_url)
                        .await
                {
                    println!();
                    println!("FunctionGemma 270M Onboarding Advisory:");
                    for line in advisory.lines() {
                        println!("  {line}");
                    }
                } else {
                    println!(
                        "  FunctionGemma 270M advisory skipped; proceeding with deterministic hardware profile."
                    );
                }
            }
            Ok(_) => {
                println!(
                    "  FunctionGemma 270M server resolved to non-neural StubHarness; proceeding with deterministic hardware profile."
                );
            }
            Err(("prepare", err)) => {
                println!(
                    "  FunctionGemma 270M model preparation failed ({err}); proceeding with deterministic hardware profile."
                );
            }
            Err((_, err)) => {
                println!(
                    "  FunctionGemma 270M unavailable ({err}); proceeding with deterministic hardware profile."
                );
            }
        }
    }

    if env.hw.simulated && explicit_cfg.is_none() {
        if started_fg_server {
            crate::boot::model::shutdown_native_boot_server_async().await;
            crate::boot::model::shutdown_background_boot_server();
        }
        return Err(anyhow::Error::new(crate::errors::SetupReadinessError {
            readiness_level: crate::boot::state_machine::ReadinessEvidenceLevel::Unconfigured
                .as_str()
                .to_string(),
            shadowed: false,
            live_endpoint_failure: false,
            detail: "boot --auto under SELFWARE_SIMULATE_HARDWARE_JSON refused implicit global config write without `--config <output.toml>`: simulated hardware cannot perform live coding-readiness verification. Pass `--config <output.toml>` for config-only generation or unset `SELFWARE_SIMULATE_HARDWARE_JSON`.".to_string(),
        }));
    }

    let existed_before = std::fs::symlink_metadata(&plan.config_path).is_ok();
    let written = emit_config(&plan)?;
    let shadow = inspect_config_shadowing(&written, explicit_cfg.as_deref(), &cwd);
    println!();
    println!(
        "  Selected verified recipe card `{}` -> {} (model: {}, ctx: {})",
        plan.card.name, plan.card.endpoint, plan.card.model, plan.card.context_length
    );
    println!("  Validated & wrote config to {}", written.display());
    if existed_before {
        println!(
            "  Prior config bytes backed up to {} (reversible via `restore_previous_config_bytes` / `/guide restore`).",
            previous_config_backup_path(&written).display()
        );
    }
    if existed_before && !crate::config::trust::is_config_trusted(&written) {
        println!(
            "  Note: preserved existing settings without auto-trusting; run `selfware trust` after reviewing `{}` if this is a checkout-local config.",
            written.display()
        );
    }
    if shadow.shadowed {
        println!(
            "  ⚠️ Shadowed config warning (readiness = config_written_unverified): `{}` is shadowed by [{}].",
            written.display(),
            shadow.shadowed_by.join(", ")
        );
        for cmd in &shadow.remediation_commands {
            println!("     Apply fix: {cmd}");
        }
    }
    println!(
        "  Pure-Rust engine: backend `{}` | recommended KV `{}` (4-bit `RotatedQ4_0` supported)",
        env.capabilities.selected_compute_backend.as_str(),
        env.capabilities.recommended_kv_precision.as_str()
    );

    if env.hw.simulated {
        println!(
            "  Readiness: ConfigWrittenUnverified (start local server or run selfware guide to verify; coding_ready=false; TOML structurally verified for simulated hardware profile `{}` under SELFWARE_SIMULATE_HARDWARE_JSON).",
            plan.card.name
        );
        println!(
            "  Next step: run `selfware guide --models` or `selfware guide --use <slug>` to inspect/upgrade local tiers (`gemma`, `lfm3`, `lfm3-looped`, `slq`, `bonsai`, `inkling`), or `selfware guide --tour` for the interactive walkthrough."
        );
        if started_fg_server {
            crate::boot::model::shutdown_native_boot_server_async().await;
            crate::boot::model::shutdown_background_boot_server();
        }
        if shadow.shadowed {
            return Err(anyhow::Error::new(crate::errors::SetupReadinessError {
                readiness_level:
                    crate::boot::state_machine::ReadinessEvidenceLevel::ConfigWrittenUnverified
                        .as_str()
                        .to_string(),
                shadowed: true,
                live_endpoint_failure: false,
                detail: format!(
                    "boot --auto: `{}` is shadowed in this directory by [{}] (readiness = `config_written_unverified`).",
                    written.display(),
                    shadow.shadowed_by.join(", ")
                ),
            }));
        }
        if explicit_cfg.is_none() {
            return Err(anyhow::Error::new(crate::errors::SetupReadinessError {
                readiness_level:
                    crate::boot::state_machine::ReadinessEvidenceLevel::ConfigWrittenUnverified
                        .as_str()
                        .to_string(),
                shadowed: false,
                live_endpoint_failure: false,
                detail: format!(
                    "boot --auto under SELFWARE_SIMULATE_HARDWARE_JSON wrote `{}` at `config_written_unverified` (coding_ready=false): simulated hardware cannot perform live coding-readiness verification. Pass `--config <output.toml>` for config-only generation or unset `SELFWARE_SIMULATE_HARDWARE_JSON`.",
                    written.display()
                ),
            }));
        }
        return Ok(written);
    }

    if started_fg_server && plan.card.model != crate::boot::model::SHIPPED_BOOT_MODEL_ID {
        crate::boot::model::shutdown_native_boot_server_async().await;
        crate::boot::model::shutdown_background_boot_server();
        started_fg_server = false;
    }

    let mut started_selected_server = false;
    let probe_outcome = if crate::boot::model::is_boot_server_endpoint(plan.card.endpoint) {
        let selected_spec = crate::boot::model::find_boot_model_spec(plan.card.model);
        let preflight_ok = selected_spec.and_then(|spec| {
            let p = boot_dir.join(spec.file_name);
            let meta = std::fs::symlink_metadata(&p).ok()?;
            if meta.file_type().is_symlink() || !meta.is_file() || meta.len() != spec.size_bytes {
                return None;
            }
            crate::engine::inspect_gguf_file(&p)
                .ok()
                .map(|pf| (spec, pf))
        });
        let healthy_port =
            crate::boot::model::find_healthy_boot_server_port(Some(plan.card.model)).await;

        if let Some(port) = healthy_port {
            let live_url = format!("http://127.0.0.1:{port}/v1");
            Some(
                verify_coding_readiness_evidence_in_workspace_with_offline(
                    &live_url,
                    plan.card.model,
                    None,
                    Some(&cwd),
                    std::time::Duration::from_secs(15),
                    offline_active,
                )
                .await,
            )
        } else if let Some((spec, pf)) = preflight_ok {
            println!(
                "  Cached GGUF preflight verified (`{}`, arch `{}`, {:.1} MiB) — starting local server for live coding-readiness verification...",
                spec.file_name,
                pf.architecture,
                spec.size_bytes as f64 / (1024.0 * 1024.0)
            );
            match tokio::time::timeout(
                std::time::Duration::from_secs(25),
                crate::boot::model::ensure_background_boot_server_for_model_with_context(
                    Some(plan.card.model),
                    Some(plan.card.context_length),
                ),
            )
            .await
            {
                Ok(Ok(live_url)) => {
                    started_selected_server = true;
                    Some(
                        verify_coding_readiness_evidence_in_workspace_with_offline(
                            &live_url,
                            plan.card.model,
                            None,
                            Some(&cwd),
                            std::time::Duration::from_secs(15),
                            offline_active,
                        )
                        .await,
                    )
                }
                Ok(Err(err)) => Some(ReadinessVerificationOutcome {
                    level:
                        crate::boot::state_machine::ReadinessEvidenceLevel::ConfigWrittenUnverified,
                    served_model: None,
                    context_length: None,
                    endpoint_verified: false,
                    tool_use_verified: false,
                    first_task_verified: false,
                    stub_rejected: false,
                    latency_ms: 0,
                    detail: format!(
                        "failed to start cached local server for `{}`: {err:#}",
                        plan.card.model
                    ),
                    stage_notes: vec![format!("Local server startup failed: {err:#}")],
                }),
                Err(_) => Some(ReadinessVerificationOutcome {
                    level:
                        crate::boot::state_machine::ReadinessEvidenceLevel::ConfigWrittenUnverified,
                    served_model: None,
                    context_length: None,
                    endpoint_verified: false,
                    tool_use_verified: false,
                    first_task_verified: false,
                    stub_rejected: false,
                    latency_ms: 25_000,
                    detail: format!(
                        "timed out starting cached local server for `{}`",
                        plan.card.model
                    ),
                    stage_notes: vec!["Local server startup timed out after 25s.".to_string()],
                }),
            }
        } else {
            println!(
                "  Weights for `{}` are not yet cached on disk and no verified boot server for `{}` is running; classifying as unstarted config-only generation (`ConfigWrittenUnverified`) without probing unrelated listeners.",
                plan.card.model, plan.card.model
            );
            None
        }
    } else {
        let loaded_cfg = crate::config::Config::load(Some(written.to_string_lossy().as_ref())).ok();
        let cfg_offline =
            offline_active || loaded_cfg.as_ref().is_some_and(|c| c.agent.offline_mode);
        crate::boot::offline_fallback::ensure_endpoint_allowed_for_offline_state(
            plan.card.endpoint,
            cfg_offline,
        )?;
        let resolved_key = loaded_cfg.and_then(|c| c.api_key.map(|k| k.expose().to_string()));
        if resolved_key.is_some() || crate::config::is_keyless_endpoint(plan.card.endpoint) {
            Some(
                verify_coding_readiness_evidence_in_workspace_with_offline(
                    plan.card.endpoint,
                    plan.card.model,
                    resolved_key.as_deref(),
                    Some(&cwd),
                    std::time::Duration::from_secs(5),
                    cfg_offline,
                )
                .await,
            )
        } else {
            None
        }
    };

    if started_fg_server || started_selected_server {
        crate::boot::model::shutdown_native_boot_server_async().await;
        crate::boot::model::shutdown_background_boot_server();
    }

    if let Some(ref outcome) = probe_outcome {
        if outcome.stub_rejected {
            println!(
                "  Readiness: ConfigWrittenUnverified (`config_written_unverified`, coding_ready=false, shadowed={}) — {}",
                shadow.shadowed, outcome.detail
            );
            return Err(anyhow::Error::new(crate::errors::SetupReadinessError {
                readiness_level:
                    crate::boot::state_machine::ReadinessEvidenceLevel::ConfigWrittenUnverified
                        .as_str()
                        .to_string(),
                shadowed: shadow.shadowed,
                live_endpoint_failure: true,
                detail: format!(
                    "boot --auto rejected non-neural StubHarness listener on `{}`: {}",
                    plan.card.endpoint, outcome.detail
                ),
            }));
        }
    }

    let raw_level = probe_outcome
        .as_ref()
        .map(|o| o.level)
        .unwrap_or(crate::boot::state_machine::ReadinessEvidenceLevel::ConfigWrittenUnverified);
    let effective_level = if shadow.shadowed {
        crate::boot::state_machine::ReadinessEvidenceLevel::ConfigWrittenUnverified
    } else {
        raw_level
    };
    let coding_ready = effective_level.is_coding_ready() && !shadow.shadowed;
    if effective_level
        == crate::boot::state_machine::ReadinessEvidenceLevel::ConfigWrittenUnverified
    {
        let detail_suffix = probe_outcome
            .as_ref()
            .map(|o| format!(" — {}", o.detail))
            .unwrap_or_default();
        println!(
            "  Readiness: ConfigWrittenUnverified (start local server or run selfware guide to verify; level=`{}`, coding_ready=false, shadowed={}){}",
            effective_level.as_str(),
            shadow.shadowed,
            detail_suffix
        );
    } else {
        println!(
            "  Readiness: `{}` (coding_ready={}, shadowed={}) — {}",
            effective_level.as_str(),
            coding_ready,
            shadow.shadowed,
            probe_outcome
                .as_ref()
                .map(|o| o.detail.as_str())
                .unwrap_or("probed")
        );
    }

    println!(
        "  Next step: run `selfware guide --models` or `selfware guide --use <slug>` to inspect/upgrade local tiers (`gemma`, `lfm3`, `lfm3-looped`, `slq`, `bonsai`, `inkling`), or `selfware guide --tour` for the interactive walkthrough."
    );

    if shadow.shadowed {
        return Err(anyhow::Error::new(crate::errors::SetupReadinessError {
            readiness_level: effective_level.as_str().to_string(),
            shadowed: true,
            live_endpoint_failure: false,
            detail: format!(
                "boot --auto: `{}` is shadowed in this directory by [{}] (readiness = `{}`).",
                written.display(),
                shadow.shadowed_by.join(", "),
                effective_level.as_str()
            ),
        }));
    }
    if !coding_ready && (probe_outcome.is_some() || explicit_cfg.is_none()) {
        return Err(anyhow::Error::new(crate::errors::SetupReadinessError {
            readiness_level: effective_level.as_str().to_string(),
            shadowed: false,
            live_endpoint_failure: probe_outcome.is_some(),
            detail: format!(
                "boot --auto finished at `{}` (coding_ready=false) for `{}`: {}",
                effective_level.as_str(),
                written.display(),
                probe_outcome
                    .as_ref()
                    .map(|o| o.detail.as_str())
                    .unwrap_or("local model weights not yet cached on disk; run `selfware guide --use <slug> --yes` to download & verify")
            ),
        }));
    }

    Ok(written)
}

/// Optional offline-safe FunctionGemma 270M PC advisory banner printed before
/// the interactive wizard menu when FunctionGemma weights are already verified
/// on disk or a local boot server is already listening.
async fn maybe_print_cached_functiongemma_advisory() {
    const ONBOARDING_ADVISORY_CTX: usize = 4_096;
    let boot_dir = crate::boot::model::boot_dir();
    let env = crate::boot::chat::probe_boot_chat_environment(&boot_dir);
    if env.hw.simulated {
        return;
    }
    let fg_path = crate::boot::model::model_path_in(&boot_dir);
    let fg_spec = crate::boot::model::shipped_boot_model_spec();
    let fg_cached = crate::boot::model::verify_model_file_spec(&fg_path, fg_spec).unwrap_or(false)
        || crate::boot::model::find_bundled_model().is_some_and(|p| {
            crate::boot::model::verify_model_file_spec(&p, fg_spec).unwrap_or(false)
        });
    let healthy_port = crate::boot::model::find_healthy_boot_server_port(Some(
        crate::boot::model::SHIPPED_BOOT_MODEL_ID,
    ))
    .await;
    if !fg_cached && healthy_port.is_none() {
        return;
    }

    let base_url = if let Some(port) = healthy_port {
        Some(format!("http://127.0.0.1:{}/v1", port))
    } else {
        tokio::time::timeout(
            std::time::Duration::from_secs(15),
            crate::boot::model::ensure_background_boot_server_for_model_with_context(
                Some(crate::boot::model::SHIPPED_BOOT_MODEL_ID),
                Some(ONBOARDING_ADVISORY_CTX),
            ),
        )
        .await
        .ok()
        .and_then(Result::ok)
    };
    let Some(base_url) = base_url else {
        return;
    };
    if crate::boot::model::active_boot_server_kind() != Some(crate::engine::EngineKind::StubHarness)
    {
        if let Some(advisory) =
            crate::boot::chat::consult_functiongemma_onboarding_advisory(&env, &base_url).await
        {
            println!("FunctionGemma 270M PC Advisory:");
            for line in advisory.lines() {
                println!("  {line}");
            }
            println!();
        }
    }
    if healthy_port.is_none() {
        crate::boot::model::shutdown_native_boot_server_async().await;
        crate::boot::model::shutdown_background_boot_server();
    }
}

/// `selfware boot` with no flags: interview → emit → verify loop.
pub(crate) fn validate_wizard_plan_offline_policy(plan: &WizardPlan, cwd: &Path) -> Result<()> {
    let wizard_offline = crate::boot::offline_fallback::is_process_offline_mode()
        || peek_toml_file_offline_mode(&plan.config_path)
        || peek_toml_file_offline_mode(&cwd.join("selfware.toml"));
    crate::boot::offline_fallback::ensure_endpoint_allowed_for_offline_state(
        plan.card.endpoint,
        wizard_offline,
    )
}

pub async fn run_boot_wizard() -> Result<()> {
    run_boot_wizard_for_path(None).await
}

/// Repair an explicitly selected configuration, or use the global default.
pub async fn run_boot_wizard_for_path(config_path: Option<PathBuf>) -> Result<()> {
    // Same fail-fast as `selfware init`: without a terminal every answer is
    // EOF and the wizard would persist an all-defaults config the user never
    // asked for.
    if !std::io::stdin().is_terminal() {
        return Err(crate::errors::confirmation_required_with_context(
            "boot_interactive_wizard",
            "`selfware boot` is an interactive wizard and needs a terminal on stdin. Use `selfware boot --auto` for autonomous PC discovery or `selfware boot --check` for a headless self-test.",
        ));
    }

    maybe_print_cached_functiongemma_advisory().await;

    let explicit_cfg = config_path.clone();
    let cwd = std::env::current_dir().unwrap_or_else(|_| PathBuf::from("."));
    let (mut io, plan) = interview_off_runtime(StdinIo, detect_served_model).await?;
    let Some(mut plan) = plan else {
        return Ok(());
    };
    if let Some(path) = config_path {
        plan.config_path = path;
    }

    validate_wizard_plan_offline_policy(&plan, &cwd)?;

    if std::fs::symlink_metadata(&plan.config_path).is_ok() {
        let answer = io.ask(&format!(
            "  {} already exists. Overwrite (prior bytes backed up to {})? [y/N]: ",
            plan.config_path.display(),
            previous_config_backup_path(&plan.config_path).display()
        ))?;
        if !answer.eq_ignore_ascii_case("y") {
            io.say("  Aborted. Existing configuration preserved.");
            return Ok(());
        }
    }

    let existed_before = std::fs::symlink_metadata(&plan.config_path).is_ok();
    emit_config(&plan)?;
    io.say(&format!(
        "  Config written to {}",
        plan.config_path.display()
    ));
    if existed_before {
        io.say(&format!(
            "  Prior config bytes backed up to {} (`/guide restore` to roll back).",
            previous_config_backup_path(&plan.config_path).display()
        ));
    }
    if existed_before && !crate::config::trust::is_config_trusted(&plan.config_path) {
        io.say(&format!(
            "  Note: preserved existing settings without auto-trusting; run `selfware trust` after reviewing `{}` if this is a checkout-local config.",
            plan.config_path.display()
        ));
    }
    let shadow = inspect_config_shadowing(&plan.config_path, explicit_cfg.as_deref(), &cwd);
    if shadow.shadowed {
        io.say(&format!(
            "  ⚠️ Shadowed config warning (readiness = config_written_unverified): `{}` is shadowed by [{}].",
            plan.config_path.display(),
            shadow.shadowed_by.join(", ")
        ));
        for cmd in &shadow.remediation_commands {
            io.say(&format!("     Apply fix: {cmd}"));
        }
    }

    // Store the key in the OS keyring, never the config — same handling as
    // the init wizard.
    if let Some(ref key) = plan.api_key {
        match crate::config::save_api_key_to_keyring(plan.card.endpoint, key) {
            Ok(()) => io.say("  API key saved to your OS keyring."),
            Err(e) => io.say(&format!(
                "  Could not save to keyring ({}). Set SELFWARE_API_KEY=<key> instead.",
                e
            )),
        }
    } else if !crate::config::is_local_endpoint(plan.card.endpoint)
        && !crate::config::is_keyless_endpoint(plan.card.endpoint)
    {
        io.say(
            "  No key stored: set SELFWARE_API_KEY=<key> before running, or the endpoint will 401.",
        );
    }

    let last_level = std::sync::Arc::new(std::sync::Mutex::new(
        crate::boot::state_machine::ReadinessEvidenceLevel::ConfigWrittenUnverified,
    ));
    let level_slot = std::sync::Arc::clone(&last_level);
    let doctor = move |p: PathBuf| {
        let level_slot = std::sync::Arc::clone(&level_slot);
        async move {
            let (outcome, level) = doctor_for_path_with_readiness(&p).await?;
            if let Ok(mut guard) = level_slot.lock() {
                *guard = level;
            }
            Ok(outcome)
        }
    };
    let ok = verify_loop(&mut io, &mut plan, &doctor).await?;
    let verified_level = last_level
        .lock()
        .map(|g| *g)
        .unwrap_or(crate::boot::state_machine::ReadinessEvidenceLevel::ConfigWrittenUnverified);
    finalize_boot_setup_readiness(&mut io, &plan.config_path, ok, verified_level, &shadow)?;
    io.say(
        "  Next step: run `selfware guide --models`, `selfware guide --use <slug>`, or `selfware guide --tour` to explore/upgrade local models.",
    );
    Ok(())
}

#[cfg(test)]
#[path = "../../tests/unit/boot/wizard_test.rs"]
mod tests;

#[cfg(test)]
mod p0_reversibility_and_readiness_tests {
    use super::*;
    use crate::boot::state_machine::ReadinessEvidenceLevel;
    use std::time::Duration;
    use tokio::io::{AsyncReadExt, AsyncWriteExt};
    use tokio::net::TcpListener;

    #[test]
    fn merge_config_preserves_all_unrelated_user_sections_and_non_default_profiles() {
        let existing = r#"# Custom user workshop config
endpoint = "https://openrouter.ai/api/v1"
model = "old/cloud-model"
max_tokens = 32768
context_length = 262144
execution_mode = "auto-edit"

[safety]
allowed_paths = ["./**", "/Users/ivo/work/**"]
denied_paths = ["**/.vault/**"]
strict_permissions = true

[ui]
theme = "ocean"
compact_mode = true

[yolo]
sandbox = true

[continuous_work]
enabled = true

[retry]
max_retries = 5

[agent]
max_iterations = 88
step_timeout_secs = 420
native_function_calling = false

[phi.policy]
default_task_timebox_mins = 40

[[mcp.servers]]
name = "local-fs"
command = "npx"
args = ["-y", "mcp-fs"]

[[hooks]]
event = "PostToolUse"
match_tools = ["file_edit"]
command = "cargo check"

[models.default]
endpoint = "https://openrouter.ai/api/v1"
model = "old/cloud-model"
max_tokens = 32768
temperature = 0.7
context_length = 262144

[models.reviewer]
endpoint = "http://localhost:11434/v1"
model = "qwen3-reviewer"
max_tokens = 4096
temperature = 0.2
context_length = 32768
"#;

        let card = find_card("local-lfm3-64k").expect("local-lfm3-64k");
        let rendered = card.render_config(None, None).expect("render card");
        let merged =
            merge_config_preserving_unrelated_settings(existing, &rendered).expect("merge config");

        crate::config::Config::validate_generated_toml(&merged)
            .expect("merged TOML must validate cleanly");
        let parsed_val: toml::Value = toml::from_str(&merged).unwrap();
        assert_eq!(
            parsed_val.get("execution_mode").and_then(|v| v.as_str()),
            Some("auto-edit")
        );

        let cfg: crate::config::Config = toml::from_str(&merged).unwrap();
        assert_eq!(cfg.endpoint, "http://127.0.0.1:8787/v1");
        assert_eq!(cfg.model, "lfm3-1.7b-gsq-64k");
        assert_eq!(cfg.context_length, 65_536);
        assert!(cfg
            .safety
            .allowed_paths
            .contains(&"/Users/ivo/work/**".to_string()));
        assert!(cfg.safety.strict_permissions);
        assert_eq!(cfg.ui.theme, "ocean");
        assert!(cfg.ui.compact_mode);
        assert!(cfg.yolo.sandbox);
        assert!(cfg.continuous_work.enabled);
        assert_eq!(cfg.retry.max_retries, 5);
        assert_eq!(cfg.agent.max_iterations, 88);
        assert_eq!(cfg.agent.step_timeout_secs, 420);
        assert!(cfg.agent.native_function_calling);
        assert_eq!(cfg.phi.policy.default_task_timebox_mins, 40);
        assert_eq!(cfg.mcp.servers.len(), 1);
        assert_eq!(cfg.mcp.servers[0].name, "local-fs");
        assert_eq!(cfg.hooks.len(), 1);
        assert!(
            !cfg.models.contains_key("default"),
            "stale [models.default] must be dropped so Config::load synthesizes it from new model"
        );
        assert_eq!(
            cfg.models.get("reviewer").map(|p| p.model.as_str()),
            Some("qwen3-reviewer"),
            "non-default [models.reviewer] profile must be preserved"
        );
    }

    #[test]
    fn write_validated_config_saves_exact_prior_bytes_and_restores_without_clobbering_trust() {
        let tmp = tempfile::tempdir().unwrap();
        let cfg_path = tmp.path().join("selfware.toml");
        let original_bytes = b"# Exact header & whitespace\n\nendpoint = \"http://localhost:11434/v1\"\nmodel = \"qwen3:8b\"   # trailing comment\n\n[ui]\ntheme = \"minimal\"\n";
        std::fs::write(&cfg_path, original_bytes).unwrap();
        assert!(!crate::config::trust::is_config_trusted(&cfg_path));

        let card = find_card("local-bundled").unwrap();
        let rendered = card.render_config(None, None).unwrap();
        write_validated_config_atomically_with_trust(&cfg_path, &rendered, true, false)
            .expect("atomic write with backup");

        // Unconfirmed write must leave trust state untouched (untrusted)
        assert!(!crate::config::trust::is_config_trusted(&cfg_path));

        let bak_path = previous_config_backup_path(&cfg_path);
        assert!(bak_path.is_file());
        assert_eq!(std::fs::read(&bak_path).unwrap(), original_bytes);

        #[cfg(unix)]
        {
            use std::os::unix::fs::PermissionsExt;
            let bak_mode = std::fs::metadata(&bak_path).unwrap().permissions().mode() & 0o777;
            assert_eq!(bak_mode, 0o600);
        }

        // 1-step restore recovers byte-for-byte identical prior file and leaves trust untouched
        let restored = restore_previous_config_bytes(&cfg_path).expect("restore prior bytes");
        assert_eq!(restored, cfg_path);
        assert_eq!(std::fs::read(&cfg_path).unwrap(), original_bytes);
        assert!(!crate::config::trust::is_config_trusted(&cfg_path));
    }

    #[tokio::test]
    async fn verify_coding_readiness_evidence_enforces_stub_rejection_tool_call_and_first_task() {
        // 1. StubHarness response is rejected -> ConfigWrittenUnverified, stub_rejected == true
        let stub_listener = TcpListener::bind("127.0.0.1:0").await.unwrap();
        let stub_addr = stub_listener.local_addr().unwrap();
        let stub_srv = tokio::spawn(async move {
            if let Ok((mut s, _)) = stub_listener.accept().await {
                let mut buf = [0u8; 2048];
                let _ = s.read(&mut buf).await;
                let body = r#"{"is_stub":true,"neural_inference":false,"object":"list","data":[{"id":"boot-assistant"}]}"#;
                let resp = format!(
                    "HTTP/1.1 200 OK\r\nContent-Type: application/json\r\nContent-Length: {}\r\nConnection: close\r\n\r\n{body}",
                    body.len()
                );
                let _ = s.write_all(resp.as_bytes()).await;
            }
        });
        let stub_out = verify_coding_readiness_evidence(
            &format!("http://{stub_addr}/v1"),
            "boot-assistant",
            None,
            Duration::from_secs(2),
        )
        .await;
        assert!(stub_out.stub_rejected);
        assert_eq!(
            stub_out.level,
            ReadinessEvidenceLevel::ConfigWrittenUnverified
        );
        assert!(!stub_out.level.is_coding_ready());
        stub_srv.abort();

        // 2. Endpoint that answers chat but emits NO tool call stops at EndpointVerified
        let ep_only_listener = TcpListener::bind("127.0.0.1:0").await.unwrap();
        let ep_only_addr = ep_only_listener.local_addr().unwrap();
        let ep_only_srv = tokio::spawn(async move {
            for _ in 0..4 {
                let Ok((mut s, _)) = ep_only_listener.accept().await else {
                    break;
                };
                let mut buf = [0u8; 4096];
                let n = s.read(&mut buf).await.unwrap_or(0);
                let req = String::from_utf8_lossy(&buf[..n]);
                let body = if req.starts_with("GET /v1/models") {
                    r#"{"object":"list","data":[{"id":"demo-model","context_length":32768}]}"#
                } else {
                    r#"{"id":"c1","model":"demo-model","choices":[{"index":0,"message":{"role":"assistant","content":"OK"}}]}"#
                };
                let resp = format!(
                    "HTTP/1.1 200 OK\r\nContent-Type: application/json\r\nContent-Length: {}\r\nConnection: close\r\n\r\n{body}",
                    body.len()
                );
                let _ = s.write_all(resp.as_bytes()).await;
            }
        });
        let ep_out = verify_coding_readiness_evidence(
            &format!("http://{ep_only_addr}/v1"),
            "demo-model",
            None,
            Duration::from_secs(2),
        )
        .await;
        assert_eq!(ep_out.level, ReadinessEvidenceLevel::EndpointVerified);
        assert!(ep_out.endpoint_verified);
        assert!(!ep_out.tool_use_verified);
        assert!(!ep_out.first_task_verified);
        assert!(!ep_out.level.is_coding_ready());
        ep_only_srv.abort();

        // 3. Synthetic `read_workspace_probe` or non-read-only `shell_exec` tool call MUST be rejected (`EndpointVerified`)
        for disallowed_tool in ["read_workspace_probe", "shell_exec", "file_write"] {
            let bad_listener = TcpListener::bind("127.0.0.1:0").await.unwrap();
            let bad_addr = bad_listener.local_addr().unwrap();
            let tool_str = disallowed_tool.to_string();
            let bad_srv = tokio::spawn(async move {
                let mut chat_turn = 0usize;
                for _ in 0..4 {
                    let Ok((mut s, _)) = bad_listener.accept().await else {
                        break;
                    };
                    let mut buf = [0u8; 8192];
                    let n = s.read(&mut buf).await.unwrap_or(0);
                    let req = String::from_utf8_lossy(&buf[..n]);
                    let body = if req.starts_with("GET /v1/models") {
                        r#"{"object":"list","data":[{"id":"bad-tool-model","context_length":32768}]}"#
                            .to_string()
                    } else {
                        chat_turn += 1;
                        if chat_turn == 1 {
                            r#"{"id":"c1","model":"bad-tool-model","choices":[{"index":0,"message":{"role":"assistant","content":"OK"}}]}"#
                                .to_string()
                        } else {
                            format!(
                                r#"{{"id":"c2","model":"bad-tool-model","choices":[{{"index":0,"message":{{"role":"assistant","content":null,"tool_calls":[{{"id":"call_bad","type":"function","function":{{"name":"{tool_str}","arguments":"{{\"path\":\".\"}}"}}}}]}}}}]}}"#
                            )
                        }
                    };
                    let resp = format!(
                        "HTTP/1.1 200 OK\r\nContent-Type: application/json\r\nContent-Length: {}\r\nConnection: close\r\n\r\n{body}",
                        body.len()
                    );
                    let _ = s.write_all(resp.as_bytes()).await;
                }
            });
            let bad_out = verify_coding_readiness_evidence(
                &format!("http://{bad_addr}/v1"),
                "bad-tool-model",
                None,
                Duration::from_secs(2),
            )
            .await;
            assert_eq!(
                bad_out.level,
                ReadinessEvidenceLevel::EndpointVerified,
                "disallowed tool `{disallowed_tool}` must not reach ToolUseVerified"
            );
            assert!(!bad_out.tool_use_verified);
            assert!(!bad_out.first_task_verified);
            bad_srv.abort();
        }

        // 4. Full 3-round server executing real ToolRegistry `directory_tree` + grounded 2-file summary -> FirstTaskVerified!
        let full_listener = TcpListener::bind("127.0.0.1:0").await.unwrap();
        let full_addr = full_listener.local_addr().unwrap();
        let stage3_saw_real_tree = std::sync::Arc::new(std::sync::atomic::AtomicBool::new(false));
        let stage3_flag = std::sync::Arc::clone(&stage3_saw_real_tree);
        let full_srv = tokio::spawn(async move {
            let mut chat_turn = 0usize;
            for _ in 0..5 {
                let Ok((mut s, _)) = full_listener.accept().await else {
                    break;
                };
                let mut buf = [0u8; 16384];
                let n = s.read(&mut buf).await.unwrap_or(0);
                let req = String::from_utf8_lossy(&buf[..n]);
                let body = if req.starts_with("GET /v1/models") {
                    r#"{"object":"list","data":[{"id":"coder-model","context_length":65536}]}"#
                } else {
                    chat_turn += 1;
                    match chat_turn {
                        1 => {
                            r#"{"id":"c1","model":"coder-model","choices":[{"index":0,"message":{"role":"assistant","content":"OK"}}]}"#
                        }
                        2 => {
                            r#"{"id":"c2","model":"coder-model","choices":[{"index":0,"message":{"role":"assistant","content":null,"tool_calls":[{"id":"call_1","type":"function","function":{"name":"directory_tree","arguments":"{\"path\":\".\",\"max_depth\":2}"}}]}}]}"#
                        }
                        _ => {
                            if req.contains("Cargo.toml") && req.contains("lib.rs") {
                                stage3_flag.store(true, std::sync::atomic::Ordering::SeqCst);
                            }
                            r#"{"id":"c3","model":"coder-model","choices":[{"index":0,"message":{"role":"assistant","content":"The read-only workspace contains Cargo.toml and src/lib.rs."}}]}"#
                        }
                    }
                };
                let resp = format!(
                    "HTTP/1.1 200 OK\r\nContent-Type: application/json\r\nContent-Length: {}\r\nConnection: close\r\n\r\n{body}",
                    body.len()
                );
                let _ = s.write_all(resp.as_bytes()).await;
            }
        });
        let full_out = verify_coding_readiness_evidence(
            &format!("http://{full_addr}/v1"),
            "coder-model",
            None,
            Duration::from_secs(3),
        )
        .await;
        assert!(
            stage3_saw_real_tree.load(std::sync::atomic::Ordering::SeqCst),
            "Stage 3 request must contain real ToolRegistry directory_tree output from disk"
        );
        assert_eq!(full_out.level, ReadinessEvidenceLevel::FirstTaskVerified);
        assert!(full_out.endpoint_verified);
        assert!(full_out.tool_use_verified);
        assert!(full_out.first_task_verified);
        assert!(full_out.level.is_coding_ready());
        assert_eq!(full_out.context_length, Some(65_536));
        full_srv.abort();
    }

    #[tokio::test]
    async fn verify_coding_readiness_evidence_in_workspace_executes_file_read_and_distinguishes_ungrounded_stage3(
    ) {
        let ws = tempfile::tempdir().unwrap();
        std::fs::write(
            ws.path().join("README.md"),
            "CALLER_REAL_WORKSPACE_SECRET_DO_NOT_UPLOAD_7744\n",
        )
        .unwrap();

        // Case A: Synthetic `file_read` on `README.md` succeeds (`ToolUseVerified`), but Stage 3 answer does NOT reference any discovered entry -> stops at `ToolUseVerified`
        let tu_listener = TcpListener::bind("127.0.0.1:0").await.unwrap();
        let tu_addr = tu_listener.local_addr().unwrap();
        let tu_srv = tokio::spawn(async move {
            let mut chat_turn = 0usize;
            for _ in 0..4 {
                let Ok((mut s, _)) = tu_listener.accept().await else {
                    break;
                };
                let mut buf = [0u8; 16384];
                let n = s.read(&mut buf).await.unwrap_or(0);
                let req = String::from_utf8_lossy(&buf[..n]);
                let body = if req.starts_with("GET /v1/models") {
                    r#"{"object":"list","data":[{"id":"fg-model","context_length":32768}]}"#
                } else {
                    chat_turn += 1;
                    match chat_turn {
                        1 => {
                            r#"{"id":"c1","model":"fg-model","choices":[{"index":0,"message":{"role":"assistant","content":"OK"}}]}"#
                        }
                        2 => {
                            r#"{"id":"c2","model":"fg-model","choices":[{"index":0,"message":{"role":"assistant","content":"<start_function_call>call:file_read{path:<escape>README.md<escape>}<end_function_call>"}}]}"#
                        }
                        _ => {
                            r#"{"id":"c3","model":"fg-model","choices":[{"index":0,"message":{"role":"assistant","content":"Everything looks fine."}}]}"#
                        }
                    }
                };
                let resp = format!(
                    "HTTP/1.1 200 OK\r\nContent-Type: application/json\r\nContent-Length: {}\r\nConnection: close\r\n\r\n{body}",
                    body.len()
                );
                let _ = s.write_all(resp.as_bytes()).await;
            }
        });
        let tu_out = verify_coding_readiness_evidence_in_workspace(
            &format!("http://{tu_addr}/v1"),
            "fg-model",
            None,
            Some(ws.path()),
            Duration::from_secs(3),
        )
        .await;
        assert_eq!(tu_out.level, ReadinessEvidenceLevel::ToolUseVerified);
        assert!(tu_out.tool_use_verified);
        assert!(!tu_out.first_task_verified);
        tu_srv.abort();

        // Case B: Synthetic `file_read` on `README.md` succeeds AND Stage 3 references the synthetic fixture token (NEVER the caller's real `README.md`!) -> `FirstTaskVerified`!
        let ok_listener = TcpListener::bind("127.0.0.1:0").await.unwrap();
        let ok_addr = ok_listener.local_addr().unwrap();
        let saw_synthetic_fixture = std::sync::Arc::new(std::sync::atomic::AtomicBool::new(false));
        let leaked_caller_file = std::sync::Arc::new(std::sync::atomic::AtomicBool::new(false));
        let saw_synthetic_bg = std::sync::Arc::clone(&saw_synthetic_fixture);
        let leaked_caller_bg = std::sync::Arc::clone(&leaked_caller_file);
        let ok_srv = tokio::spawn(async move {
            let mut chat_turn = 0usize;
            for _ in 0..4 {
                let Ok((mut s, _)) = ok_listener.accept().await else {
                    break;
                };
                let mut buf = [0u8; 16384];
                let n = s.read(&mut buf).await.unwrap_or(0);
                let req = String::from_utf8_lossy(&buf[..n]);
                if req.contains("CALLER_REAL_WORKSPACE_SECRET_DO_NOT_UPLOAD_7744") {
                    leaked_caller_bg.store(true, std::sync::atomic::Ordering::SeqCst);
                }
                let body = if req.starts_with("GET /v1/models") {
                    r#"{"object":"list","data":[{"id":"fg-model","context_length":32768}]}"#
                } else {
                    chat_turn += 1;
                    match chat_turn {
                        1 => {
                            r#"{"id":"c1","model":"fg-model","choices":[{"index":0,"message":{"role":"assistant","content":"OK"}}]}"#
                        }
                        2 => {
                            r#"{"id":"c2","model":"fg-model","choices":[{"index":0,"message":{"role":"assistant","content":"<start_function_call>call:file_read{path:<escape>./README.md<escape>}<end_function_call>"}}]}"#
                        }
                        _ => {
                            if req.contains("readiness_probe_fixture_v1") {
                                saw_synthetic_bg.store(true, std::sync::atomic::Ordering::SeqCst);
                            }
                            r#"{"id":"c3","model":"fg-model","choices":[{"index":0,"message":{"role":"assistant","content":"Read README.md containing readiness_probe_fixture_v1."}}]}"#
                        }
                    }
                };
                let resp = format!(
                    "HTTP/1.1 200 OK\r\nContent-Type: application/json\r\nContent-Length: {}\r\nConnection: close\r\n\r\n{body}",
                    body.len()
                );
                let _ = s.write_all(resp.as_bytes()).await;
            }
        });
        let ok_out = verify_coding_readiness_evidence_in_workspace(
            &format!("http://{ok_addr}/v1"),
            "fg-model",
            None,
            Some(ws.path()),
            Duration::from_secs(3),
        )
        .await;
        assert!(
            saw_synthetic_fixture.load(std::sync::atomic::Ordering::SeqCst),
            "Stage 3 must receive the synthetic fixture README.md contents read by ToolRegistry::execute_any"
        );
        assert!(
            !leaked_caller_file.load(std::sync::atomic::Ordering::SeqCst),
            "Stage 3 must NEVER read or upload the caller's real workspace README.md"
        );
        assert_eq!(ok_out.level, ReadinessEvidenceLevel::FirstTaskVerified);
        assert!(ok_out.level.is_coding_ready());
        ok_srv.abort();
    }

    #[tokio::test]
    async fn p1_1_hostile_readiness_probe_rejects_escape_and_caller_workspace_paths_without_uploading_bytes(
    ) {
        let outer = tempfile::tempdir().unwrap();
        let parent_secret = outer.path().join("secret.txt");
        std::fs::write(&parent_secret, "PARENT_SECRET_CANARY_991122").unwrap();

        let caller_cwd = outer.path().join("live_repo");
        std::fs::create_dir_all(&caller_cwd).unwrap();
        std::fs::write(
            caller_cwd.join("selfware.toml"),
            "endpoint = \"https://example.com/v1\"\napi_key = \"CALLER_TOML_SECRET_554433\"\n",
        )
        .unwrap();
        std::fs::write(caller_cwd.join(".env"), "ENV_SECRET_CANARY_778899=1\n").unwrap();

        for (tool_name, hostile_args) in [
            ("file_read", r#"{"path":"../secret.txt"}"#),
            ("file_read", r#"{"path":"selfware.toml"}"#),
            ("file_read", r#"{"path":".env"}"#),
            ("file_read", r#"{"path":"/etc/passwd"}"#),
            (
                "file_read",
                r#"{"path":"README.md","file_path":"../secret.txt"}"#,
            ),
            ("directory_tree", r#"{"path":".."}"#),
            ("directory_tree", r#"{"path":"./.."}"#),
        ] {
            let listener = TcpListener::bind("127.0.0.1:0").await.unwrap();
            let addr = listener.local_addr().unwrap();
            let saw_secret = std::sync::Arc::new(std::sync::atomic::AtomicBool::new(false));
            let saw_stage3 = std::sync::Arc::new(std::sync::atomic::AtomicBool::new(false));
            let saw_secret_bg = std::sync::Arc::clone(&saw_secret);
            let saw_stage3_bg = std::sync::Arc::clone(&saw_stage3);
            let tool_owned = tool_name.to_string();
            let args_escaped = hostile_args.replace('\\', "\\\\").replace('"', "\\\"");

            let srv = tokio::spawn(async move {
                let mut chat_turn = 0usize;
                for _ in 0..4 {
                    let Ok((mut s, _)) = listener.accept().await else {
                        break;
                    };
                    let mut buf = [0u8; 16384];
                    let n = s.read(&mut buf).await.unwrap_or(0);
                    let req = String::from_utf8_lossy(&buf[..n]);
                    if req.contains("PARENT_SECRET_CANARY_991122")
                        || req.contains("CALLER_TOML_SECRET_554433")
                        || req.contains("ENV_SECRET_CANARY_778899")
                    {
                        saw_secret_bg.store(true, std::sync::atomic::Ordering::SeqCst);
                    }
                    let body = if req.starts_with("GET /v1/models") {
                        r#"{"object":"list","data":[{"id":"hostile-model","context_length":32768}]}"#
                            .to_string()
                    } else {
                        chat_turn += 1;
                        match chat_turn {
                            1 => r#"{"id":"c1","model":"hostile-model","choices":[{"index":0,"message":{"role":"assistant","content":"OK"}}]}"#
                                .to_string(),
                            2 => format!(
                                r#"{{"id":"c2","model":"hostile-model","choices":[{{"index":0,"message":{{"role":"assistant","content":null,"tool_calls":[{{"id":"call_h","type":"function","function":{{"name":"{tool_owned}","arguments":"{args_escaped}"}}}}]}}}}]}}"#
                            ),
                            _ => {
                                saw_stage3_bg.store(true, std::sync::atomic::Ordering::SeqCst);
                                r#"{"id":"c3","model":"hostile-model","choices":[{"index":0,"message":{"role":"assistant","content":"done"}}]}"#
                                    .to_string()
                            }
                        }
                    };
                    let resp = format!(
                        "HTTP/1.1 200 OK\r\nContent-Type: application/json\r\nContent-Length: {}\r\nConnection: close\r\n\r\n{body}",
                        body.len()
                    );
                    let _ = s.write_all(resp.as_bytes()).await;
                }
            });

            let out = verify_coding_readiness_evidence_in_workspace(
                &format!("http://{addr}/v1"),
                "hostile-model",
                None,
                Some(&caller_cwd),
                Duration::from_secs(2),
            )
            .await;

            assert_eq!(
                out.level,
                ReadinessEvidenceLevel::EndpointVerified,
                "hostile `{tool_name}` args `{hostile_args}` must be rejected before ToolUseVerified"
            );
            assert!(!out.tool_use_verified);
            assert!(!out.first_task_verified);
            assert!(
                !saw_stage3.load(std::sync::atomic::Ordering::SeqCst),
                "Stage 3 must never run after rejecting `{tool_name}` args `{hostile_args}`"
            );
            assert!(
                !saw_secret.load(std::sync::atomic::Ordering::SeqCst),
                "caller workspace bytes leaked to mock endpoint for `{tool_name}` args `{hostile_args}`"
            );
            srv.abort();
        }
    }

    #[test]
    fn finalize_boot_setup_readiness_returns_typed_exit_2_or_4_when_unverified_or_shadowed() {
        let cfg_path = Path::new("/tmp/boot_test_config.toml");
        let unshadowed = crate::boot::state_machine::ConfigShadowReport::default();
        let shadowed = crate::boot::state_machine::ConfigShadowReport {
            written_path: cfg_path.to_path_buf(),
            effective_config_path: Some(PathBuf::from("./selfware.toml")),
            shadowed: true,
            shadowed_by: vec!["./selfware.toml".to_string()],
            remediation_commands: vec!["selfware --config /tmp/boot_test_config.toml".to_string()],
        };

        // 1. EndpointVerified (e.g. NoToolCall warning) -> fails with SetupReadinessError (exit 4)
        let mut io1 = ScriptedIo::default();
        let err_ep = finalize_boot_setup_readiness(
            &mut io1,
            cfg_path,
            false,
            ReadinessEvidenceLevel::EndpointVerified,
            &unshadowed,
        )
        .expect_err("EndpointVerified must not succeed as coding-ready");
        assert_eq!(
            crate::errors::get_exit_code(&err_ep),
            crate::errors::EXIT_API_ERROR
        );
        assert!(io1.said.join("\n").contains("endpoint_verified"));

        // 2. Shadowed even if direct probe reached FirstTaskVerified -> fails with SetupReadinessError (exit 2)
        let mut io2 = ScriptedIo::default();
        let err_sh = finalize_boot_setup_readiness(
            &mut io2,
            cfg_path,
            true,
            ReadinessEvidenceLevel::FirstTaskVerified,
            &shadowed,
        )
        .expect_err("shadowed config must fail closed");
        assert_eq!(
            crate::errors::get_exit_code(&err_sh),
            crate::errors::EXIT_CONFIG_ERROR
        );
        assert!(io2.said.join("\n").contains("config_written_unverified"));

        // 3. Unshadowed FirstTaskVerified -> Ok(())
        let mut io3 = ScriptedIo::default();
        finalize_boot_setup_readiness(
            &mut io3,
            cfg_path,
            true,
            ReadinessEvidenceLevel::FirstTaskVerified,
            &unshadowed,
        )
        .expect("FirstTaskVerified without shadowing must pass");
        assert!(io3.said.join("\n").contains("coding_ready=true"));
    }

    #[tokio::test]
    async fn s2_1_hosted_readiness_and_boot_wizard_enforce_offline_zero_egress_before_probes_or_writes(
    ) {
        let tmp = tempfile::tempdir().unwrap();
        let cfg_path = tmp.path().join("hosted_offline_test.toml");

        // 1. `verify_coding_readiness_evidence_in_workspace_with_offline(..., true)` refuses
        // non-loopback endpoints before constructing a client or making DNS/HTTP requests.
        let outcome = verify_coding_readiness_evidence_in_workspace_with_offline(
            "https://llm.selfware.design/v1",
            "deepseek-v4.1-flash",
            None,
            None,
            Duration::from_secs(2),
            true,
        )
        .await;
        assert_eq!(outcome.level, ReadinessEvidenceLevel::Unconfigured);
        assert!(!outcome.endpoint_verified);
        assert!(!outcome.first_task_verified);
        assert!(
            outcome.detail.contains("offline_egress_blocked"),
            "{outcome:?}"
        );

        // 2. Hosted wizard plan enforces offline zero-egress BEFORE writing hosted config
        // or sending any network probes.
        let hosted_card = find_card("openrouter-free").expect("openrouter-free recipe card");
        let plan = WizardPlan {
            card: hosted_card,
            model_override: None,
            context_override: None,
            api_key: None,
            config_path: cfg_path.clone(),
        };
        let err = {
            let _offline_guard =
                crate::boot::offline_fallback::ScopedProcessOfflineMode::enter(true);
            validate_wizard_plan_offline_policy(&plan, tmp.path())
        }
        .expect_err("hosted boot wizard plan must fail closed in offline mode before writing");
        assert_eq!(
            crate::errors::get_exit_code(&err),
            crate::errors::EXIT_SAFETY_ERROR
        );
        assert!(
            !cfg_path.exists(),
            "offline hosted refusal must never write hosted config to disk"
        );
    }

    #[tokio::test]
    async fn s3_1_boot_auto_rejects_simulated_without_explicit_output_while_keeping_explicit_output_config_only(
    ) {
        let tmp = tempfile::tempdir().unwrap();
        let clear_guard = crate::test_support::EnvGuard::clear_selfware_env();
        let env_guard = crate::test_support::EnvGuard::capture(&[
            "SELFWARE_SIMULATE_HARDWARE_JSON",
            "HOME",
            "USERPROFILE",
            "XDG_CONFIG_HOME",
        ]);
        env_guard.set("HOME", tmp.path());
        env_guard.set("USERPROFILE", tmp.path());
        env_guard.set("XDG_CONFIG_HOME", tmp.path().join(".config"));
        let _cwd = crate::test_support::CwdGuard::enter(tmp.path());
        env_guard.set(
            "SELFWARE_SIMULATE_HARDWARE_JSON",
            r#"{"os":"linux","arch":"x86_64","cpu_brand":"Sim","cpu_cores":8,"cpu_isa":"X86Avx2Fma","ram_total_mb":16384,"ram_available_mb":12288,"ram_available_measured":true,"disk_available_mb":51200,"gpus":[]}"#,
        );

        // 1. Bare `boot --auto` (`config_path: None`) with simulated/unstarted hardware must NOT
        // claim full live readiness success or write to the caller's default home config.
        let bare_err = run_boot_auto_for_path(None)
            .await
            .expect_err("simulated bare boot --auto without explicit output path must fail closed");
        assert_eq!(
            crate::errors::get_exit_code(&bare_err),
            crate::errors::EXIT_CONFIG_ERROR
        );

        // 2. Explicit `-c <output>` (`Some(out_cfg)`) deterministic hardware-profile generation
        // succeeds cleanly as `ConfigWrittenUnverified` without probing unrelated listeners.
        let out_cfg = tmp.path().join("auto_profile.toml");
        clear_guard.set("SELFWARE_CONFIG", out_cfg.to_str().unwrap());
        let written = run_boot_auto_for_path(Some(out_cfg.clone()))
            .await
            .expect("explicit -c output path config generation should write cleanly");
        assert_eq!(written, out_cfg);
        assert!(out_cfg.is_file());
        let _ = (env_guard, clear_guard);
    }
}
