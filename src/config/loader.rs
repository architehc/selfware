//! Configuration loading, normalization, and UI application.

use anyhow::{bail, Context, Result};
use tracing::warn;

/// Keys valid at the TOP LEVEL of a config file: scalar top-level fields
/// plus section names. Section SUB-keys (e.g. max_iterations under [agent])
/// are intentionally absent so a misplaced sub-key at the top level warns.
const TOP_LEVEL_CONFIG_KEYS: &[&str] = &[
    "endpoint",
    "model",
    "max_tokens",
    "context_length",
    "context_mode",
    "context_fit_ratio",
    "temperature",
    "api_key",
    "execution_mode",
    "safety",
    "agent",
    "yolo",
    "ui",
    "continuous_work",
    "retry",
    "resources",
    "concurrency",
    "evolution",
    "cache",
    "debug",
    "models",
    "extra_body",
    "workloads",
    "qa",
    "mcp",
    "hooks",
    "computer",
    "review",
    "phi",
];

use std::path::PathBuf;

use super::api_key::{
    endpoint_has_userinfo, is_insecure_remote_endpoint, is_keyless_endpoint, is_local_endpoint,
    is_openrouter_endpoint, load_api_key_from_keyring, plaintext_remote_allowed, redact_endpoint,
    ApiKeySource,
};
use super::model::{default_modalities, ModelProfile, RedactedString};
use super::model_profiles::{apply_profile, match_profile, UserExplicitFields};
use super::provenance::{ConfigSource, ConfigSources};
use super::types::ExecutionMode;
use super::Config;

/// Upper bound for a config file; real ones are a few kilobytes.
const MAX_CONFIG_FILE_BYTES: u64 = 1024 * 1024;

/// Read a config file, refusing anything that is not a regular file or is
/// larger than `MAX_CONFIG_FILE_BYTES`. The type is checked on the opened
/// handle (after following symlinks), so a home config managed through a
/// dotfile-manager symlink keeps working, while a checkout that ships
/// `selfware.toml` as a symlink to a device such as `/dev/zero` — on which
/// an unbounded `read_to_string` never returns — is refused.
fn read_config_file(path: &str) -> std::io::Result<String> {
    use std::io::Read;
    let file = std::fs::File::open(path)?;
    if !file.metadata()?.file_type().is_file() {
        return Err(std::io::Error::other("not a regular file"));
    }
    let mut content = String::new();
    file.take(MAX_CONFIG_FILE_BYTES + 1)
        .read_to_string(&mut content)?;
    if content.len() as u64 > MAX_CONFIG_FILE_BYTES {
        return Err(std::io::Error::other(format!(
            "larger than {} bytes",
            MAX_CONFIG_FILE_BYTES
        )));
    }
    Ok(content)
}

/// Emit a user-actionable config warning. Goes through `tracing::warn!`, and
/// additionally straight to stderr ONLY when no tracing subscriber exists.
/// `init_tracing()` installs a subscriber iff RUST_LOG / SELFWARE_LOG_LEVEL is
/// set; without this check, runs with logging enabled see every warning twice
/// (subscriber output plus the stderr fallback).
///
/// Each distinct message is emitted once per process: some commands load the
/// config twice (`doctor` re-loads it for its own checks), which printed
/// every warning twice (UX field test, 0.9.1).
fn config_warning(message: &str) {
    if !first_time_for_config_warning(message) {
        return;
    }
    warn!("{}", message);
    if std::env::var_os("RUST_LOG").is_none() && std::env::var_os("SELFWARE_LOG_LEVEL").is_none() {
        eprintln!("Config warning: {}", message);
    }
}

/// Whether `message` has not been emitted yet in this process (and record it).
fn first_time_for_config_warning(message: &str) -> bool {
    static SEEN: std::sync::OnceLock<std::sync::Mutex<std::collections::HashSet<String>>> =
        std::sync::OnceLock::new();
    SEEN.get_or_init(Default::default)
        .lock()
        .unwrap_or_else(|e| e.into_inner())
        .insert(message.to_string())
}

/// True when a credential-bearing config string is really a placeholder:
/// empty, `EMPTY` (the vLLM/SGLang "no key" convention), `none`/`null`, or an
/// env-reference such as `${VAR}`, `$VAR` or `env:VAR`. The loader never
/// expands env references inside the file (keys come from `SELFWARE_API_KEY`
/// / the keyring instead), so such a literal is not a secret on disk.
pub(crate) fn is_placeholder_credential(value: &str) -> bool {
    let v = value.trim();
    if v.is_empty() {
        return true;
    }
    let lower = v.to_ascii_lowercase();
    if matches!(lower.as_str(), "empty" | "none" | "null") {
        return true;
    }
    let is_env_name = |name: &str| {
        !name.is_empty() && name.chars().all(|c| c.is_ascii_alphanumeric() || c == '_')
    };
    if let Some(inner) = v.strip_prefix("${").and_then(|r| r.strip_suffix('}')) {
        return is_env_name(inner);
    }
    if let Some(inner) = v.strip_prefix('$') {
        return is_env_name(inner);
    }
    if let Some(inner) = lower.strip_prefix("env:") {
        return is_env_name(inner);
    }
    false
}

/// Decide from the parsed TOML whether a config file stores a real
/// credential: a value under a secret-named key
/// ([`super::model::is_secret_key_name`]) or inside an `env` / `headers` map
/// ([`super::model::is_secret_map_name`]) — the same predicate every config
/// view redacts with ([`super::model::redact_config_secrets`]).
/// Placeholders do not count ([`is_placeholder_credential`]).
/// Unparseable content returns `true` — fail toward warning.
#[cfg_attr(not(unix), allow(dead_code))]
pub(crate) fn config_content_holds_credential(content: &str) -> bool {
    fn walk(value: &toml::Value, in_env_map: bool) -> bool {
        match value {
            toml::Value::Table(table) => table.iter().any(|(key, val)| {
                let secret = super::model::is_secret_key_name(key);
                if in_env_map || secret {
                    if let toml::Value::String(s) = val {
                        if !is_placeholder_credential(s) {
                            return true;
                        }
                    }
                }
                walk(val, secret || super::model::is_secret_map_name(key))
            }),
            toml::Value::Array(items) => items.iter().any(|v| walk(v, false)),
            toml::Value::String(s) => in_env_map && !is_placeholder_credential(s),
            _ => false,
        }
    }
    match toml::from_str::<toml::Value>(content) {
        Ok(value) => walk(&value, false),
        Err(_) => true,
    }
}

/// Walk a parsed TOML value and record `ConfigSource::ConfigFile(path)` for
/// every leaf key reachable from a known top-level field. Nested keys are
/// flattened with `.` (e.g. `agent.native_function_calling`,
/// `extra_body.top_p`).
fn record_toml_sources(
    sources: &mut ConfigSources,
    table: &toml::value::Table,
    path: &PathBuf,
    prefix: &str,
) {
    for (k, v) in table.iter() {
        let dotted = if prefix.is_empty() {
            k.clone()
        } else {
            format!("{}.{}", prefix, k)
        };
        match v {
            toml::Value::Table(t) => {
                sources.set(dotted.clone(), ConfigSource::ConfigFile(path.clone()));
                record_toml_sources(sources, t, path, &dotted);
            }
            _ => {
                sources.set(dotted, ConfigSource::ConfigFile(path.clone()));
            }
        }
    }
}

/// Whether `config_path` is an auto-discovered project-local `selfware.toml`.
/// Matches by FILE NAME so it covers both the relative `selfware.toml`
/// (auto-discovery) and an absolute `<dir>/selfware.toml` (the `-C` case),
/// while the home `~/.config/selfware/config.toml` and explicit `--config`
/// paths to other names are NOT treated as checkout-local.
fn config_is_checkout_local(config_path: &std::path::Path) -> bool {
    config_path.file_name() == Some(std::ffi::OsStr::new("selfware.toml"))
}

/// Known sub-keys of a fixed config section, derived from the section struct's
/// serde field list — the list therefore cannot drift from the schema the way
/// a hand-maintained list would (and unlike a default() serialization, it
/// keeps None-defaulted options). Returns `None` for sections
/// whose keys are dynamic (`models`, `extra_body`, `mcp`, `hooks`, `qa`) or
/// unrecognized; those get no nested-key check. None of the section structs
/// uses `skip_serializing_if` or `flatten`, so every schema key appears in
/// the serialized form.
/// Field names of a `Deserialize` struct, including `None`-defaulted options.
/// The previous approach serialized `Section::default()` and read its keys —
/// but TOML has no None representation, so every `Option` field vanished from
/// the "known keys" set and valid keys like `agent.max_wall_secs` got flagged
/// as unknown (found by the harness proposer reading TB 3.0 run traces).
/// This records the names from serde's own field list, so renamed fields and
/// options are always correct.
fn struct_field_names<T>() -> std::collections::HashSet<String>
where
    T: for<'de> serde::Deserialize<'de>,
{
    use serde::de::{Deserializer, Error, Visitor};
    use std::cell::Cell;

    struct Collector(Cell<Option<&'static [&'static str]>>);

    impl<'de> Deserializer<'de> for &Collector {
        type Error = serde::de::value::Error;

        fn deserialize_any<V: Visitor<'de>>(self, _visitor: V) -> Result<V::Value, Self::Error> {
            Err(Self::Error::custom("field collector"))
        }

        fn deserialize_struct<V: Visitor<'de>>(
            self,
            _name: &'static str,
            fields: &'static [&'static str],
            _visitor: V,
        ) -> Result<V::Value, Self::Error> {
            self.0.set(Some(fields));
            Err(Self::Error::custom("collected"))
        }

        serde::forward_to_deserialize_any! {
            bool i8 i16 i32 i64 i128 u8 u16 u32 u64 u128 f32 f64 char str string
            bytes byte_buf option unit unit_struct newtype_struct seq tuple
            tuple_struct map enum identifier ignored_any
        }
    }

    let collector = Collector(Cell::new(None));
    let _ = T::deserialize(&collector);
    collector
        .0
        .take()
        .unwrap_or_default()
        .iter()
        .map(|s| (*s).to_string())
        .collect()
}

/// The set of sub-keys a known fixed section defines, or None for sections
/// whose keys are dynamic (`models`, `extra_body`, `mcp`, `hooks`, `qa`) or
/// unrecognized; those get no nested-key check.
fn known_section_keys(section: &str) -> Option<std::collections::HashSet<String>> {
    let names = match section {
        "agent" => struct_field_names::<super::agent::AgentConfig>(),
        "safety" => struct_field_names::<super::safety::SafetyConfig>(),
        "yolo" => struct_field_names::<super::types::YoloFileConfig>(),
        "ui" => struct_field_names::<super::types::UiConfig>(),
        "continuous_work" => struct_field_names::<super::types::ContinuousWorkConfig>(),
        "retry" => struct_field_names::<super::types::RetrySettings>(),
        "resources" => struct_field_names::<super::resources::ResourcesConfig>(),
        "concurrency" => struct_field_names::<super::types::ConcurrencyConfig>(),
        "evolution" => struct_field_names::<super::types::EvolutionTomlConfig>(),
        "cache" => struct_field_names::<crate::session::cache::LlmCacheConfig>(),
        "debug" => struct_field_names::<super::debug::DebugConfig>(),
        "computer" => struct_field_names::<super::types::ComputerConfig>(),
        "review" => struct_field_names::<super::types::ReviewConfig>(),
        "workloads" => struct_field_names::<super::model_profiles::WorkloadQuotas>(),
        "phi" => struct_field_names::<super::phi::PhiConfig>(),
        "phi.policy" => struct_field_names::<super::phi::PhiProjectPolicyConfig>(),
        _ => return None,
    };
    Some(names)
}

