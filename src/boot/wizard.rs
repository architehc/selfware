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

/// Merge an existing config's `[safety]` table (preserving `allowed_paths`,
/// `denied_paths`, `protected_branches`, etc.) into a newly rendered TOML body
/// so model/endpoint updates never silently drop user-configured folder grants.
pub fn merge_preserved_safety_section(existing_toml: &str, rendered_toml: &str) -> Result<String> {
    let Ok(existing_val) = toml::from_str::<toml::Value>(existing_toml) else {
        return Ok(rendered_toml.to_string());
    };
    let Some(existing_safety) = existing_val.get("safety").and_then(|v| v.as_table()) else {
        return Ok(rendered_toml.to_string());
    };
    let mut rendered_val: toml::Value = toml::from_str(rendered_toml)
        .context("parsing rendered config TOML while merging [safety]")?;
    let Some(rendered_table) = rendered_val.as_table_mut() else {
        return Ok(rendered_toml.to_string());
    };
    let safety_entry = rendered_table
        .entry("safety".to_string())
        .or_insert_with(|| toml::Value::Table(toml::map::Map::new()));
    if let Some(safety_table) = safety_entry.as_table_mut() {
        for (k, v) in existing_safety {
            safety_table.insert(k.clone(), v.clone());
        }
    }
    toml::to_string_pretty(&rendered_val).context("serializing merged config TOML")
}

