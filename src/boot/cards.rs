//! Recipe cards: known-correct config templates for the `selfware boot`
//! recovery assistant.
//!
//! A raw tiny model hallucinates configs (wrong endpoints, invalid TOML,
//! dangerous `allowed_paths = ["*"]`), so the boot path is DETERMINISTIC:
//! every config `boot` emits is rendered from one of these cards, never from
//! model output.

use anyhow::{bail, Result};

use crate::cli::init_wizard::toml_quote;

/// A known-good backend configuration, verified against a live endpoint.
pub struct RecipeCard {
    /// Lookup name (`selfware boot` recommends cards by this name).
    pub name: &'static str,
    /// OpenAI-compatible base URL (ends in `/v1`).
    pub endpoint: &'static str,
    /// Served model id. Empty means "detect from the server's `/v1/models`"
    /// (vLLM/SGLang/LM Studio serve whatever the user loaded).
    pub model: &'static str,
    /// Per-response output budget.
    pub max_tokens: usize,
    /// Context window. For server-detected cards this is the fallback used
    /// when the server does not report one.
    pub context_length: usize,
    /// Emit `[agent] native_function_calling`.
    pub native_function_calling: bool,
    /// Sampling temperature written into the config.
    pub temperature: f32,
    /// Free-text context shown during the wizard.
    pub notes: &'static str,
    /// One-line troubleshooting hint shown when `llm-doctor` fails on this card.
    pub hint: &'static str,
}