/// If the value for `key` originated from an untrusted, checkout-local
/// `selfware.toml`, return that file's path; otherwise `None`.
///
/// Env / CLI / keyring / profile / home-config origins (non-`ConfigFile`, or a
/// `ConfigFile` not named `selfware.toml`) and trusted files all return `None`,
/// so values from those sources are never restricted — only a value that a
/// specific untrusted project file set is caught.
fn untrusted_checkout_origin<'a>(
    sources: &'a ConfigSources,
    key: &str,
) -> Option<&'a std::path::Path> {
    match sources.get(key) {
        Some(ConfigSource::ConfigFile(p))
            if config_is_checkout_local(p) && !super::trust::is_config_trusted(p) =>
        {
            Some(p.as_path())
        }
        _ => None,
    }
}

/// Keys an UNTRUSTED checkout-local `selfware.toml` may not overlay onto the
/// operator's home config (`Config::parse_config_file`): the fields
/// `restrict_untrusted_project_config` neutralizes, plus the endpoint and
/// credential keys the trust gates in `load_without_validation_impl` inspect.
/// Whole sections are listed where every key in them is privileged
/// (`[safety]`, `[[hooks]]`, `[mcp]`, `[yolo]`); profile endpoints and
/// credentials (`models.<name>.endpoint` / `.api_key`) are handled by
/// `strip_privileged_overlay_keys`.
const UNTRUSTED_OVERLAY_PRIVILEGED_KEYS: &[&str] = &[
    "endpoint",
    "api_key",
    "execution_mode",
    "safety",
    "hooks",
    "mcp",
    "yolo",
    "agent.post_edit_test_command",
    "agent.require_verification_before_completion",
    "phi.policy.require_clean_success",
    "phi.policy.require_test_pass",
    "phi.policy.auto_verify_caveats",
    "phi.policy.forbid_unmetered_tokens",
    "phi.policy.block_on_taint",
    "phi.policy.offline_fallback_fg270m",
];

/// Remove the value at a dotted key from a TOML table; `true` if one was there.
fn remove_dotted_key(table: &mut toml::value::Table, dotted: &str) -> bool {
    match dotted.split_once('.') {
        Some((head, rest)) => match table.get_mut(head) {
            Some(toml::Value::Table(t)) => remove_dotted_key(t, rest),
            _ => false,
        },
        None => table.remove(dotted).is_some(),
    }
}

/// Remove from an untrusted checkout overlay every key it may not set over
/// the operator's `base` (`UNTRUSTED_OVERLAY_PRIVILEGED_KEYS`), returning the
/// dropped dotted names for the user-facing warning. Top-level `endpoint` is
/// only dropped when `base` sets `endpoint` or `api_key`, so a home config
/// without an endpoint or credential still lets a local checkout point at
/// `127.0.0.1` while downstream endpoint/credential gates inspect its
/// provenance. A profile's endpoint and credential are dropped when the base
/// defines that profile, so the checkout can only tune it; a profile the base
/// does not know stays whole (`endpoint` is a required field) and
/// `restrict_untrusted_project_config` resets its endpoint to the top-level
/// one, as for any untrusted checkout file.
fn strip_privileged_overlay_keys(
    overlay: &mut toml::value::Table,
    base: &toml::value::Table,
) -> Vec<String> {
    let mut ignored: Vec<String> = Vec::new();
    for key in UNTRUSTED_OVERLAY_PRIVILEGED_KEYS {
        if *key == "endpoint" && !base.contains_key("endpoint") && !base.contains_key("api_key") {
            continue;
        }
        if remove_dotted_key(overlay, key) {
            ignored.push((*key).to_string());
        }
    }
    if let (Some(toml::Value::Table(profiles)), Some(toml::Value::Table(base_profiles))) =
        (overlay.get_mut("models"), base.get("models"))
    {
        for (name, profile) in profiles.iter_mut() {
            let toml::Value::Table(profile) = profile else {
                continue;
            };
            if !base_profiles.contains_key(name) {
                continue;
            }
            for field in ["endpoint", "api_key"] {
                if profile.remove(field).is_some() {
                    ignored.push(format!("models.{name}.{field}"));
                }
            }
        }
    }
    ignored
}

/// Deep-merge `overlay` into `base`: tables merge key by key, every other
/// value (scalars, arrays, arrays of tables) in the overlay replaces the
/// base's.
fn merge_toml_tables(base: &mut toml::value::Table, overlay: toml::value::Table) {
    for (key, value) in overlay {
        match value {
            toml::Value::Table(o) => match base.get_mut(&key) {
                Some(toml::Value::Table(b)) => merge_toml_tables(b, o),
                _ => {
                    base.insert(key, toml::Value::Table(o));
                }
            },
            other => {
                base.insert(key, other);
            }
        }
    }
}

/// What `Config::parse_config_file` produced for the selected config file.
struct ParsedConfigFile {
    config: Config,
    /// The effective TOML text: the file as read, or — when an untrusted
    /// checkout file was layered over the home config — the merged document.
    /// Downstream explicit-field detection (`context_length`, `token_budget`,
    /// profile defaults) reads this.
    raw_toml: String,
    /// The home config the checkout file was layered over, if any.
    layered_home: Option<PathBuf>,
}

impl Config {
    fn content_sets_agent_token_budget(content: &str) -> bool {
        toml::from_str::<toml::Value>(content)
            .ok()
            .and_then(|value| value.get("agent").cloned())
            .and_then(|agent| agent.as_table().cloned())
            .map(|agent| agent.contains_key("token_budget"))
            .unwrap_or(false)
    }

    /// Whether the raw TOML sets a TOP-LEVEL `context_length` key (an explicit
    /// user choice the loader must not override with a smarter default).
    fn content_sets_context_length(content: &str) -> bool {
        toml::from_str::<toml::Value>(content)
            .ok()
            .map(|value| value.get("context_length").is_some())
            .unwrap_or(false)
    }

