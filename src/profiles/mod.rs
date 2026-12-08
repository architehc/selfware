//! Configuration Profiles
//!
//! Pre-configured settings for different use cases

use crate::config::Config;
use anyhow::Result;
use serde::{Deserialize, Serialize};
use std::collections::HashMap;

/// Profile definition
#[derive(Debug, Clone, Serialize, Deserialize)]
pub struct Profile {
    pub name: String,
    pub description: String,
    pub config_overrides: ConfigOverrides,
}

/// Configuration overrides for a profile
#[derive(Debug, Clone, Serialize, Deserialize, Default)]
pub struct ConfigOverrides {
    pub max_tokens: Option<usize>,
    pub temperature: Option<f32>,
    pub max_iterations: Option<usize>,
    pub step_timeout_secs: Option<u64>,
    pub concurrency: Option<ConcurrencyOverrides>,
    pub agent: Option<AgentOverrides>,
}

#[derive(Debug, Clone, Serialize, Deserialize)]
pub struct ConcurrencyOverrides {
    pub max_parallel_requests: Option<usize>,
    pub timeout_secs: Option<u64>,
}

#[derive(Debug, Clone, Serialize, Deserialize)]
pub struct AgentOverrides {
    pub streaming: Option<bool>,
    pub native_function_calling: Option<bool>,
    pub enable_thinking: Option<bool>,
}

/// Profile manager
pub struct ProfileManager {
    profiles: HashMap<String, Profile>,
}

impl ProfileManager {
    /// Create with built-in profiles
    pub fn new() -> Self {
        let mut profiles = HashMap::new();

        // Single powerful agent (architect mode)
        profiles.insert(
            "architect".to_string(),
            Profile {
                name: "Architect".to_string(),
                description: "Deep thinking, single agent for complex design tasks".to_string(),
                config_overrides: ConfigOverrides {
                    max_tokens: Some(8192),
                    temperature: Some(0.7),
                    max_iterations: Some(100),
                    step_timeout_secs: Some(900),
                    concurrency: Some(ConcurrencyOverrides {
                        max_parallel_requests: Some(4),
                        timeout_secs: Some(120),
                    }),
                    agent: Some(AgentOverrides {
                        streaming: Some(false),
                        native_function_calling: Some(true),
                        enable_thinking: Some(true),
                    }),
                },
            },
        );

        // 8-agent swarm
        profiles.insert(
            "swarm-8".to_string(),
            Profile {
                name: "Swarm-8".to_string(),
                description: "8 concurrent agents for collaborative tasks".to_string(),
                config_overrides: ConfigOverrides {
                    max_tokens: Some(4096),
                    temperature: Some(0.6),
                    max_iterations: Some(50),
                    step_timeout_secs: Some(600),
                    concurrency: Some(ConcurrencyOverrides {
                        max_parallel_requests: Some(16),
                        timeout_secs: Some(300),
                    }),
                    agent: Some(AgentOverrides {
                        streaming: Some(false),
                        native_function_calling: Some(true),
                        enable_thinking: Some(false),
                    }),
                },
            },
        );

        // 16-agent batch (sweet spot for 2x4090)
        profiles.insert(
            "batch-16".to_string(),
            Profile {
                name: "Batch-16".to_string(),
                description: "16 concurrent agents - optimal for 2x RTX 4090".to_string(),
                config_overrides: ConfigOverrides {
                    max_tokens: Some(4096),
                    temperature: Some(0.6),
                    max_iterations: Some(30),
                    step_timeout_secs: Some(900),
                    concurrency: Some(ConcurrencyOverrides {
                        max_parallel_requests: Some(24),
                        timeout_secs: Some(600),
                    }),
                    agent: Some(AgentOverrides {
                        streaming: Some(false),
                        native_function_calling: Some(true),
                        enable_thinking: Some(false),
                    }),
                },
            },
        );

        // 32-way batch (direct API only)
        profiles.insert(
            "batch-32".to_string(),
            Profile {
                name: "Batch-32".to_string(),
                description: "Maximum throughput for simple tasks".to_string(),
                config_overrides: ConfigOverrides {
                    max_tokens: Some(2048),
                    temperature: Some(0.5),
                    max_iterations: Some(10),
                    step_timeout_secs: Some(300),
                    concurrency: Some(ConcurrencyOverrides {
                        max_parallel_requests: Some(32),
                        timeout_secs: Some(120),
                    }),
                    agent: Some(AgentOverrides {
                        streaming: Some(false),
                        native_function_calling: Some(false),
                        enable_thinking: Some(false),
                    }),
                },
            },
        );

        // Visual validation mode
        profiles.insert(
            "visual".to_string(),
            Profile {
                name: "Visual".to_string(),
                description: "Website building with visual validation".to_string(),
                config_overrides: ConfigOverrides {
                    max_tokens: Some(4096),
                    temperature: Some(0.6),
                    max_iterations: Some(50),
                    step_timeout_secs: Some(600),
                    concurrency: Some(ConcurrencyOverrides {
                        max_parallel_requests: Some(8),
                        timeout_secs: Some(300),
                    }),
                    agent: Some(AgentOverrides {
                        streaming: Some(false),
                        native_function_calling: Some(true),
                        enable_thinking: Some(false),
                    }),
                },
            },
        );

        // Quick mode (fastest)
        profiles.insert(
            "quick".to_string(),
            Profile {
                name: "Quick".to_string(),
                description: "Fast responses, minimal verification".to_string(),
                config_overrides: ConfigOverrides {
                    max_tokens: Some(2048),
                    temperature: Some(0.5),
                    max_iterations: Some(10),
                    step_timeout_secs: Some(120),
                    concurrency: Some(ConcurrencyOverrides {
                        max_parallel_requests: Some(32),
                        timeout_secs: Some(60),
                    }),
                    agent: Some(AgentOverrides {
                        streaming: Some(false),
                        native_function_calling: Some(false),
                        enable_thinking: Some(false),
                    }),
                },
            },
        );

        // Mobile substrate & zero-slack native GGUF prefix-cache mode
        profiles.insert(
            "mobile".to_string(),
            Profile {
                name: "Mobile".to_string(),
                description: "Zero-slack native tool calling for Solana Seeker, iOS & Android Micro-App synthesis".to_string(),
                config_overrides: ConfigOverrides {
                    max_tokens: Some(4096),
                    temperature: Some(0.2),
                    max_iterations: Some(60),
                    step_timeout_secs: Some(300),
                    concurrency: Some(ConcurrencyOverrides {
                        max_parallel_requests: Some(8),
                        timeout_secs: Some(180),
                    }),
                    agent: Some(AgentOverrides {
                        streaming: Some(true),
                        native_function_calling: Some(true),
                        enable_thinking: Some(false),
                    }),
                },
            },
        );

        Self { profiles }
    }