/// Validate, optionally preserve existing `[safety]` settings (`allowed_paths`),
/// refuse symlinks, write atomically (`0o600`), and register trust only when
/// `trust_confirmed` is `true`.
pub fn write_validated_config_atomically_with_trust(
    config_path: &Path,
    body: &str,
    preserve_existing_safety: bool,
    trust_confirmed: bool,
) -> Result<PathBuf> {
    crate::boot::model::validate_safe_host_target_path(config_path)?;
    if let Ok(meta) = std::fs::symlink_metadata(config_path) {
        if meta.file_type().is_symlink() {
            bail!(
                "refusing to write config through symlink at {}",
                config_path.display()
            );
        }
    }
    let final_body = if preserve_existing_safety {
        if let Ok(meta) = std::fs::symlink_metadata(config_path) {
            if meta.file_type().is_file() && meta.len() <= 1024 * 1024 {
                if let Ok(existing) = std::fs::read_to_string(config_path) {
                    merge_preserved_safety_section(&existing, body)?
                } else {
                    body.to_string()
                }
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

/// Render, validate, and write the plan's config. The body is validated the
/// way the loader would (`Config::validate_generated_toml`) BEFORE it touches
/// disk, so boot can never persist a config selfware rejects. Parent
/// directories are created as needed.
pub fn emit_config(plan: &WizardPlan) -> Result<PathBuf> {
    let body = plan
        .card
        .render_config(plan.model_override.as_deref(), plan.context_override)?;
    let existed_before = std::fs::symlink_metadata(&plan.config_path).is_ok();
    let trust_confirmed =
        !existed_before || crate::config::trust::is_config_trusted(&plan.config_path);
    write_validated_config_atomically_with_trust(&plan.config_path, &body, true, trust_confirmed)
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
    let model = body.get("data")?.as_array()?.first()?;
    if crate::boot::model::is_stub_json_value(model) {
        return None;
    }
    let id = model.get("id")?.as_str()?.to_string();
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

/// Load the config boot just wrote and run the full doctor against it. An
/// unreachable endpoint surfaces as an `Err` from the doctor inner loop —
/// fold that into a failed outcome (the wizard reports, it doesn't crash).
async fn doctor_for_path(path: &Path) -> Result<DoctorOutcome> {
    let mut config = crate::config::Config::load(Some(path.to_string_lossy().as_ref()))
        .context("loading the config boot just wrote")?;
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
                    return Ok(DoctorOutcome {
                        ok: false,
                        failing_checks: vec![
                            "local-bundled server: active listener is non-neural StubHarness (EngineKind::StubHarness), not a neural inference engine".to_string(),
                        ],
                    });
                }
                config.endpoint = base_url;
            }
            Err(e) => {
                return Ok(DoctorOutcome {
                    ok: false,
                    failing_checks: vec![format!("local-bundled server: {:#}", e)],
                });
            }
        }
    }
    match crate::llm_doctor::run_llm_doctor_report(&config).await {
        Ok(report) => {
            let connection_failed = matches!(
                report.connection_test.as_ref().map(|c| &c.status),
                Some(crate::llm_doctor::CheckOutcome::Fail)
            );
            let failing_checks = report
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
            Ok(DoctorOutcome {
                ok: !report.had_failures && !connection_failed,
                failing_checks,
            })
        }
        Err(e) => Ok(DoctorOutcome {
            ok: false,
            failing_checks: vec![format!("{:#}", e)],
        }),
    }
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

/// `selfware boot --auto`: probe host PC capabilities, consult local
/// FunctionGemma 270M in-process (when available, falling back cleanly to the
/// deterministic hardware profiler), pick the best verified recipe card that
/// passes RAM & disk readiness, write and validate the TOML atomically, and
/// verify readiness honestly (`AGENTS.md` Rule 3).
pub async fn run_boot_auto_for_path(config_path: Option<PathBuf>) -> Result<PathBuf> {
    let boot_dir = crate::boot::model::boot_dir();
    let env = crate::boot::chat::probe_boot_chat_environment(&boot_dir);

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
    let fg_can_boot = !env.hw.simulated
        && (fg_cached
            || env.hw.can_fit_cohort_model(
                crate::boot::model::SHIPPED_BOOT_MODEL_ID,
                ONBOARDING_ADVISORY_CTX,
            ));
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

    let plan = build_auto_wizard_plan(&env, config_path);
    let existed_before = std::fs::symlink_metadata(&plan.config_path).is_ok();
    let written = emit_config(&plan)?;
    println!();
    println!(
        "  Selected verified recipe card `{}` -> {} (model: {}, ctx: {})",
        plan.card.name, plan.card.endpoint, plan.card.model, plan.card.context_length
    );
    println!("  Validated & wrote config to {}", written.display());
    if existed_before && !crate::config::trust::is_config_trusted(&written) {
        println!(
            "  Note: preserved existing `[safety]` settings without auto-trusting; run `selfware trust` after reviewing `{}` if this is a checkout-local config.",
            written.display()
        );
    }
    println!(
        "  Pure-Rust engine: backend `{}` | recommended KV `{}` (4-bit `RotatedQ4_0` supported)",
        env.capabilities.selected_compute_backend.as_str(),
        env.capabilities.recommended_kv_precision.as_str()
    );

    if env.hw.simulated {
        println!(
            "  Readiness: TOML structurally verified for simulated hardware profile `{}` (live server probe skipped under SELFWARE_SIMULATE_HARDWARE_JSON).",
            plan.card.name
        );
    } else if crate::boot::model::is_boot_server_endpoint(plan.card.endpoint) {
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
        if let Some((spec, pf)) = preflight_ok {
            println!(
                "  Readiness: TOML validated + cached GGUF preflight verified (`{}`, arch `{}`, {:.1} MiB) — run `selfware` to boot in-process or `selfware llm-doctor` for full live probes.",
                spec.file_name,
                pf.architecture,
                spec.size_bytes as f64 / (1024.0 * 1024.0)
            );
        } else {
            println!(
                "  Readiness: TOML structurally verified; weights for `{}` are not yet cached on disk (run `selfware` to download & boot in-process, then verify with `selfware llm-doctor`).",
                plan.card.model
            );
        }
    } else {
        println!(
            "  Readiness: TOML structurally verified for remote card `{}` (set `SELFWARE_API_KEY` if required and verify with `selfware llm-doctor`).",
            plan.card.name
        );
    }

    println!(
        "  Next step: run `selfware guide --models` or `selfware guide --use <slug>` to inspect/upgrade local tiers (`gemma`, `lfm3`, `slq`, `bonsai`, `inkling`), or `selfware guide --tour` for the interactive walkthrough."
    );

    if started_fg_server {
        crate::boot::model::shutdown_native_boot_server_async().await;
        crate::boot::model::shutdown_background_boot_server();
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
pub async fn run_boot_wizard() -> Result<()> {
    run_boot_wizard_for_path(None).await
}

/// Repair an explicitly selected configuration, or use the global default.
pub async fn run_boot_wizard_for_path(config_path: Option<PathBuf>) -> Result<()> {
    // Same fail-fast as `selfware init`: without a terminal every answer is
    // EOF and the wizard would persist an all-defaults config the user never
    // asked for.
    if !std::io::stdin().is_terminal() {
        bail!(
            "`selfware boot` is an interactive wizard and needs a terminal on stdin. \
             Use `selfware boot --auto` for autonomous PC discovery or `selfware boot --check` for a headless self-test."
        );
    }

    maybe_print_cached_functiongemma_advisory().await;

    let (mut io, plan) = interview_off_runtime(StdinIo, detect_served_model).await?;
    let Some(mut plan) = plan else {
        return Ok(());
    };
    if let Some(path) = config_path {
        plan.config_path = path;
    }

    if plan.config_path.exists() {
        let answer = io.ask(&format!(
            "  {} already exists. Overwrite? [y/N]: ",
            plan.config_path.display()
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
    if existed_before && !crate::config::trust::is_config_trusted(&plan.config_path) {
        io.say(&format!(
            "  Note: preserved existing `[safety]` settings without auto-trusting; run `selfware trust` after reviewing `{}` if this is a checkout-local config.",
            plan.config_path.display()
        ));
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

    let doctor = |p: PathBuf| async move { doctor_for_path(&p).await };
    let ok = verify_loop(&mut io, &mut plan, &doctor).await?;
    if !ok {
        bail!("boot: config did not pass llm-doctor — see hints above");
    }
    io.say(
        "  Next step: run `selfware guide --models`, `selfware guide --use <slug>`, or `selfware guide --tour` to explore/upgrade local models.",
    );
    Ok(())
}

#[cfg(test)]
#[path = "../../tests/unit/boot/wizard_test.rs"]
mod tests;