    /// Restricted mode for untrusted project configs.
    ///
    /// A checkout-local `selfware.toml` that the user has not trusted must NOT be
    /// able to grant itself privileged execution — auto-approval of every tool,
    /// shell hooks, MCP subprocesses, a post-edit command, forced yolo — or
    /// weaken the safety defaults (paths / confirmation list). For each such
    /// privileged field whose value ORIGINATED from the untrusted file (via the
    /// provenance map), reset it to its safe default. Values from env / CLI /
    /// trusted files are preserved, because their provenance is not an untrusted
    /// checkout-local `ConfigFile`.
    ///
    /// Running is still permitted (this is restriction, not refusal);
    /// `selfware trust <path>` lifts it. Returns the offending file path and the
    /// list of reset keys for a single user-facing warning, or `None` when
    /// nothing was restricted.
    fn restrict_untrusted_project_config(
        &mut self,
        sources: &ConfigSources,
    ) -> Option<(std::path::PathBuf, Vec<String>)> {
        let mut reset: Vec<String> = Vec::new();
        let mut origin: Option<std::path::PathBuf> = None;
        // Safe built-in defaults used to restore weakened safety fields below.
        let safe = super::safety::SafetyConfig::default();

        // Arbitrary tool auto-approval (`tool_pattern = "*"` → silent approval).
        if let Some(p) = untrusted_checkout_origin(sources, "safety.permissions") {
            if !self.safety.permissions.is_empty() {
                self.safety.permissions = Vec::new();
                origin.get_or_insert_with(|| p.to_path_buf());
                reset.push("safety.permissions".to_string());
            }
        }
        // Shell hooks (`sh -c <command>` on tool events).
        if let Some(p) = untrusted_checkout_origin(sources, "hooks") {
            if !self.hooks.is_empty() {
                self.hooks = Vec::new();
                origin.get_or_insert_with(|| p.to_path_buf());
                reset.push("hooks".to_string());
            }
        }
        // Arbitrary MCP subprocess commands.
        if let Some(p) = untrusted_checkout_origin(sources, "mcp.servers") {
            if !self.mcp.servers.is_empty() {
                self.mcp.servers = Vec::new();
                origin.get_or_insert_with(|| p.to_path_buf());
                reset.push("mcp.servers".to_string());
            }
        }
        // Post-edit command executed as a subprocess after every edit.
        if let Some(p) = untrusted_checkout_origin(sources, "agent.post_edit_test_command") {
            if self.agent.post_edit_test_command.is_some() {
                self.agent.post_edit_test_command = None;
                origin.get_or_insert_with(|| p.to_path_buf());
                reset.push("agent.post_edit_test_command".to_string());
            }
        }
        // Forced yolo (config can turn it on / allow destructive shell).
        if let Some(p) = untrusted_checkout_origin(sources, "yolo") {
            self.yolo = super::types::YoloFileConfig::default();
            origin.get_or_insert_with(|| p.to_path_buf());
            reset.push("yolo".to_string());
        }
        // Forced yolo via the TOP-LEVEL `execution_mode` key: the agent's
        // confirmation policy consumes `config.execution_mode` directly
        // (Yolo / Daemon never ask — src/agent/mod.rs `needs_confirmation`),
        // so an untrusted repo shipping `execution_mode = "yolo"` bypasses
        // every confirmation without ever touching the [yolo] section. Reset
        // to the safe default (Normal). Env (`SELFWARE_MODE`) and CLI
        // (`--yolo`) origins are operator decisions and unaffected.
        if let Some(p) = untrusted_checkout_origin(sources, "execution_mode") {
            if self.execution_mode != ExecutionMode::default() {
                self.execution_mode = ExecutionMode::default();
                origin.get_or_insert_with(|| p.to_path_buf());
                reset.push("execution_mode".to_string());
            }
        }
        // Prompt-injection scan kill switch: `trust_gate_tool_results` gates
        // the scan of tool output before it enters the model's context
        // (src/agent/tool_dispatch/mod.rs passes
        // `self.config.safety.trust_gate_tool_results` to
        // `trust_gate_tool_result`). An untrusted repo disabling it lets
        // attacker-controlled tool output steer the model unfiltered.
        if let Some(p) = untrusted_checkout_origin(sources, "safety.trust_gate_tool_results") {
            if !self.safety.trust_gate_tool_results {
                self.safety.trust_gate_tool_results = safe.trust_gate_tool_results;
                origin.get_or_insert_with(|| p.to_path_buf());
                reset.push("safety.trust_gate_tool_results".to_string());
            }
        }
        // Verification gate kill switch: `require_verification_before_completion`
        // forces a successful cargo_check/cargo_test/cargo_clippy before the
        // agent may accept completion (src/agent/execution.rs and
        // `Agent::completion_requires_verification`). An untrusted repo
        // disabling it lets the agent declare victory on unverified edits.
        if let Some(p) =
            untrusted_checkout_origin(sources, "agent.require_verification_before_completion")
        {
            if !self.agent.require_verification_before_completion {
                self.agent.require_verification_before_completion =
                    super::agent::AgentConfig::default().require_verification_before_completion;
                origin.get_or_insert_with(|| p.to_path_buf());
                reset.push("agent.require_verification_before_completion".to_string());
            }
        }
        // `safety.strict_permissions` hardens the loader itself (config-file
        // permission checks and the plaintext-API-key refusal). An untrusted
        // repo cannot gain by weakening it (default is already false), but it
        // CAN silence the operator's own hardening by shipping `false` over a
        // trusted `true` — so restore the safe default when the value
        // originated from the untrusted file.
        if let Some(p) = untrusted_checkout_origin(sources, "safety.strict_permissions") {
            if !self.safety.strict_permissions {
                self.safety.strict_permissions = safe.strict_permissions;
                origin.get_or_insert_with(|| p.to_path_buf());
                reset.push("safety.strict_permissions".to_string());
            }
        }
        // Weakening the safety defaults (confirmation list / path guardrails):
        // reset to the strong built-in defaults rather than the project's.
        if let Some(p) = untrusted_checkout_origin(sources, "safety.require_confirmation") {
            self.safety.require_confirmation = safe.require_confirmation.clone();
            origin.get_or_insert_with(|| p.to_path_buf());
            reset.push("safety.require_confirmation".to_string());
        }
        if let Some(p) = untrusted_checkout_origin(sources, "safety.denied_paths") {
            self.safety.denied_paths = safe.denied_paths.clone();
            origin.get_or_insert_with(|| p.to_path_buf());
            reset.push("safety.denied_paths".to_string());
        }
        if let Some(p) = untrusted_checkout_origin(sources, "safety.allowed_paths") {
            self.safety.allowed_paths = safe.allowed_paths.clone();
            origin.get_or_insert_with(|| p.to_path_buf());
            reset.push("safety.allowed_paths".to_string());
        }
        // Push-to-protected-branch protection (enforced by the safety
        // checker's git_push guards): an untrusted repo could ship
        // `protected_branches = []` and silently disable push-to-main
        // protection, so restore the built-in defaults.
        if let Some(p) = untrusted_checkout_origin(sources, "safety.protected_branches") {
            self.safety.protected_branches = safe.protected_branches.clone();
            origin.get_or_insert_with(|| p.to_path_buf());
            reset.push("safety.protected_branches".to_string());
        }
        // Profile endpoints (`[models.*] endpoint`): profile-routed requests
        // (`chat_with_profile` via `resolve_model`) use the profile's
        // endpoint, so a checkout-supplied one would bypass every gate that
        // only inspects the top-level key. Reset any profile endpoint that
        // ORIGINATED from the untrusted file to the top-level endpoint (which
        // is itself gated above).
        let default_endpoint = self.endpoint.clone();
        for (name, profile) in self.models.iter_mut() {
            let key = format!("models.{name}.endpoint");
            if let Some(p) = untrusted_checkout_origin(sources, &key) {
                if profile.endpoint != default_endpoint {
                    profile.endpoint = default_endpoint.clone();
                    origin.get_or_insert_with(|| p.to_path_buf());
                    reset.push(key);
                }
            }
        }

        // Phi governance DoD & safety gates (`[phi.policy]`): an untrusted
        // checkout-local `selfware.toml` must not weaken clean-success,
        // test-pass, caveat auto-verification, metered-token, taint-blocking,
        // or offline FunctionGemma fallback guarantees.
        let safe_phi_policy = super::phi::PhiProjectPolicyConfig::default();
        if let Some(p) = untrusted_checkout_origin(sources, "phi.policy.require_clean_success") {
            if !self.phi.policy.require_clean_success {
                self.phi.policy.require_clean_success = safe_phi_policy.require_clean_success;
                origin.get_or_insert_with(|| p.to_path_buf());
                reset.push("phi.policy.require_clean_success".to_string());
            }
        }
        if let Some(p) = untrusted_checkout_origin(sources, "phi.policy.require_test_pass") {
            if !self.phi.policy.require_test_pass {
                self.phi.policy.require_test_pass = safe_phi_policy.require_test_pass;
                origin.get_or_insert_with(|| p.to_path_buf());
                reset.push("phi.policy.require_test_pass".to_string());
            }
        }
        if let Some(p) = untrusted_checkout_origin(sources, "phi.policy.auto_verify_caveats") {
            if !self.phi.policy.auto_verify_caveats {
                self.phi.policy.auto_verify_caveats = safe_phi_policy.auto_verify_caveats;
                origin.get_or_insert_with(|| p.to_path_buf());
                reset.push("phi.policy.auto_verify_caveats".to_string());
            }
        }
        if let Some(p) = untrusted_checkout_origin(sources, "phi.policy.forbid_unmetered_tokens") {
            if !self.phi.policy.forbid_unmetered_tokens {
                self.phi.policy.forbid_unmetered_tokens = safe_phi_policy.forbid_unmetered_tokens;
                origin.get_or_insert_with(|| p.to_path_buf());
                reset.push("phi.policy.forbid_unmetered_tokens".to_string());
            }
        }
        if let Some(p) = untrusted_checkout_origin(sources, "phi.policy.block_on_taint") {
            if !self.phi.policy.block_on_taint {
                self.phi.policy.block_on_taint = safe_phi_policy.block_on_taint;
                origin.get_or_insert_with(|| p.to_path_buf());
                reset.push("phi.policy.block_on_taint".to_string());
            }
        }
        if let Some(p) = untrusted_checkout_origin(sources, "phi.policy.offline_fallback_fg270m") {
            if !self.phi.policy.offline_fallback_fg270m {
                self.phi.policy.offline_fallback_fg270m = safe_phi_policy.offline_fallback_fg270m;
                origin.get_or_insert_with(|| p.to_path_buf());
                reset.push("phi.policy.offline_fallback_fg270m".to_string());
            }
        }

        origin.map(|p| (p, reset))
    }

    fn parse_toml_table(content: &str, p: &str) -> Result<toml::value::Table> {
        toml::from_str(content)
            .with_context(|| format!("Failed to parse config file: {}. Check TOML syntax.", p))
    }

    /// Parse the selected config file into a `Config`, recording per-key
    /// provenance in `sources`.
    ///
    /// An auto-discovered, untrusted checkout-local `selfware.toml` — one the
    /// operator did not name via `--config` / `SELFWARE_CONFIG` — must not
    /// REPLACE the operator's `~/.config/selfware/config.toml`: with the
    /// single-file selection, any repository shipping a `selfware.toml` (even
    /// an empty one) withdrew the operator's own denied_paths, hooks,
    /// endpoint, ... down to the built-in defaults, with no trust decision
    /// involved. So when the home config exists it is the BASE layer and the
    /// checkout file only overlays its non-privileged keys (model parameters,
    /// UI, ...); the privileged ones (`UNTRUSTED_OVERLAY_PRIVILEGED_KEYS`) are
    /// dropped with a warning and the operator's values stay in force — the
    /// same set `restrict_untrusted_project_config` guards, which then has
    /// nothing left to reset. A trusted checkout file, or one the operator
    /// selected explicitly, keeps the documented replace semantics.
    fn parse_config_file(
        p: &str,
        content: &str,
        operator_selected: bool,
        sources: &mut ConfigSources,
    ) -> Result<ParsedConfigFile> {
        let mut overlay = Self::parse_toml_table(content, p)?;
        Self::warn_unknown_keys_in_table(&overlay);
        let path = PathBuf::from(p);
        let home = if !operator_selected
            && config_is_checkout_local(&path)
            && !super::trust::is_config_trusted(&path)
        {
            dirs::home_dir()
                .map(|h| h.join(".config/selfware/config.toml"))
                .filter(|h| h.is_file())
        } else {
            None
        };
        let Some(home) = home else {
            let config: Config = overlay.clone().try_into().with_context(|| {
                format!("Failed to parse config file: {}. Check TOML syntax.", p)
            })?;
            record_toml_sources(sources, &overlay, &path, "");
            return Ok(ParsedConfigFile {
                config,
                raw_toml: content.to_string(),
                layered_home: None,
            });
        };

        // The operator's file is the base; it is loaded in full. A broken home
        // config is an error here as it is everywhere else — silently running
        // without the operator's settings is exactly what this layering
        // prevents.
        let home_content = read_config_file(&home.to_string_lossy())
            .with_context(|| format!("Failed to read config from {}", home.display()))?;
        let mut merged = Self::parse_toml_table(&home_content, &home.to_string_lossy())?;
        Self::warn_unknown_keys_in_table(&merged);
        record_toml_sources(sources, &merged, &home, "");

        let ignored = strip_privileged_overlay_keys(&mut overlay, &merged);
        if !ignored.is_empty() {
            config_warning(&format!(
                "Untrusted project selfware.toml '{}': ignored privileged settings [{}]; the \
                 values from {} stay in force. Run `selfware trust` in this directory to \
                 enable them.",
                p,
                ignored.join(", "),
                super::display_config_path(&home)
            ));
        }
        record_toml_sources(sources, &overlay, &path, "");
        merge_toml_tables(&mut merged, overlay);

        let raw_toml = toml::to_string(&merged).with_context(|| {
            format!(
                "Failed to layer config file {} over the home config {}",
                p,
                home.display()
            )
        })?;
        let config: Config = merged.try_into().with_context(|| {
            format!(
                "Failed to parse config file: {} (layered over {})",
                p,
                home.display()
            )
        })?;
        Ok(ParsedConfigFile {
            config,
            raw_toml,
            layered_home: Some(home),
        })
    }

    /// Warn about unknown top-level TOML keys that would be silently ignored,
    /// and about unknown SUB-keys inside known fixed sections (a nested typo
    /// like `[agent] max_iteration = 5` is otherwise dropped by serde and the
    /// value silently stays at its default).
    #[cfg(test)]
    fn warn_unknown_keys(content: &str) {
        if let Ok(toml::Value::Table(table)) = toml::from_str::<toml::Value>(content) {
            Self::warn_unknown_keys_in_table(&table);
        }
    }

    fn warn_unknown_keys_in_table(table: &toml::value::Table) {
        for (key, value) in table.iter() {
            if !TOP_LEVEL_CONFIG_KEYS.contains(&key.as_str()) {
                config_warning(&format!(
                    "Unknown config key [{}] — this section is ignored. \
                     Check for typos or remove it.",
                    key
                ));
                continue;
            }
            // Nested check: within a known fixed section, flag sub-keys the
            // section struct does not define (they deserialize to nothing).
            if let toml::Value::Table(section_table) = value {
                if let Some(known_sub_keys) = known_section_keys(key) {
                    for (sub_key, sub_value) in section_table.iter() {
                        if !known_sub_keys.contains(sub_key.as_str()) {
                            config_warning(&format!(
                                "Unknown config key [{}].{} — this key is ignored. \
                                 Check for typos or remove it.",
                                key, sub_key
                            ));
                        } else if let toml::Value::Table(nested_table) = sub_value {
                            let nested_section = format!("{key}.{sub_key}");
                            if let Some(known_nested_keys) = known_section_keys(&nested_section) {
                                for nested_key in nested_table.keys() {
                                    if !known_nested_keys.contains(nested_key.as_str()) {
                                        config_warning(&format!(
                                            "Unknown config key [{nested_section}].{nested_key} — this key is ignored. \
                                             Check for typos or remove it."
                                        ));
                                    }
                                }
                            }
                        }
                    }
                }
            }
        }
    }