    /// Get a profile by name
    pub fn get(&self, name: &str) -> Option<&Profile> {
        self.profiles.get(name)
    }

    /// List all available profiles
    pub fn list(&self) -> Vec<&Profile> {
        self.profiles.values().collect()
    }

    /// Apply profile to config
    pub fn apply_profile(&self, config: &mut Config, profile_name: &str) -> Result<()> {
        let profile = self
            .get(profile_name)
            .ok_or_else(|| anyhow::anyhow!("Profile '{}' not found", profile_name))?;

        // Apply every override that has a concrete Config target. (Previously
        // only max_tokens/temperature were applied, so --profile silently
        // dropped max_iterations, step_timeout, streaming, etc.)
        let o = &profile.config_overrides;
        let cli_source = crate::config::ConfigSource::CliArg(format!("--profile {profile_name}"));

        if let Some(max_tokens) = o.max_tokens {
            config.max_tokens = max_tokens;
            config.sources.set("max_tokens", cli_source.clone());
            obey_profile_max_tokens(config, profile_name, max_tokens);
        }
        if let Some(temperature) = o.temperature {
            config.temperature = temperature;
            config.sources.set("temperature", cli_source.clone());
        }
        if let Some(max_iterations) = o.max_iterations {
            config.agent.max_iterations = max_iterations;
            config
                .sources
                .set("agent.max_iterations", cli_source.clone());
        }
        if let Some(step_timeout_secs) = o.step_timeout_secs {
            config.agent.step_timeout_secs = step_timeout_secs;
            config
                .sources
                .set("agent.step_timeout_secs", cli_source.clone());
        }
        if let Some(agent) = &o.agent {
            if let Some(streaming) = agent.streaming {
                config.agent.streaming = streaming;
                config.sources.set("agent.streaming", cli_source.clone());
            }
            if let Some(native_fc) = agent.native_function_calling {
                config.agent.native_function_calling = native_fc;
                config
                    .sources
                    .set("agent.native_function_calling", cli_source.clone());
            }
            if let Some(enable_thinking) = agent.enable_thinking {
                let extra = config.extra_body.get_or_insert_with(Default::default);
                if extra.contains_key("enable_thinking") {
                    extra.insert(
                        "enable_thinking".to_string(),
                        serde_json::Value::Bool(enable_thinking),
                    );
                    config
                        .sources
                        .set("extra_body.enable_thinking", cli_source.clone());
                }
                let kwargs = extra
                    .entry("chat_template_kwargs".to_string())
                    .or_insert_with(|| serde_json::json!({}));
                if let Some(obj) = kwargs.as_object_mut() {
                    obj.insert(
                        "enable_thinking".to_string(),
                        serde_json::Value::Bool(enable_thinking),
                    );
                }
                config
                    .sources
                    .set("extra_body.chat_template_kwargs", cli_source.clone());
                obey_profile_enable_thinking(config, profile_name, enable_thinking);
            }
        }
        if let Some(concurrency) = &o.concurrency {
            if let Some(max_parallel) = concurrency.max_parallel_requests {
                config.concurrency.max_streams = max_parallel;
                config
                    .sources
                    .set("concurrency.max_streams", cli_source.clone());
            }
            if o.step_timeout_secs.is_none() {
                if let Some(timeout_secs) = concurrency.timeout_secs {
                    config.agent.step_timeout_secs = timeout_secs;
                    config
                        .sources
                        .set("agent.step_timeout_secs", cli_source.clone());
                }
            }
        }

        Ok(())
    }