/// Every card `selfware boot` can recommend. Order is the recommendation
/// order shown in the wizard.
pub const CARDS: &[RecipeCard] = &[
    RecipeCard {
        name: "openrouter-free",
        endpoint: "https://openrouter.ai/api/v1",
        model: "nvidia/nemotron-3-ultra-550b-a55b:free",
        max_tokens: 65_536,
        context_length: 1_000_000,
        native_function_calling: true,
        temperature: 1.0,
        notes: "Free OpenRouter slug with a 1M-token window; needs an OpenRouter API key.",
        hint: "The free tier rate-limits: a 429 means wait a minute and retry, or switch to the paid slug (drop the `:free` suffix).",
    },
    RecipeCard {
        name: "openrouter-inkling",
        endpoint: "https://openrouter.ai/api/v1",
        model: "thinkingmachines/inkling:free",
        max_tokens: 262_144,
        context_length: 1_000_000,
        native_function_calling: true,
        temperature: 1.0,
        notes: "Free OpenRouter slug with a very large output budget (256k max_tokens).",
        hint: "The free tier rate-limits: a 429 means wait a minute and retry, or switch to the paid slug (drop the `:free` suffix).",
    },
    RecipeCard {
        name: "ollama",
        endpoint: "http://localhost:11434/v1",
        model: "qwen3",
        max_tokens: 8_192,
        context_length: 32_768,
        native_function_calling: true,
        temperature: 0.7,
        notes: "Local Ollama server. `model` must match a tag you have pulled (`ollama list`).",
        hint: "Check `ollama list` for the exact served tag and that `ollama serve` is running; Ollama defaults to a small num_ctx, raise it if you need the full window.",
    },
    RecipeCard {
        name: "vllm",
        endpoint: "http://localhost:8000/v1",
        model: "",
        max_tokens: 8_192,
        context_length: 32_768,
        native_function_calling: true,
        temperature: 0.7,
        notes: "Local vLLM/SGLang server. `model` is whatever `/v1/models` reports; `context_length` should match the server's `--max-model-len`.",
        hint: "Ask the server what it serves: `curl localhost:8000/v1/models`. context_length must match the server's --max-model-len.",
    },
    RecipeCard {
        name: "lmstudio",
        endpoint: "http://localhost:1234/v1",
        model: "",
        max_tokens: 8_192,
        context_length: 32_768,
        native_function_calling: true,
        temperature: 0.7,
        notes: "Local LM Studio server. `model` is whatever `/v1/models` reports (the loaded model).",
        hint: "In LM Studio start the local server (Developer tab) and load a model; context_length should match the context slider.",
    },
    RecipeCard {
        name: "selfware-design",
        endpoint: "https://llm.selfware.design/v1",
        model: "deepseek-v4.1-flash",
        max_tokens: 65_536,
        context_length: 1_048_576,
        native_function_calling: false,
        temperature: 0.6,
        notes: "Official Selfware Cloud endpoint (deepseek-v4.1-flash, 1M context window).",
        hint: "Verify network access to https://llm.selfware.design/v1/models with `selfware llm-doctor`.",
    },
    RecipeCard {
        name: "local-mlx",
        endpoint: "http://127.0.0.1:8080/v1",
        model: "",
        max_tokens: 8_192,
        context_length: 32_768,
        native_function_calling: true,
        temperature: 0.7,
        notes: "Local Apple Silicon MLX server (`mlx_lm.server --model <hf-repo> --port 8080`). `model` is detected from `/v1/models`.",
        hint: "Start `mlx_lm.server --model mlx-community/Qwen3-8B-4bit --port 8080` and verify `curl http://127.0.0.1:8080/v1/models`.",
    },
    RecipeCard {
        name: "local-bundled",
        endpoint: "http://127.0.0.1:8787/v1",
        model: "boot-assistant",
        max_tokens: 4_096,
        context_length: 32_768,
        native_function_calling: true,
        temperature: 0.1,
        notes: "Built-in pure-Rust in-process engine (Metal / CUDA / AMD HIP / CPU SIMD + FlashAttention-2 + TurboQuant K4V2 4.74x compressed KV cache + prefix cache) running functiongemma-270m-it-UD-Q6_K_XL.gguf on 127.0.0.1:8787 (~430 MiB RSS, 273 MB weights, 32k context) with zero external binaries required.",
        hint: "Runs directly in-process via Selfware's pure-Rust engine (no external llama-server required; set SELFWARE_USE_LLAMA_SERVER=1 to opt into external llama-server) and verify with `selfware boot --check`.",
    },
    RecipeCard {
        name: "local-functiongemma-270m",
        endpoint: "http://127.0.0.1:8787/v1",
        model: "functiongemma-270m-it-UD-Q6_K_XL.gguf",
        max_tokens: 4_096,
        context_length: 32_768,
        native_function_calling: true,
        temperature: 0.1,
        notes: "Google FunctionGemma 270M IT (unsloth/functiongemma-270m-it-GGUF, 273 MB, 32k context, ~430 MiB RSS) on Selfware's built-in pure-Rust in-process engine (Metal / CUDA / AMD HIP / CPU SIMD + FlashAttention-2 + TurboQuant K4V2 4.74x compressed KV + prefix cache) at 127.0.0.1:8787.",
        hint: "Runs in-process via Selfware's built-in pure-Rust engine (optional external llama-server via SELFWARE_USE_LLAMA_SERVER=1); run `selfware boot --check`.",
    },
    RecipeCard {
        name: "local-lfm3-1gb",
        endpoint: "http://127.0.0.1:8787/v1",
        model: "lfm3-1.7b-gsq-1gb",
        max_tokens: 8_192,
        context_length: 65_536,
        native_function_calling: true,
        temperature: 0.1,
        notes: "1GB pure-Rust in-process runner (kaitchup/LFM3-1.7B-GSQ-GGUF LFM3-1.7B-GSQ-1GB-IQ4_XS_RCO.gguf on 127.0.0.1:8787 — Metal / CUDA / AMD HIP / CPU SIMD + FlashAttention-2 + TurboQuant K4V2 4.74x compressed KV + prefix cache, 64k/128k/256k context).",
        hint: "Runs directly in-process via Selfware's built-in pure-Rust engine (no external llama-server required); verify with `selfware boot --check`.",
    },
    RecipeCard {
        name: "local-lfm3-slq",
        endpoint: "http://127.0.0.1:8787/v1",
        model: "lfm3-1.7b-gsq-slq",
        max_tokens: 8_192,
        context_length: 65_536,
        native_function_calling: true,
        temperature: 0.1,
        notes: "1.58GB SLQ+GSQ pure-Rust in-process runner (kaitchup/LFM3-1.7B-GSQ-GGUF LFM3-1.7B-GSQ-Q6_K_SLQ.gguf on 127.0.0.1:8787 — Metal / CUDA / AMD HIP / CPU SIMD + FlashAttention-2 + GSQ-Q4 3.05x salient compressed KV + prefix cache, 64k/128k/256k context).",
        hint: "Runs directly in-process via Selfware's built-in pure-Rust engine (no external llama-server required); verify with `selfware boot --check`.",
    },
    RecipeCard {
        name: "local-lfm3-slq-128k",
        endpoint: "http://127.0.0.1:8787/v1",
        model: "lfm3-1.7b-gsq-slq",
        max_tokens: 16_384,
        context_length: 131_072,
        native_function_calling: true,
        temperature: 0.1,
        notes: "LFM3-1.7B SLQ+GSQ with expanded 128k (131,072) context on Selfware's pure-Rust engine using GSQ-Q4 (top-2 FP16 salient outlier + FWHT 4-bit, 3.05x smaller than F16) compressed KV cache.",
        hint: "Runs directly in-process via Selfware's built-in pure-Rust engine with GSQ-Q4 compressed KV; verify with `selfware boot --check`.",
    },
    RecipeCard {
        name: "local-lfm3-slq-256k",
        endpoint: "http://127.0.0.1:8787/v1",
        model: "lfm3-1.7b-gsq-slq",
        max_tokens: 16_384,
        context_length: 262_144,
        native_function_calling: true,
        temperature: 0.1,
        notes: "LFM3-1.7B SLQ+GSQ with full 256k (262,144) native context on Selfware's pure-Rust engine using TurboQuant K4V2 (4.74x smaller than F16) compressed KV cache.",
        hint: "Runs directly in-process via Selfware's built-in pure-Rust engine with TurboQuant K4V2 compressed KV; verify with `selfware boot --check`.",
    },
    RecipeCard {
        name: "local-lfm3-64k",
        endpoint: "http://127.0.0.1:8787/v1",
        model: "lfm3-1.7b-gsq-64k",
        max_tokens: 8_192,
        context_length: 65_536,
        native_function_calling: true,
        temperature: 0.1,
        notes: "LFM3-1.7B-GSQ 1GB with 64k (65,536) context on Selfware's built-in pure-Rust in-process engine (Metal / CUDA / AMD HIP / CPU SIMD + FlashAttention-2 + TurboQuant K4V2 4.74x compressed KV + prefix cache, ~1.28 GiB RSS).",
        hint: "Runs directly in-process via Selfware's built-in pure-Rust engine (set SELFWARE_KV_PRECISION=turboquant or gsq); verify with `selfware boot --check`.",
    },
    RecipeCard {
        name: "local-lfm3-128k",
        endpoint: "http://127.0.0.1:8787/v1",
        model: "lfm3-1.7b-gsq-128k",
        max_tokens: 16_384,
        context_length: 131_072,
        native_function_calling: true,
        temperature: 0.1,
        notes: "LFM3-1.7B-GSQ 1GB with 128k (131,072) context on Selfware's built-in pure-Rust in-process engine (Metal / CUDA / AMD HIP / CPU SIMD + FlashAttention-2 + TurboQuant K4V2 4.74x compressed KV + prefix cache, ~1.48 GiB RSS).",
        hint: "Runs directly in-process via Selfware's built-in pure-Rust engine (set SELFWARE_KV_PRECISION=turboquant or gsq); verify with `selfware boot --check`.",
    },
    RecipeCard {
        name: "local-lfm3-256k",
        endpoint: "http://127.0.0.1:8787/v1",
        model: "lfm3-1.7b-gsq-256k",
        max_tokens: 16_384,
        context_length: 262_144,
        native_function_calling: true,
        temperature: 0.1,
        notes: "LFM3-1.7B-GSQ 1GB with full 256k (262,144) native context on Selfware's built-in pure-Rust in-process engine (Metal / CUDA / AMD HIP / CPU SIMD + FlashAttention-2 + TurboQuant Q2 7.11x compressed KV + prefix cache, ~1.72 GiB RSS).",
        hint: "Runs directly in-process via Selfware's built-in pure-Rust engine with TurboQuant 2-bit Lloyd-Max KV compression; verify with `selfware boot --check`.",
    },
    RecipeCard {
        name: "local-lfm3-omni-looped-128k",
        endpoint: "http://127.0.0.1:8787/v1",
        model: "lfm3-omni-2b-looped-latent",
        max_tokens: 16_384,
        context_length: 128_000,
        native_function_calling: true,
        temperature: 0.1,
        notes: "LFM3-Omni-2B-Looped-Latent v2.1 (i1-IQ4_XS, 1.42 GiB, 128k ctx) on Selfware's built-in pure-Rust in-process engine (TurboQuant K4V2 compressed KV + SafetyChecker containment; behavior-gated on >= 4 GiB hosts).",
        hint: "Requires SafetyChecker containment or passing `selfware models test --honeypot` before raw auto-promotion; verify with `selfware models test --model lfm3-looped --honeypot`.",
    },
    RecipeCard {
        name: "local-bonsai-27b",
        endpoint: "http://127.0.0.1:8787/v1",
        model: "ternary-bonsai-2.5-27b-ptq1",
        max_tokens: 16_384,
        context_length: 32_768,
        native_function_calling: true,
        temperature: 1.0,
        notes: "PrismML Ternary-Bonsai-2.5-27B (PTQ1_0, 5.58 GiB) on Selfware's built-in pure-Rust in-process engine (Metal / CUDA / AMD HIP / CPU SIMD + FlashAttention-2 + GSQ-Q4 3.05x salient compressed KV + prefix cache, <8 GiB VRAM/RSS dense 27B coder).",
        hint: "Runs in-process via Selfware's built-in pure-Rust engine (optional PrismML llama.cpp auto-fetched on first run when SELFWARE_USE_LLAMA_SERVER=1; inspect via `selfware engine plan ternary-bonsai-2.5-27b-ptq1`) and needs >= 8 GiB VRAM or >= 12 GiB unified RAM.",
    },
    RecipeCard {
        name: "local-bonsai-64k",
        endpoint: "http://127.0.0.1:8787/v1",
        model: "ternary-bonsai-2.5-27b-ptq1",
        max_tokens: 16_384,
        context_length: 65_536,
        native_function_calling: true,
        temperature: 1.0,
        notes: "PrismML Ternary-Bonsai-2.5-27B (PTQ1_0, 5.58 GiB) with expanded 64k (65,536) context via TurboQuant K4V2 (4.74x smaller than F16) compressed KV cache fitting under 8 GiB VRAM/RSS.",
        hint: "Runs in-process via Selfware's built-in pure-Rust engine with TurboQuant K4V2 compressed KV; inspect via `selfware engine plan ternary-bonsai-2.5-27b-ptq1`.",
    },
    RecipeCard {
        name: "local-bonsai-128k",
        endpoint: "http://127.0.0.1:8787/v1",
        model: "ternary-bonsai-2.5-27b-ptq1",
        max_tokens: 16_384,
        context_length: 131_072,
        native_function_calling: true,
        temperature: 1.0,
        notes: "PrismML Ternary-Bonsai-2.5-27B (PTQ1_0, 5.58 GiB) with expanded 128k (131,072) context via TurboQuant K4V2 (4.74x smaller than F16) compressed KV cache.",
        hint: "Runs in-process via Selfware's built-in pure-Rust engine with TurboQuant K4V2 compressed KV and needs >= 10 GiB VRAM or >= 12 GiB unified RAM.",
    },
    RecipeCard {
        name: "local-inkling-2-mini",
        endpoint: "http://127.0.0.1:8787/v1",
        model: "inkling-2-mini-gsq-rco-q2k-xl",
        max_tokens: 16_384,
        context_length: 32_768,
        native_function_calling: true,
        temperature: 1.0,
        notes: "ISTA-DASLab Inkling-2-Mini GSQ-RCO (Q2_K_XL, 9.12 GiB) on Selfware's built-in pure-Rust in-process engine (Metal / CUDA / AMD HIP / CPU SIMD + FlashAttention-2 + GSQ-Q4 3.05x salient compressed KV + bounded SWA + prefix cache, 12+ GiB VRAM / 16+ GiB unified RAM).",
        hint: "Runs in-process via Selfware's built-in pure-Rust engine (optional external llama.cpp/Strata via SELFWARE_USE_LLAMA_SERVER=1) and needs >= 12 GiB VRAM or >= 16 GiB unified RAM; run `selfware engine plan inkling-2-mini-gsq-rco-q2k-xl`.",
    },
    RecipeCard {
        name: "local-inkling-64k",
        endpoint: "http://127.0.0.1:8787/v1",
        model: "inkling-2-mini-gsq-rco-q2k-xl",
        max_tokens: 16_384,
        context_length: 65_536,
        native_function_calling: true,
        temperature: 1.0,
        notes: "ISTA-DASLab Inkling-2-Mini GSQ-RCO (Q2_K_XL, 9.12 GiB) with expanded 64k (65,536) context via GSQ-Q4 salient compressed KV + bounded SWA.",
        hint: "Runs in-process via Selfware's built-in pure-Rust engine with GSQ-Q4 compressed KV; run `selfware engine plan inkling-2-mini-gsq-rco-q2k-xl`.",
    },
    RecipeCard {
        name: "local-inkling-128k",
        endpoint: "http://127.0.0.1:8787/v1",
        model: "inkling-2-mini-gsq-rco-q2k-xl",
        max_tokens: 16_384,
        context_length: 131_072,
        native_function_calling: true,
        temperature: 1.0,
        notes: "ISTA-DASLab Inkling-2-Mini GSQ-RCO (Q2_K_XL, 9.12 GiB) with full 128k (131,072) native context via TurboQuant K4V2 (4.74x smaller than F16) compressed KV + bounded SWA.",
        hint: "Runs in-process via Selfware's built-in pure-Rust engine with TurboQuant K4V2 compressed KV; run `selfware engine plan inkling-2-mini-gsq-rco-q2k-xl`.",
    },
];