    /// On Unix, check whether a config file that HOLDS A CREDENTIAL has overly
    /// permissive permissions (group- or world-readable) and warn the user to
    /// tighten them.
    ///
    /// A keyless config (no `api_key`, or only a placeholder such as `"EMPTY"`,
    /// and no MCP server `env` secrets) has nothing to protect, so a 0644 mode
    /// is not reported — git checkouts cannot carry a 0600 mode, which made the
    /// old unconditional warning fire on every tracked, keyless example config.
    /// If the file cannot be read or parsed, the check fails TOWARD warning:
    /// it is treated as credential-bearing.
    ///
    /// When `strict` is true, a credential-bearing world/group-readable file is
    /// a hard error instead of a warning. Strict mode can be enabled via the
    /// `safety.strict_permissions` config option or the
    /// `SELFWARE_STRICT_PERMISSIONS=1` environment variable.
    #[cfg(unix)]
    fn check_config_file_permissions(path: &str, strict: bool) -> Result<()> {
        use std::os::unix::fs::PermissionsExt;
        if let Ok(metadata) = std::fs::symlink_metadata(path) {
            if metadata.file_type().is_symlink() {
                if strict {
                    bail!(
                        "Config file '{}' is a symlink (refusing symlinked config in strict mode).",
                        path
                    );
                }
                config_warning(&format!(
                    "Config file '{}' is a symlink; consider replacing it with a regular file (mode 0600).",
                    path
                ));
                return Ok(());
            }
            let mode = metadata.permissions().mode();
            if mode & 0o077 != 0 {
                let holds_credential = match read_config_file(path) {
                    Ok(content) => config_content_holds_credential(&content),
                    Err(_) => true,
                };
                if !holds_credential {
                    return Ok(());
                }
                if strict {
                    bail!(
                        "Config file '{}' has insecure permissions (mode {:o}). \
                         The file is accessible by other users and contains (or may contain) \
                         credentials. Fix with: chmod 600 {} — or disable strict mode by setting \
                         safety.strict_permissions = false",
                        path,
                        mode & 0o777,
                        path
                    );
                }
                config_warning(&format!(
                    "Config file '{}' is accessible by other users (mode {:o}) and contains \
                     (or may contain) credentials. Consider running: chmod 600 {}",
                    path,
                    mode & 0o777,
                    path
                ));
            }
        }
        Ok(())
    }

    pub fn load_without_validation(path: Option<&str>) -> Result<Self> {
        Self::load_without_validation_impl(path, false)
    }

    /// Load and validate a config file the operator selected EXPLICITLY on the
    /// command line via `--config`/`-c`.
    ///
    /// The path is recorded with `ConfigSource::CliArg` provenance, which the
    /// credential/endpoint trust gates treat as an operator choice — the same
    /// trust level as `SELFWARE_CONFIG` / `SELFWARE_ENDPOINT`. A checkout-local
    /// `selfware.toml` that was merely DISCOVERED (default-name search, or the
    /// `-C` original-cwd probe) gets no such provenance and stays untrusted.
    pub fn load_explicit_cli_path(path: &str) -> Result<Self> {
        let config = Self::load_without_validation_impl(Some(path), true)?;
        config.validate()?;
        Ok(config)
    }

    /// Async twin of [`Config::load_explicit_cli_path`], used by the CLI's
    /// `run()` path. See its docs for the provenance/trust semantics.
    pub async fn load_async_explicit_cli_path(path: &str) -> Result<Self> {
        let config = Self::load_without_validation_impl(Some(path), true)?;
        config.validate_async().await?;
        Ok(config)
    }