    /// Get profile description
    pub fn describe(&self, name: &str) -> Option<String> {
        self.get(name)
            .map(|p| format!("{}: {}", p.name, p.description))
    }
}

impl Default for ProfileManager {
    fn default() -> Self {
        Self::new()
    }
}

/// `--profile` sets `max_tokens` for the session after `Config::load` has
/// filled the per-turn workload quotas from the matched model profile, so
/// those model-profile caps silently won on planning / synthesis turns
/// (review 2026-09-27). The session profile is explicit, like a top-level
/// `max_tokens` in the config file: model-profile-filled per-turn caps are
/// dropped, and the run summary / llm-doctor say so. A per-kind
/// `[workloads.<kind>] max_tokens` the user wrote stays (most specific
/// wins), and is named too.
fn obey_profile_max_tokens(config: &mut Config, profile_name: &str, max_tokens: usize) {
    use crate::config::{ConfigSource, TurnWorkload};
    let mut dropped = Vec::new();
    let mut kept = Vec::new();
    for kind in TurnWorkload::ALL {
        let key = format!("workloads.{kind}.max_tokens");
        let Some(cap) = config.workloads.get(kind).max_tokens else {
            continue;
        };
        if matches!(config.sources.get(&key), Some(ConfigSource::Profile(_))) {
            config.workloads.get_mut(kind).max_tokens = None;
            config.sources.set(
                key,
                ConfigSource::CliArg(format!("--profile {profile_name}")),
            );
            dropped.push(format!("{kind} {cap}"));
        } else {
            kept.push(format!("{kind} {cap}"));
        }
    }
    if !dropped.is_empty() {
        config.workload_overrides.push(format!(
            "per-turn max_tokens from the model profile not applied ({}): --profile \
             {profile_name} sets max_tokens = {max_tokens} for every turn",
            dropped.join(", ")
        ));
    }
    if !kept.is_empty() {
        config.workload_overrides.push(format!(
            "--profile {profile_name} max_tokens = {max_tokens} does not apply to turns with an \
             explicit [workloads.<kind>] max_tokens ({})",
            kept.join(", ")
        ));
    }
}

/// Mirror [`obey_profile_max_tokens`] for `enable_thinking`: when `--profile`
/// explicitly sets `enable_thinking`, model-profile-sourced per-turn
/// `workloads.<kind>.enable_thinking` overrides are cleared so the session
/// profile applies across every turn unless the user explicitly configured
/// `[workloads.<kind>] enable_thinking`.
fn obey_profile_enable_thinking(config: &mut Config, profile_name: &str, enable_thinking: bool) {
    use crate::config::{ConfigSource, TurnWorkload};
    let mut dropped = Vec::new();
    let mut kept = Vec::new();
    for kind in TurnWorkload::ALL {
        let key = format!("workloads.{kind}.enable_thinking");
        let Some(on) = config.workloads.get(kind).enable_thinking else {
            continue;
        };
        if matches!(config.sources.get(&key), Some(ConfigSource::Profile(_))) {
            config.workloads.get_mut(kind).enable_thinking = None;
            config.sources.set(
                key,
                ConfigSource::CliArg(format!("--profile {profile_name}")),
            );
            dropped.push(format!("{kind} {on}"));
        } else {
            kept.push(format!("{kind} {on}"));
        }
    }
    if !dropped.is_empty() {
        config.workload_overrides.push(format!(
            "per-turn enable_thinking from the model profile not applied ({}): --profile \
             {profile_name} sets enable_thinking = {enable_thinking} for every turn",
            dropped.join(", ")
        ));
    }
    if !kept.is_empty() {
        config.workload_overrides.push(format!(
            "--profile {profile_name} enable_thinking = {enable_thinking} does not apply to \
             turns with an explicit [workloads.<kind>] enable_thinking ({})",
            kept.join(", ")
        ));
    }
}

#[cfg(test)]
#[path = "../../tests/unit/profiles/mod_test.rs"]
mod tests;