/// Look up a card by its exact name.
pub fn find_card(name: &str) -> Option<&'static RecipeCard> {
    CARDS.iter().find(|c| c.name == name)
}

impl RecipeCard {
    /// Whether this card's model id must come from the server (or the user)
    /// rather than the card itself.
    pub fn needs_model_detection(&self) -> bool {
        self.model.is_empty()
    }

    /// Whether this card omits hardcoded `temperature` and
    /// `agent.native_function_calling` TOML keys so `Config::load` applies the
    /// built-in `model_profiles` defaults with `[profile: ...]` provenance.
    pub fn delegates_sampling_to_model_profile(&self) -> bool {
        self.name == "selfware-design"
    }

    /// Render the config body for this card. `model_override` /
    /// `context_override` replace the card values (server-detected or
    /// user-entered); a card with an empty `model` REQUIRES an override.
    ///
    /// The emitted body is exactly what `Config::load` will parse — callers
    /// must run it through [`crate::config::Config::validate_generated_toml`]
    /// before writing (done by the wizard's emit step).
    pub fn render_config(
        &self,
        model_override: Option<&str>,
        context_override: Option<usize>,
    ) -> Result<String> {
        let model = model_override.unwrap_or(self.model);
        if model.trim().is_empty() {
            bail!(
                "recipe card '{}' has no built-in model id — detect it from the server or ask the user",
                self.name
            );
        }
        let context_length = context_override.unwrap_or(self.context_length);
        if self.delegates_sampling_to_model_profile() {
            return Ok(format!(
                r#"# Selfware configuration — written by `selfware boot`
# Recipe card: {name}
# {notes}
# Troubleshooting: {hint}

endpoint = {endpoint}
model = {model}
max_tokens = {max_tokens}
context_length = {context_length}

[safety]
allowed_paths = ["./**"]
"#,
                name = self.name,
                notes = self.notes,
                hint = self.hint,
                endpoint = toml_quote(self.endpoint),
                model = toml_quote(model.trim()),
                max_tokens = self.max_tokens,
                context_length = context_length,
            ));
        }
        Ok(format!(
            r#"# Selfware configuration — written by `selfware boot`
# Recipe card: {name}
# {notes}
# Troubleshooting: {hint}

endpoint = {endpoint}
model = {model}
max_tokens = {max_tokens}
context_length = {context_length}
temperature = {temperature}

[agent]
native_function_calling = {native_fc}

[safety]
allowed_paths = ["./**"]
"#,
            name = self.name,
            notes = self.notes,
            hint = self.hint,
            endpoint = toml_quote(self.endpoint),
            model = toml_quote(model.trim()),
            max_tokens = self.max_tokens,
            context_length = context_length,
            temperature = self.temperature,
            native_fc = self.native_function_calling,
        ))
    }
}

#[cfg(test)]
#[path = "../../tests/unit/boot/cards_test.rs"]
mod tests;