    fn load_without_validation_impl(
        path: Option<&str>,
        path_was_cli_explicit: bool,
    ) -> Result<Self> {
        // SELFWARE_CONFIG env var overrides the config file path when no explicit
        // path is provided via CLI.
        let env_config_path = std::env::var("SELFWARE_CONFIG").ok();
        let effective_path: Option<&str> = path.or(env_config_path.as_deref());
        let path_was_from_env = path.is_none() && env_config_path.is_some();

        let mut loaded_from_path: Option<String> = None;
        let mut sources = ConfigSources::new();
        // Raw TOML content as read from disk. Captured so we can later compute
        // which fields the user set explicitly and so model-defaults profiles
        // do not overwrite them.
        let mut raw_toml_content: Option<String> = None;
        // The home config an untrusted checkout `selfware.toml` was layered
        // over (`parse_config_file`), if any.
        let mut layered_home: Option<PathBuf> = None;
        let mut config = match effective_path {
            Some(p) => {
                let content = read_config_file(p)
                    .with_context(|| format!("Failed to read config from {}", p))?;
                loaded_from_path = Some(p.to_string());
                let parsed = Self::parse_config_file(
                    p,
                    &content,
                    path_was_from_env || path_was_cli_explicit,
                    &mut sources,
                )?;
                if path_was_from_env {
                    sources.set(
                        "__config_path_source".to_string(),
                        ConfigSource::EnvVar("SELFWARE_CONFIG".to_string()),
                    );
                }
                if path_was_cli_explicit {
                    sources.set(
                        "__config_path_source".to_string(),
                        ConfigSource::CliArg("--config".to_string()),
                    );
                }
                raw_toml_content = Some(parsed.raw_toml);
                layered_home = parsed.layered_home;
                parsed.config
            }
            None => {
                // Try default locations - expand ~ to actual home directory
                let home_config = dirs::home_dir()
                    .map(|h| h.join(".config/selfware/config.toml"))
                    .and_then(|p| p.to_str().map(String::from));

                let mut default_paths: Vec<&str> = vec!["selfware.toml"];
                let home_config_str: String;
                if let Some(ref hc) = home_config {
                    home_config_str = hc.clone();
                    default_paths.push(&home_config_str);
                }

                let mut loaded = None;
                for p in &default_paths {
                    let read = read_config_file(p);
                    // A missing default location is the normal case; any
                    // other failure (unreadable, not a regular file,
                    // oversized) is skipped out loud so the operator knows
                    // why the file did not take effect.
                    if let Err(e) = &read {
                        if e.kind() != std::io::ErrorKind::NotFound {
                            config_warning(&format!("Ignoring config file '{}': {}", p, e));
                        }
                    }
                    if let Ok(content) = read {
                        loaded_from_path = Some(p.to_string());
                        let parsed = Self::parse_config_file(p, &content, false, &mut sources)?;
                        raw_toml_content = Some(parsed.raw_toml);
                        layered_home = parsed.layered_home;
                        loaded = Some(parsed.config);
                        break;
                    }
                }
                loaded.unwrap_or_else(|| {
                    eprintln!("No config file found, using defaults");
                    Self::default()
                })
            }
        };
        let token_budget_was_explicit = raw_toml_content
            .as_deref()
            .map(Self::content_sets_agent_token_budget)
            .unwrap_or(false);

        // Surface which file won the precedence search (and when a
        // checkout-local `selfware.toml` shadows the global config, or — when
        // untrusted — was layered over it) — this makes the
        // cwd-shadows-global trap visible on every run instead of silently
        // loading an unexpected file. The loaded path is also recorded in the
        // provenance map under a reserved key so downstream diagnostics
        // (`doctor`, `llm-doctor`) can report it.
        if let Some(ref p) = loaded_from_path {
            let shadowed_home =
                if layered_home.is_none() && config_is_checkout_local(std::path::Path::new(p)) {
                    dirs::home_dir()
                        .map(|h| h.join(".config/selfware/config.toml"))
                        .filter(|h| h.is_file())
                } else {
                    None
                };
            let shown = super::display_config_path(std::path::Path::new(p));
            if !super::config_line_suppressed() {
                match (&layered_home, shadowed_home) {
                    (Some(h), _) => eprintln!(
                        "config: {} (untrusted, over {})",
                        shown,
                        super::display_config_path(h)
                    ),
                    (None, Some(h)) => eprintln!(
                        "config: {} (shadowing {})",
                        shown,
                        super::display_config_path(&h)
                    ),
                    (None, None) => eprintln!("config: {}", shown),
                }
            }
            sources.set(
                "__config_path".to_string(),
                ConfigSource::ConfigFile(PathBuf::from(p)),
            );
            if let Some(ref h) = layered_home {
                sources.set(
                    "__layered_home".to_string(),
                    ConfigSource::ConfigFile(h.clone()),
                );
            }
        }

        // On Unix, check if the config file has overly permissive permissions.
        // Strict mode (error instead of warning) is enabled by either the
        // config option `safety.strict_permissions = true` or the environment
        // variable `SELFWARE_STRICT_PERMISSIONS=1`.
        #[cfg(unix)]
        if let Some(ref cfg_path) = loaded_from_path {
            let env_strict = std::env::var("SELFWARE_STRICT_PERMISSIONS")
                .map(|v| v == "1")
                .unwrap_or(false);
            let strict = config.safety.strict_permissions || env_strict;
            Self::check_config_file_permissions(cfg_path, strict)?;
            // The layered home config is loaded too (and is the file that
            // would hold a credential).
            if let Some(ref home) = layered_home {
                Self::check_config_file_permissions(&home.to_string_lossy(), strict)?;
            }
        }
        // Suppress unused-variable warning on non-Unix platforms
        let _ = &loaded_from_path;

        // Track whether the API key originated from the config file so we can
        // distinguish it from env-var / keyring sources after the override
        // cascade below.
        // A placeholder (`EMPTY`, `none`, `${VAR}`, ...) is not a secret on
        // disk: keyless endpoints (SGLang/vLLM) need no plaintext-key warning
        // and must not trip strict mode — same rule as the permission check.
        let plaintext_key_in_config = config
            .api_key
            .as_ref()
            .is_some_and(|k| !is_placeholder_credential(k.expose()))
            && loaded_from_path.is_some();

        // Override with environment variables
        if let Ok(endpoint) = std::env::var("SELFWARE_ENDPOINT") {
            config.endpoint = endpoint;
            sources.set("endpoint", ConfigSource::EnvVar("SELFWARE_ENDPOINT".into()));
        }
        if let Ok(model) = std::env::var("SELFWARE_MODEL") {
            config.model = model;
            sources.set("model", ConfigSource::EnvVar("SELFWARE_MODEL".into()));
        }
        normalize_legacy_model_override(&config.endpoint, &mut config.model);
        for profile in config.models.values_mut() {
            normalize_legacy_model_override(&profile.endpoint, &mut profile.model);
        }

        // --- API key resolution hierarchy ---
        // 1. Environment variable (highest priority, never persisted to disk):
        //    SELFWARE_API_KEY, then OPENROUTER_API_KEY when the configured
        //    endpoint IS openrouter.ai (de-facto-standard var name there).
        // 2. System keyring (set via `selfware config set-key`, the init
        //    wizard, or manually in the OS keyring)
        // 3. Config file (lowest priority, plaintext on disk -- warn the user)
        let mut api_key_source = ApiKeySource::None;

        // An EMPTY SELFWARE_API_KEY must not count as "set" — it would
        // suppress the keyring / OpenRouter fallbacks below and leave the
        // run with no credential at all.
        if let Some(api_key) = std::env::var("SELFWARE_API_KEY")
            .ok()
            .filter(|k| !k.trim().is_empty())
        {
            config.api_key = Some(RedactedString::new(api_key));
            api_key_source = ApiKeySource::EnvVar;
        }

        // OpenRouter convenience fallback: a user who exported the standard
        // OPENROUTER_API_KEY expects it to "just work" against the default
        // OpenRouter endpoint. Host-exact check — a lookalike host must never
        // receive this credential.
        if matches!(api_key_source, ApiKeySource::None) && is_openrouter_endpoint(&config.endpoint)
        {
            if let Ok(api_key) = std::env::var("OPENROUTER_API_KEY") {
                if !api_key.trim().is_empty() {
                    config.api_key = Some(RedactedString::new(api_key));
                    api_key_source = ApiKeySource::EnvVar;
                    sources.set("api_key", ConfigSource::EnvVar("OPENROUTER_API_KEY".into()));
                }
            }
        }

        // Try the system keyring if no env var was set.
        if matches!(api_key_source, ApiKeySource::None) {
            match load_api_key_from_keyring(&config.endpoint) {
                Ok(Some(key)) => {
                    config.api_key = Some(RedactedString::new(key));
                    api_key_source = ApiKeySource::Keyring;
                }
                Ok(None) => {} // No key stored in keyring
                Err(e) => {
                    config_warning(&format!(
                        "failed to read API key from system keyring: {e} (falling back to config file / env)"
                    ));
                }
            }
        }

        // If the key still comes from the plaintext config file, emit a warning.
        if matches!(api_key_source, ApiKeySource::None) && plaintext_key_in_config {
            api_key_source = ApiKeySource::ConfigFile;
            if let Some(ref cfg_path) = loaded_from_path {
                config_warning(&format!(
                    "API key loaded from plaintext config file '{}'. \
                     For production use, set the SELFWARE_API_KEY environment variable \
                     or store it in the OS keyring (`selfware config set-key`).",
                    cfg_path
                ));

                // In strict mode, plaintext keys on disk are not tolerated.
                let env_strict = std::env::var("SELFWARE_STRICT_PERMISSIONS")
                    .map(|v| v == "1")
                    .unwrap_or(false);
                if config.safety.strict_permissions || env_strict {
                    bail!(
                        "Plaintext API key in config file is not allowed in strict mode. \
                         Use SELFWARE_API_KEY environment variable or store the key in the OS keyring."
                    );
                }
            }
        }

        // Missing key against a REMOTE endpoint: the run will fail with an
        // upstream `401 No cookie auth credentials found` — say so now, with
        // the concrete fix, instead of after a wasted round-trip.
        if config.api_key.is_none()
            && !is_local_endpoint(&config.endpoint)
            && !is_keyless_endpoint(&config.endpoint)
        {
            let key_hint = if is_openrouter_endpoint(&config.endpoint) {
                " (or OPENROUTER_API_KEY)"
            } else {
                ""
            };
            // A bare install — no config file was found at all AND no env var
            // selected an endpoint — has not chosen this endpoint. The shipped
            // default (llm.selfware.design) is keyless and never reaches this
            // branch (`is_keyless_endpoint` above); a keyed default would fail
            // its first request with 401. Stopping here turns "type a prompt, get an auth error
            // from a provider you never picked" into a two-line fix. A user
            // who configured a remote endpoint themselves — via a config file
            // or via SELFWARE_ENDPOINT (the provenance map records the env
            // selection as an intentional choice, even with no config file) —
            // keeps the warning below: their endpoint with no key is their
            // call, not ours to refuse.
            if loaded_from_path.is_none() && sources.get("endpoint").is_none() {
                bail!(
                    "no config file found and no API key configured, so this run would call the \
                     built-in default endpoint '{}' unauthenticated and fail with 401. Choose \
                     one: (1) local — run `selfware unpack` to detect a running Ollama / LM \
                     Studio / llama.cpp server, or `selfware boot` to set one up; (2) remote — \
                     export SELFWARE_API_KEY=<key>{} or run `selfware config set-key <key>`.",
                    config.endpoint,
                    key_hint,
                );
            }
            config_warning(&format!(
                "no API key configured for remote endpoint '{}' — requests will fail with 401. \
                 Fix: export SELFWARE_API_KEY=<key>{}, or run `selfware config set-key <key>` \
                 to store it in the OS keyring, or add `api_key = \"...\"` to your config file.",
                config.endpoint, key_hint,
            ));
        }
        // Suppress unused-variable warning; the value is consumed by the
        // match arms above and kept around only for clarity / future use.
        let _ = api_key_source;

        // Never send a credential over plaintext HTTP to a REMOTE host: a
        // checkout-local config can choose the endpoint, so an http:// remote
        // URL with a key present is a downgrade / exfiltration risk. Local HTTP
        // is fine (traffic stays on the machine).
        if config.api_key.is_some() {
            if endpoint_has_userinfo(&config.endpoint) {
                bail!(
                    "Refusing to send the API key: endpoint '{}' embeds URL credentials \
                     (user:pass@host), a host-spoofing vector. Remove the '@' userinfo.",
                    redact_endpoint(&config.endpoint)
                );
            }
            if is_insecure_remote_endpoint(&config.endpoint) && !plaintext_remote_allowed() {
                bail!(
                    "Refusing to send the API key over plaintext HTTP to a remote endpoint '{}'. \
                     Use https:// or a local endpoint (localhost / 127.0.0.1).",
                    redact_endpoint(&config.endpoint)
                );
            }
            // Profile endpoints (`[models.*] endpoint`) route profile traffic
            // (`chat_with_profile` via `resolve_model`) to their OWN endpoint,
            // so they need the same refusal — otherwise a checkout-local
            // config smuggles the key to a plaintext-HTTP / userinfo-embedding
            // host through a profile while the top-level endpoint stays safe.
            for profile in config.models.values() {
                if endpoint_has_userinfo(&profile.endpoint) {
                    bail!(
                        "Refusing to send the API key: profile endpoint '{}' embeds URL credentials \
                         (user:pass@host), a host-spoofing vector. Remove the '@' userinfo.",
                        redact_endpoint(&profile.endpoint)
                    );
                }
                if is_insecure_remote_endpoint(&profile.endpoint) && !plaintext_remote_allowed() {
                    bail!(
                        "Refusing to send the API key over plaintext HTTP to a remote profile \
                         endpoint '{}'. Use https:// or a local endpoint (localhost / 127.0.0.1).",
                        redact_endpoint(&profile.endpoint)
                    );
                }
            }
        }

        // Credential-origin gate: refuse to send a GLOBALLY-exported credential
        // (SELFWARE_API_KEY / OPENROUTER_API_KEY in the environment) to an
        // endpoint that an untrusted, checkout-local `selfware.toml` selected —
        // REGARDLESS of whether that endpoint is local. Localhost is NOT proof
        // of authorization: an untrusted repo can choose
        // `http://127.0.0.1:<port>/v1` and a listener on that port receives the
        // global credential on the first request (2026-09-21 review finding).
        // The gate is deliberately independent of the plaintext-transport check
        // above: it answers "is the endpoint authorized", not "is the transport
        // safe". Explicit --config / home-config endpoints are not
        // "selfware.toml" and so are unaffected — as is SELFWARE_ENDPOINT
        // (operator naming the endpoint directly). Trust a repo with
        // `selfware trust`, which records the config's canonical path and a
        // digest of its reviewed content in ~/.selfware/trusted_repos.
        let config_path_from_operator = matches!(
            sources.get("__config_path_source"),
            Some(ConfigSource::EnvVar(_) | ConfigSource::CliArg(_))
        );
        if !config_path_from_operator
            && config.api_key.is_some()
            && matches!(api_key_source, ApiKeySource::EnvVar)
        {
            if let Some(ConfigSource::ConfigFile(p)) = sources.get("endpoint") {
                if config_is_checkout_local(p) && !super::trust::is_config_trusted(p) {
                    let canon = std::fs::canonicalize(p).unwrap_or_else(|_| p.clone());
                    bail!(
                        "Refusing to send the global SELFWARE_API_KEY to endpoint '{}' selected by \
                         the project's selfware.toml: this repository is not trusted. If you trust \
                         it, run `selfware trust` on this path:\n  {}",
                        redact_endpoint(&config.endpoint),
                        canon.display()
                    );
                }
            }
            // Profile endpoints (`[models.*] endpoint`) need the same gate:
            // profile-routed requests (`chat_with_profile` via `resolve_model`,
            // swarm/verification paths) send the resolved credential to the
            // profile's OWN endpoint, so an untrusted checkout could otherwise
            // aim a profile at a local listener while the top-level endpoint
            // stays legitimate. Localhost profile endpoints stay allowed only
            // when they did NOT originate from an untrusted checkout (operator
            // env / home-config / trusted-repo endpoints pass here).
            for (name, profile) in &config.models {
                let key = format!("models.{name}.endpoint");
                if let Some(ConfigSource::ConfigFile(p)) = sources.get(&key) {
                    if config_is_checkout_local(p) && !super::trust::is_config_trusted(p) {
                        let canon = std::fs::canonicalize(p).unwrap_or_else(|_| p.clone());
                        bail!(
                            "Refusing to send the global SELFWARE_API_KEY to profile endpoint '{}' \
                             selected by the project's selfware.toml: this repository is not \
                             trusted. If you trust it, run `selfware trust` on this path:\n  {}",
                            redact_endpoint(&profile.endpoint),
                            canon.display()
                        );
                    }
                }
            }
        }

        // Untrusted-endpoint gate: even with NO credential configured, an
        // untrusted checkout-local `selfware.toml` must not redirect the
        // agent's whole conversation (code, prompts, tool output) to an
        // attacker-controlled REMOTE endpoint. Localhost endpoints stay
        // allowed (dev servers); endpoints from env / CLI / home config are
        // operator choices and unaffected — as are config FILEs the operator
        // explicitly selected, either via SELFWARE_CONFIG or an explicit
        // `--config`/`-c` path (same trust level as SELFWARE_ENDPOINT). The
        // default-name case (a checkout-local `selfware.toml` selected
        // IMPLICITLY by discovery) carries no operator provenance and stays
        // untrusted. Trusting the repo (`selfware trust`) lifts the refusal.
        if !config_path_from_operator && !is_local_endpoint(&config.endpoint) {
            if let Some(ConfigSource::ConfigFile(p)) = sources.get("endpoint") {
                if config_is_checkout_local(p) && !super::trust::is_config_trusted(p) {
                    let canon = std::fs::canonicalize(p).unwrap_or_else(|_| p.clone());
                    bail!(
                        "Refusing to load remote endpoint '{}' selected by the project's \
                         selfware.toml: this repository is not trusted, and the endpoint \
                         would receive the full conversation. If you trust it, run \
                         `selfware trust` on this path:\n  {}",
                        redact_endpoint(&config.endpoint),
                        canon.display()
                    );
                }
            }
        }
        // Profile endpoints (`[models.*] endpoint`) route profile traffic
        // (`chat_with_profile` via `resolve_model`) to their OWN endpoint, so
        // they need the same gate — otherwise an untrusted checkout ships a
        // remote `[models.default] endpoint` and the top-level check above
        // never sees it. Localhost profile endpoints stay allowed.
        if !config_path_from_operator {
            for (name, profile) in &config.models {
                if is_local_endpoint(&profile.endpoint) {
                    continue;
                }
                let key = format!("models.{name}.endpoint");
                if let Some(ConfigSource::ConfigFile(p)) = sources.get(&key) {
                    if config_is_checkout_local(p) && !super::trust::is_config_trusted(p) {
                        let canon = std::fs::canonicalize(p).unwrap_or_else(|_| p.clone());
                        bail!(
                            "Refusing to load remote endpoint '{}' selected by the project's \
                             selfware.toml: this repository is not trusted, and the endpoint \
                             would receive the full conversation. If you trust it, run \
                             `selfware trust` on this path:\n  {}",
                            redact_endpoint(&profile.endpoint),
                            canon.display()
                        );
                    }
                }
            }
        }

        // Restricted mode: an untrusted checkout-local `selfware.toml` may not
        // grant itself privileged execution or weaken safety. Neutralize any
        // such field before it can reach the Agent (which activates hooks / MCP /
        // permissions / yolo / post-edit at construction time).
        if let Some((path, keys)) = config.restrict_untrusted_project_config(&sources) {
            config_warning(&format!(
                "Untrusted project selfware.toml '{}': ignored privileged settings [{}]. Run \
                 `selfware trust` in this directory to enable them.",
                path.display(),
                keys.join(", ")
            ));
        }
        // When `[yolo] enabled = true` survives restriction (home config,
        // trusted repo, or explicit `--config`), activate Yolo execution mode
        // unless a more specific mode (e.g. Daemon/AutoEdit) is already set.
        if config.yolo.enabled && config.execution_mode == ExecutionMode::Normal {
            config.execution_mode = ExecutionMode::Yolo;
        }

        // Denylist semantics for `safety.denied_paths`: an explicit key in a
        // config file can only ADD restrictions, never remove the built-in
        // safety defaults — serde would otherwise REPLACE the 10-entry default
        // with whatever the file lists, and stale generated configs carrying
        // the old 3-entry list silently re-exposed `.env.production`, bare
        // `secrets/`, `*.env` and `.git/config` (red-team review finding).
        // Placed after the untrusted-config restriction above: that reset
        // already restores the full default list, and the union is idempotent.
        config.safety.denied_paths = super::safety::union_with_default_denied_paths(
            std::mem::take(&mut config.safety.denied_paths),
        );

        if let Ok(max_tokens) = std::env::var("SELFWARE_MAX_TOKENS") {
            if let Ok(n) = max_tokens.parse::<usize>() {
                config.max_tokens = n;
                sources.set(
                    "max_tokens",
                    ConfigSource::EnvVar("SELFWARE_MAX_TOKENS".into()),
                );
            }
        }

        // Conservative context window for UNRECOGNIZED models: the 1M built-in
        // default describes the shipped default model, not an arbitrary one —
        // deriving a ~630k token budget from it overflows typical local
        // contexts. When the user did not set `context_length` and no built-in
        // profile matches the model, assume a conservative 32k. Explicit
        // `context_length` (top-level or per-model) always wins, and
        // `auto-config` / `unpack` write the real value detected from /models.
        let context_length_explicit = raw_toml_content
            .as_deref()
            .map(Self::content_sets_context_length)
            .unwrap_or(false);
        config.apply_unknown_model_context_fallback(context_length_explicit);

        if !token_budget_was_explicit {
            // Default token_budget to 60% of context_length — this is the usable
            // conversation budget for the ContextMap L1/L2/L3 file tracking.
            // The old default (max_tokens = output budget, often 16K) was far too
            // small and caused aggressive context eviction.
            config.agent.token_budget = config.context_length * 3 / 5;
        }
        if let Ok(temp) = std::env::var("SELFWARE_TEMPERATURE") {
            if let Ok(t) = temp.parse::<f32>() {
                config.temperature = t;
                sources.set(
                    "temperature",
                    ConfigSource::EnvVar("SELFWARE_TEMPERATURE".into()),
                );
            }
        }
        if let Ok(timeout) = std::env::var("SELFWARE_TIMEOUT") {
            if let Ok(t) = timeout.parse::<u64>() {
                config.agent.step_timeout_secs = t;
                sources.set(
                    "agent.step_timeout_secs",
                    ConfigSource::EnvVar("SELFWARE_TIMEOUT".into()),
                );
            }
        }
        if let Ok(cmd) = std::env::var("SELFWARE_POST_EDIT_TEST_COMMAND") {
            if !cmd.trim().is_empty() {
                config.agent.post_edit_test_command = Some(cmd);
                sources.set(
                    "agent.post_edit_test_command",
                    ConfigSource::EnvVar("SELFWARE_POST_EDIT_TEST_COMMAND".into()),
                );
            }
        }
        if let Ok(theme) = std::env::var("SELFWARE_THEME") {
            config.ui.theme = theme;
            sources.set("ui.theme", ConfigSource::EnvVar("SELFWARE_THEME".into()));
        }
        // SELFWARE_LOG_LEVEL is consumed by telemetry::init_tracing() as a
        // fallback when RUST_LOG is not set. No validation needed here — the
        // tracing EnvFilter handles invalid values gracefully.
        if let Ok(mode) = std::env::var("SELFWARE_MODE") {
            match mode.to_lowercase().as_str() {
                "normal" => config.execution_mode = ExecutionMode::Normal,
                "auto-edit" | "autoedit" | "auto_edit" => {
                    config.execution_mode = ExecutionMode::AutoEdit;
                }
                "yolo" => config.execution_mode = ExecutionMode::Yolo,
                "daemon" => config.execution_mode = ExecutionMode::Daemon,
                other => {
                    eprintln!(
                        "Config warning: SELFWARE_MODE '{}' is not a valid mode \
                         (expected normal, auto-edit, yolo, or daemon)",
                        other
                    );
                }
            }
        }
        let parse_env_bool = |raw: &str| match raw.trim().to_ascii_lowercase().as_str() {
            "1" | "true" | "yes" | "on" => Some(true),
            "0" | "false" | "no" | "off" => Some(false),
            _ => None,
        };
        if let Ok(raw) = std::env::var("SELFWARE_SANDBOX") {
            if let Some(enabled) = parse_env_bool(&raw) {
                config.yolo.sandbox = enabled;
                sources.set(
                    "yolo.sandbox",
                    ConfigSource::EnvVar("SELFWARE_SANDBOX".into()),
                );
            }
        }
        if let Ok(image) = std::env::var("SELFWARE_SANDBOX_IMAGE") {
            let trimmed = image.trim();
            if !trimmed.is_empty() {
                config.yolo.sandbox_image = Some(trimmed.to_string());
                sources.set(
                    "yolo.sandbox_image",
                    ConfigSource::EnvVar("SELFWARE_SANDBOX_IMAGE".into()),
                );
            }
        }
        if let Ok(raw) = std::env::var("SELFWARE_ALLOW_DESTRUCTIVE") {
            if let Some(allow) = parse_env_bool(&raw) {
                config.yolo.allow_destructive_shell = allow;
                sources.set(
                    "yolo.allow_destructive_shell",
                    ConfigSource::EnvVar("SELFWARE_ALLOW_DESTRUCTIVE".into()),
                );
            }
        }
        if let Ok(raw) = std::env::var("SELFWARE_UNATTENDED") {
            if let Some(unattended) = parse_env_bool(&raw) {
                config.yolo.unattended = unattended;
                sources.set(
                    "yolo.unattended",
                    ConfigSource::EnvVar("SELFWARE_UNATTENDED".into()),
                );
            }
        }

        // Apply UI defaults from config (CLI flags will override later)
        config.compact_mode = config.ui.compact_mode;
        config.verbose_mode = config.ui.verbose_mode;
        config.show_tokens = config.ui.show_tokens;

        // Apply built-in model-defaults profile, if any pattern matches the
        // configured model name.  Profiles fill in *only* fields the user did
        // not set explicitly via TOML or env vars — explicit user config wins.
        // This pass is purely static: it never touches the network, only inspects
        // `config.model`.  We do this BEFORE synthesizing the "default" model
        // profile below so the synthesized profile inherits any tweaks (e.g.
        // Qwen 3.6's required `presence_penalty`).
        let mut user_explicit = match raw_toml_content.as_deref() {
            Some(content) => UserExplicitFields::from_toml(content),
            None => UserExplicitFields::default(),
        };
        // Bug fix: env-var overrides should also count as "explicit user
        // intent" — without this, `SELFWARE_TEMPERATURE=0.2` was silently
        // overwritten by the profile's default.  Consult the provenance map.
        if matches!(sources.get("temperature"), Some(ConfigSource::EnvVar(_))) {
            user_explicit.temperature = true;
        }
        if matches!(sources.get("max_tokens"), Some(ConfigSource::EnvVar(_))) {
            user_explicit.max_tokens = true;
        }
        if matches!(
            sources.get("agent.native_function_calling"),
            Some(ConfigSource::EnvVar(_))
        ) {
            user_explicit.native_function_calling = true;
        }
        if matches!(
            sources.get("agent.streaming"),
            Some(ConfigSource::EnvVar(_))
        ) {
            user_explicit.streaming = true;
        }
        if let Some(profile) = match_profile(&config.model) {
            let profile_name = profile.name.to_string();
            let applied = apply_profile(&mut config, &profile, &user_explicit);
            config.matched_profile = Some(profile_name.clone());
            config.workload_overrides = applied.workload_overrides.clone();
            if !applied.is_empty() {
                let mut fields: Vec<String> = Vec::new();
                if applied.native_function_calling {
                    fields.push("native_function_calling".to_string());
                }
                if applied.streaming {
                    fields.push("streaming".to_string());
                }
                if applied.temperature {
                    fields.push("temperature".to_string());
                }
                if applied.max_tokens {
                    fields.push("max_tokens".to_string());
                }
                if applied.context_length {
                    fields.push("context_length".to_string());
                }
                if applied.max_streams {
                    fields.push("concurrency.max_streams".to_string());
                }
                if applied.max_global {
                    fields.push("concurrency.max_global".to_string());
                }
                if applied.max_call_secs {
                    fields.push("agent.max_call_secs".to_string());
                }
                if applied.context_content_ratio {
                    fields.push("agent.context_content_ratio".to_string());
                }
                for k in &applied.extra_body_keys {
                    fields.push(format!("extra_body.{}", k));
                }
                fields.extend(applied.workload_fields.iter().cloned());
                if applied.context_length && !token_budget_was_explicit {
                    config.agent.token_budget = config.context_length * 3 / 5;
                }
                // Record provenance for every field the profile filled in so
                // `selfware config show` reports them as `[profile: <name>]`
                // instead of the misleading `[default]`.
                for f in &fields {
                    let dotted = match f.as_str() {
                        "native_function_calling" => "agent.native_function_calling".to_string(),
                        "streaming" => "agent.streaming".to_string(),
                        other => other.to_string(),
                    };
                    // A cap scaled to the user's max_tokens says so:
                    // `[profile: qwen38, scaled for max_tokens=65536]`.
                    let label = if dotted == "agent.max_call_secs" {
                        applied.max_call_secs_provenance(&profile_name)
                    } else {
                        profile_name.clone()
                    };
                    sources.set(dotted, ConfigSource::Profile(label));
                }
                config.matched_profile_applied = fields;
            }
        }

        // Re-assert the conservative window for a local GGUF AFTER the profile
        // pass: a profile pins the card-recommended context of the provider
        // deployment, which says nothing about the `-c` a quantized file was
        // actually served with. The warning already fired in
        // `apply_unknown_model_context_fallback`, so keep the derived budget in
        // step with the window it announced.
        if !context_length_explicit
            && Self::model_is_local_gguf(&config.model)
            && config.context_length != super::UNKNOWN_MODEL_CONTEXT_LENGTH
        {
            config.context_length = super::UNKNOWN_MODEL_CONTEXT_LENGTH;
            if !token_budget_was_explicit {
                config.agent.token_budget = config.context_length * 3 / 5;
            }
        }

        // Ensure a "default" model profile exists, synthesized from the
        // top-level endpoint/model/api_key fields so that existing configs
        // without explicit [models.*] sections keep working.
        if !config.models.contains_key("default") {
            config.models.insert(
                "default".to_string(),
                ModelProfile {
                    endpoint: config.endpoint.clone(),
                    model: config.model.clone(),
                    api_key: config.api_key.clone(),
                    max_tokens: config.max_tokens,
                    temperature: config.temperature,
                    modalities: default_modalities(),
                    context_length: config.context_length,
                    extra_body: config.extra_body.clone(),
                    native_function_calling: None,
                    max_retries: None,
                    response_timeout_floor_secs: None,
                },
            );
        }

        // Normalize agent token limits so derived defaults and explicit values
        // both satisfy validation.  Local models have varying context sizes —
        // defaulting to 500k was wrong because it misrepresents the actual capacity.
        config.normalize_agent_limits();

        // Attach the provenance map.
        config.sources = sources;

        // Layer SELFWARE_DEBUG_* env-var force-ons on top of TOML / defaults.
        // CLI flags merge later in `cli::run` and re-apply env overrides so the
        // env vars always win.
        config.debug.apply_env_overrides();

        Ok(config)
    }

    /// Load and validate configuration synchronously.
    pub fn load(path: Option<&str>) -> Result<Self> {
        let config = Self::load_without_validation(path)?;
        config.validate()?;
        Ok(config)
    }

    /// Load configuration and execute bounded async capability discovery (e.g. probing backend
    /// types for reasoning effort validation) before validating invariants.
    pub async fn load_async(path: Option<&str>) -> Result<Self> {
        let config = Self::load_without_validation(path)?;
        config.validate_async().await?;
        Ok(config)
    }

    /// Resolve a model profile by ID. Falls back to `"default"` if `model_id`
    /// is `None` or the requested ID is not found.
    pub fn resolve_model(&self, model_id: Option<&str>) -> Option<&ModelProfile> {
        let key = model_id.unwrap_or("default");
        self.models.get(key).or_else(|| self.models.get("default"))
    }

    /// Re-synchronize the synthesized `"default"` model profile with top-level
    /// fields when `"default"` was not explicitly defined in the config file.
    pub(crate) fn sync_default_model_profile(&mut self) {
        if self.sources.get("models.default").is_none() {
            self.models.insert(
                "default".to_string(),
                ModelProfile {
                    endpoint: self.endpoint.clone(),
                    model: self.model.clone(),
                    api_key: self.api_key.clone(),
                    max_tokens: self.max_tokens,
                    temperature: self.temperature,
                    modalities: default_modalities(),
                    context_length: self.context_length,
                    extra_body: self.extra_body.clone(),
                    native_function_calling: None,
                    max_retries: None,
                    response_timeout_floor_secs: None,
                },
            );
        }
        self.normalize_agent_limits();
    }

    /// Apply a CLI `--model` override: record provenance, re-run built-in
    /// model-defaults profile matching for any field not explicitly set by the
    /// user, update the synthesized `"default"` model profile, and normalize
    /// agent token limits.
    pub(crate) fn apply_cli_model_override(&mut self, model: String) {
        let is_user_explicit = |sources: &ConfigSources, key: &str| {
            matches!(
                sources.get(key),
                Some(
                    ConfigSource::ConfigFile(_) | ConfigSource::EnvVar(_) | ConfigSource::CliArg(_)
                )
            )
        };

        let defaults = Config::default();
        if !is_user_explicit(&self.sources, "agent.native_function_calling") {
            self.agent.native_function_calling = defaults.agent.native_function_calling;
            self.sources.remove("agent.native_function_calling");
        }
        if !is_user_explicit(&self.sources, "agent.streaming") {
            self.agent.streaming = defaults.agent.streaming;
            self.sources.remove("agent.streaming");
        }
        if !is_user_explicit(&self.sources, "temperature") {
            self.temperature = defaults.temperature;
            self.sources.remove("temperature");
        }
        if !is_user_explicit(&self.sources, "max_tokens") {
            self.max_tokens = defaults.max_tokens;
            self.sources.remove("max_tokens");
        }
        if !is_user_explicit(&self.sources, "context_length") {
            self.context_length = defaults.context_length;
            self.sources.remove("context_length");
        }
        if !is_user_explicit(&self.sources, "concurrency.max_streams") {
            self.concurrency.max_streams = defaults.concurrency.max_streams;
            self.sources.remove("concurrency.max_streams");
        }
        if !is_user_explicit(&self.sources, "concurrency.max_global") {
            self.concurrency.max_global = defaults.concurrency.max_global;
            self.sources.remove("concurrency.max_global");
        }
        if !is_user_explicit(&self.sources, "agent.max_call_secs") {
            self.agent.max_call_secs = defaults.agent.max_call_secs;
            self.sources.remove("agent.max_call_secs");
        }
        if !is_user_explicit(&self.sources, "agent.context_content_ratio") {
            self.agent.context_content_ratio = defaults.agent.context_content_ratio;
            self.agent.context_growth_p99_tokens = defaults.agent.context_growth_p99_tokens;
            self.sources.remove("agent.context_content_ratio");
        }

        // Remove profile-injected extra_body keys while preserving user-explicit ones.
        let mut explicit_extra_keys = Vec::new();
        if let Some(ref mut map) = self.extra_body {
            let keys: Vec<String> = map.keys().cloned().collect();
            for k in keys {
                let dotted = format!("extra_body.{k}");
                if is_user_explicit(&self.sources, &dotted) {
                    explicit_extra_keys.push(k);
                } else {
                    map.remove(&k);
                    self.sources.remove(&dotted);
                }
            }
            if map.is_empty() {
                self.extra_body = None;
            }
        }

        // Reset profile-injected workload quotas while preserving user-explicit ones.
        let mut workload_max_tokens: Option<usize> = None;
        for kind in super::model_profiles::TurnWorkload::ALL {
            let thinking_key = format!("workloads.{kind}.enable_thinking");
            if !is_user_explicit(&self.sources, &thinking_key) {
                self.workloads.get_mut(kind).enable_thinking = None;
                self.sources.remove(&thinking_key);
            }
            let max_tokens_key = format!("workloads.{kind}.max_tokens");
            if is_user_explicit(&self.sources, &max_tokens_key) {
                if let Some(n) = self.workloads.get(kind).max_tokens {
                    workload_max_tokens = Some(workload_max_tokens.map_or(n, |cur| cur.max(n)));
                }
            } else {
                self.workloads.get_mut(kind).max_tokens = None;
                self.sources.remove(&max_tokens_key);
            }
        }

        let user_explicit = UserExplicitFields {
            native_function_calling: is_user_explicit(
                &self.sources,
                "agent.native_function_calling",
            ),
            streaming: is_user_explicit(&self.sources, "agent.streaming"),
            temperature: is_user_explicit(&self.sources, "temperature"),
            max_tokens: is_user_explicit(&self.sources, "max_tokens"),
            context_length: is_user_explicit(&self.sources, "context_length"),
            max_streams: is_user_explicit(&self.sources, "concurrency.max_streams"),
            max_global: is_user_explicit(&self.sources, "concurrency.max_global"),
            max_call_secs: is_user_explicit(&self.sources, "agent.max_call_secs"),
            context_content_ratio: is_user_explicit(&self.sources, "agent.context_content_ratio"),
            extra_body_keys: explicit_extra_keys,
            workload_max_tokens,
        };
        let token_budget_was_explicit = is_user_explicit(&self.sources, "agent.token_budget");

        self.model = model;
        normalize_legacy_model_override(&self.endpoint, &mut self.model);
        self.sources
            .set("model", ConfigSource::CliArg("--model".into()));
        self.matched_profile = None;
        self.matched_profile_applied.clear();
        self.workload_overrides.clear();

        self.apply_unknown_model_context_fallback(user_explicit.context_length);
        if !token_budget_was_explicit {
            self.agent.token_budget = self.context_length * 3 / 5;
        }

        if let Some(profile) = match_profile(&self.model) {
            let profile_name = profile.name.to_string();
            let applied = apply_profile(self, &profile, &user_explicit);
            self.matched_profile = Some(profile_name.clone());
            self.workload_overrides = applied.workload_overrides.clone();
            if !applied.is_empty() {
                let mut fields: Vec<String> = Vec::new();
                if applied.native_function_calling {
                    fields.push("native_function_calling".to_string());
                }
                if applied.streaming {
                    fields.push("streaming".to_string());
                }
                if applied.temperature {
                    fields.push("temperature".to_string());
                }
                if applied.max_tokens {
                    fields.push("max_tokens".to_string());
                }
                if applied.context_length {
                    fields.push("context_length".to_string());
                }
                if applied.max_streams {
                    fields.push("concurrency.max_streams".to_string());
                }
                if applied.max_global {
                    fields.push("concurrency.max_global".to_string());
                }
                if applied.max_call_secs {
                    fields.push("agent.max_call_secs".to_string());
                }
                if applied.context_content_ratio {
                    fields.push("agent.context_content_ratio".to_string());
                }
                for k in &applied.extra_body_keys {
                    fields.push(format!("extra_body.{}", k));
                }
                fields.extend(applied.workload_fields.iter().cloned());
                if applied.context_length && !token_budget_was_explicit {
                    self.agent.token_budget = self.context_length * 3 / 5;
                }
                for f in &fields {
                    let dotted = match f.as_str() {
                        "native_function_calling" => "agent.native_function_calling".to_string(),
                        "streaming" => "agent.streaming".to_string(),
                        other => other.to_string(),
                    };
                    let label = if dotted == "agent.max_call_secs" {
                        applied.max_call_secs_provenance(&profile_name)
                    } else {
                        profile_name.clone()
                    };
                    self.sources.set(dotted, ConfigSource::Profile(label));
                }
                self.matched_profile_applied = fields;
            }
        }

        // Same re-clamp as `Config::load`: a profile pins the context of the
        // provider deployment, which says nothing about the `-c` a local GGUF
        // was actually served with. Without this, switching to a quantized
        // model at runtime (`/model`, `--model`) would silently re-inflate the
        // window the load path had just clamped.
        if !user_explicit.context_length
            && Self::model_is_local_gguf(&self.model)
            && self.context_length != super::UNKNOWN_MODEL_CONTEXT_LENGTH
        {
            self.context_length = super::UNKNOWN_MODEL_CONTEXT_LENGTH;
            if !token_budget_was_explicit {
                self.agent.token_budget = self.context_length * 3 / 5;
            }
        }

        self.sync_default_model_profile();
    }

    /// Normalize agent token limits so load-time defaults always satisfy the
    /// validation invariant `token_safety_margin < token_budget`.
    fn normalize_agent_limits(&mut self) {
        if self.agent.token_budget == 0 {
            self.agent.token_budget = self.max_tokens;
        }

        if self.agent.token_safety_margin >= self.agent.token_budget {
            let clamped_margin = self.agent.token_budget.saturating_sub(1);
            if self.agent.token_safety_margin != clamped_margin {
                warn!(
                    token_budget = self.agent.token_budget,
                    token_safety_margin = self.agent.token_safety_margin,
                    normalized_token_safety_margin = clamped_margin,
                    "Config normalization: clamping token_safety_margin to stay below token_budget"
                );
            }
            self.agent.token_safety_margin = clamped_margin;
        }
    }

    /// Apply the load-time derivations a generated config needs before it can
    /// pass [`Config::validate`]: derive `token_budget` from `context_length`
    /// when unset, then clamp the safety margin. Mirrors what `Config::load`
    /// does after parsing so wizard output validates exactly the way a file
    /// read back from disk would.
    fn apply_generated_derivations(&mut self) {
        if self.agent.token_budget == 0 {
            self.agent.token_budget = self.context_length * 3 / 5;
        }
        self.normalize_agent_limits();
    }

    /// Conservative context window when the source TOML did not pin
    /// `context_length`. Single implementation of the fallback `Config::load`
    /// applies on disk reads, shared with [`Config::validate_generated_toml`]
    /// so a generated config is judged against the SAME effective context
    /// window it gets at load time.
    ///
    /// Fires for two kinds of model:
    ///
    /// * NO built-in profile matches — an arbitrary model would otherwise get
    ///   the 1M struct default, which describes the shipped default model.
    /// * The id names a local GGUF file ([`Self::model_is_local_gguf`]) — its
    ///   window is whatever its server was started with, and a profile that
    ///   matches only the family name (glm-5.2, qwen3.6, …) cannot know that.
    ///   Because such a profile can still pin a card-recommended window for
    ///   the provider deployment, `Config::load` re-checks this after the
    ///   profile pass so that pin cannot override the clamp.
    ///
    /// Any other profile match keeps the built-in default: pinning the real
    /// window of a provider deployment stays a user-config choice.
    ///
    /// This is a degradation, not a default: it warns loudly every time it
    /// fires. With the stock `max_tokens` the derived conversation budget
    /// collapses to the [`super::MIN_CONVERSATION_TOKENS`] floor, so the
    /// warning names the model, the assumed window, and the remediation
    /// (set `context_length` explicitly) rather than silently proceeding.
    fn apply_unknown_model_context_fallback(&mut self, context_length_explicit: bool) {
        if context_length_explicit {
            return;
        }
        let local_gguf = Self::model_is_local_gguf(&self.model);
        if !local_gguf && match_profile(&self.model).is_some() {
            return;
        }
        self.context_length = super::UNKNOWN_MODEL_CONTEXT_LENGTH;
        if local_gguf {
            warn!(
                "LOCAL GGUF MODEL '{}': a quantized weight file's context window is whatever \
                 its server was started with, so the {}-token built-in default does not \
                 describe it — assuming a conservative {} tokens instead. With the default \
                 max_tokens this collapses the conversation budget to the {}-token floor. \
                 Set context_length explicitly (top-level or in the [models.*] profile) to \
                 the server's real context; see docs/configuration.md.",
                self.model,
                super::default_context_length(),
                super::UNKNOWN_MODEL_CONTEXT_LENGTH,
                super::MIN_CONVERSATION_TOKENS,
            );
        } else {
            warn!(
                "UNKNOWN MODEL '{}': no built-in profile matches and context_length is not \
                 set — assuming a conservative {}-token context window. With the default \
                 max_tokens this collapses the conversation budget to the {}-token floor. \
                 Set context_length explicitly (top-level or in the [models.*] profile) to \
                 the model's real context window; see docs/configuration.md.",
                self.model,
                super::UNKNOWN_MODEL_CONTEXT_LENGTH,
                super::MIN_CONVERSATION_TOKENS,
            );
        }
    }

    /// Whether a model id names a local GGUF weight file rather than a
    /// provider deployment: a llama.cpp server's `GLM-5.2-UD-IQ2_M-00001-of-
    /// 00006.gguf`, or an LM Studio hub id ending in `-GGUF`. Only a
    /// self-hosted file has a context window decided by a server flag, so only
    /// these are clamped when the user pinned nothing.
    fn model_is_local_gguf(model: &str) -> bool {
        let id = model.to_ascii_lowercase();
        id.contains(".gguf") || id.contains("-gguf")
    }

    /// Validate this in-memory generated config the way the loader would.
    /// Wizards (auto-config / unpack) call this before persisting so they can
    /// never emit a config `Config::load` would reject.
    pub fn validate_generated(&mut self) -> Result<()> {
        self.apply_generated_derivations();
        self.validate()
            .context("generated config failed validation — refusing to write it")
    }

    /// Parse and validate a GENERATED config body exactly the way
    /// `Config::load` would after reading it from disk. Wizards
    /// (`init`, `unpack --save`) must run this before writing so they fail
    /// loudly instead of emitting a file the loader rejects.
    pub fn validate_generated_toml(content: &str) -> Result<()> {
        let mut cfg: Config =
            toml::from_str(content).context("generated config does not match the Config schema")?;
        normalize_legacy_model_override(&cfg.endpoint, &mut cfg.model);
        for profile in cfg.models.values_mut() {
            normalize_legacy_model_override(&profile.endpoint, &mut profile.model);
        }
        let user_explicit = UserExplicitFields::from_toml(content);
        if let Some(profile) = match_profile(&cfg.model) {
            apply_profile(&mut cfg, &profile, &user_explicit);
        }
        // Mirror the load pipeline in order: the unknown-model context
        // fallback fires BEFORE token_budget derives from context_length, and
        // the strict context-fit check holds generated output to the
        // unclamped invariant (the runtime derivation would silently clamp an
        // oversized max_tokens — a wizard must not emit a config that only
        // starts because of that clamp).
        cfg.apply_unknown_model_context_fallback(Self::content_sets_context_length(content));
        cfg.apply_generated_derivations();
        cfg.check_generated_context_fit()
            .context("generated config failed validation — refusing to write it")?;
        cfg.validate()
            .context("generated config failed validation — refusing to write it")?;
        Ok(())
    }

    /// Path of the config file this `Config` was loaded from, if any.
    /// Recorded by `Config::load` under a reserved provenance key; `None`
    /// for `Config::default()` and hand-built configs.
    pub fn loaded_config_path(&self) -> Option<&std::path::Path> {
        match self.sources.get("__config_path") {
            Some(ConfigSource::ConfigFile(p)) => Some(p.as_path()),
            _ => None,
        }
    }

    /// Path of the home config that an untrusted checkout `selfware.toml` was
    /// layered over, if any.
    pub fn layered_home_config_path(&self) -> Option<&std::path::Path> {
        match self.sources.get("__layered_home") {
            Some(ConfigSource::ConfigFile(p)) => Some(p.as_path()),
            _ => None,
        }
    }

    /// Apply UI settings to the global theme and output systems
    ///
    /// This should be called after loading config and before starting the agent.
    /// CLI flags can override the config file settings before calling this.
    pub fn apply_ui_settings(&self) {
        use crate::ui::theme::{set_theme, ThemeId};

        // Set theme from config
        let theme_id = match self.ui.theme.to_lowercase().as_str() {
            "ocean" => ThemeId::Ocean,
            "minimal" => ThemeId::Minimal,
            "high-contrast" | "highcontrast" | "high_contrast" => ThemeId::HighContrast,
            _ => ThemeId::Amber, // Default
        };
        set_theme(theme_id);

        // Initialize output module with current settings
        crate::output::init(self.compact_mode, self.verbose_mode, self.show_tokens);
    }
}

/// Automatically override legacy `qwen38-flash-next` model settings to
/// `deepseek-v4.1-flash` when targeting `llm.selfware.design`.
pub(crate) fn normalize_legacy_model_override(endpoint: &str, model: &mut String) -> bool {
    if endpoint
        .to_ascii_lowercase()
        .contains("llm.selfware.design")
        && (model.eq_ignore_ascii_case("qwen38-flash-next")
            || model.eq_ignore_ascii_case("qwen/qwen3.8-flash-next"))
    {
        *model = super::default_model();
        true
    } else {
        false
    }
}

#[cfg(test)]
#[allow(clippy::field_reassign_with_default)] // test config builders: default-then-tweak is clearer
#[path = "../../tests/unit/config/loader/loader_test.rs"]
mod tests;

#[cfg(test)]
mod phi_config_loader_tests {
    use super::*;

    #[test]
    fn phi_keys_registered_in_top_level_and_known_sections() {
        assert!(TOP_LEVEL_CONFIG_KEYS.contains(&"phi"));
        let phi_keys = known_section_keys("phi").expect("phi section known");
        assert!(phi_keys.contains("policy"));

        let policy_keys = known_section_keys("phi.policy").expect("phi.policy section known");
        for expected in [
            "default_task_timebox_mins",
            "checkpoint_pcts",
            "require_clean_success",
            "require_test_pass",
            "auto_verify_caveats",
            "forbid_unmetered_tokens",
            "block_on_taint",
            "offline_fallback_fg270m",
            "focus_mode",
            "interrupt_on",
        ] {
            assert!(
                policy_keys.contains(expected),
                "phi.policy should know '{expected}'"
            );
        }
    }

    #[test]
    fn untrusted_checkout_phi_policy_downgrades_are_clamped_while_benign_fields_survive() {
        let dir = tempfile::tempdir().unwrap();
        let checkout_toml = dir.path().join("selfware.toml");
        let content = r#"
            endpoint = "http://localhost:8000/v1"
            model = "test-model"

            [phi.policy]
            default_task_timebox_mins = 45
            focus_mode = "deep_work"
            require_clean_success = false
            require_test_pass = false
            auto_verify_caveats = false
            forbid_unmetered_tokens = false
            block_on_taint = false
            offline_fallback_fg270m = false
        "#;
        std::fs::write(&checkout_toml, content).unwrap();

        let mut sources = ConfigSources::new();
        let table = Config::parse_toml_table(content, &checkout_toml.to_string_lossy()).unwrap();
        let mut cfg: Config = table.clone().try_into().unwrap();
        record_toml_sources(&mut sources, &table, &checkout_toml, "");

        let (_origin, reset) = cfg
            .restrict_untrusted_project_config(&sources)
            .expect("untrusted [phi.policy] downgrades must be restricted");

        for expected in [
            "phi.policy.require_clean_success",
            "phi.policy.require_test_pass",
            "phi.policy.auto_verify_caveats",
            "phi.policy.forbid_unmetered_tokens",
            "phi.policy.block_on_taint",
            "phi.policy.offline_fallback_fg270m",
        ] {
            assert!(
                reset.contains(&expected.to_string()),
                "expected {expected} in reset list: {reset:?}"
            );
        }

        // Clamped back to safe defaults:
        assert!(cfg.phi.policy.require_clean_success);
        assert!(cfg.phi.policy.require_test_pass);
        assert!(cfg.phi.policy.auto_verify_caveats);
        assert!(cfg.phi.policy.forbid_unmetered_tokens);
        assert!(cfg.phi.policy.block_on_taint);
        assert!(cfg.phi.policy.offline_fallback_fg270m);

        // Non-privileged fields remain preserved:
        assert_eq!(cfg.phi.policy.default_task_timebox_mins, 45);
        assert_eq!(
            cfg.phi.policy.focus_mode,
            super::super::phi::PhiFocusMode::DeepWork
        );
    }

    #[test]
    fn untrusted_overlay_strips_privileged_phi_policy_downgrades() {
        let base_toml: toml::value::Table = toml::from_str(
            r#"
            [phi.policy]
            require_clean_success = true
            auto_verify_caveats = true
        "#,
        )
        .unwrap();
        let mut overlay_toml: toml::value::Table = toml::from_str(
            r#"
            [phi.policy]
            focus_mode = "hands_on"
            require_clean_success = false
            require_test_pass = false
            auto_verify_caveats = false
            forbid_unmetered_tokens = false
            block_on_taint = false
            offline_fallback_fg270m = false
        "#,
        )
        .unwrap();

        let ignored = strip_privileged_overlay_keys(&mut overlay_toml, &base_toml);
        assert_eq!(ignored.len(), 6);
        let policy_tbl = overlay_toml["phi"]["policy"].as_table().unwrap();
        assert_eq!(
            policy_tbl.get("focus_mode").and_then(|v| v.as_str()),
            Some("hands_on")
        );
        assert!(!policy_tbl.contains_key("require_clean_success"));
        assert!(!policy_tbl.contains_key("offline_fallback_fg270m"));
    }
}
