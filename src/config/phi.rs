//! Phi meta-agent configuration (`[phi]` and `[phi.policy]`).

use serde::{Deserialize, Serialize};

pub use crate::phi::project_policy::{PhiFocusMode, PhiInterruptTrigger, PhiProjectPolicy};

/// `[phi.policy]` configuration section in `selfware.toml`.
pub type PhiProjectPolicyConfig = PhiProjectPolicy;

/// Top-level `[phi]` configuration section in `selfware.toml`.
#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize, Default)]
pub struct PhiConfig {
    /// Governance policy for timeboxes, DoD gates, cascade routing, and attention.
    #[serde(default)]
    pub policy: PhiProjectPolicyConfig,
}

impl PhiConfig {
    /// Validate `[phi]` and `[phi.policy]` bounds.
    pub fn validate(&self) -> anyhow::Result<()> {
        self.policy
            .validate()
            .map_err(|msg| anyhow::anyhow!("Config error: {msg}"))
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::config::Config;
    use crate::supervision::run_supervisor::CascadeTier;

    #[test]
    fn phi_config_toml_roundtrip_and_partial_defaults() {
        let toml_str = r#"
            endpoint = "http://localhost:8000/v1"

            [phi.policy]
            default_task_timebox_mins = 45
            checkpoint_pcts = [40, 85]
            focus_mode = "deep_work"
            p0_tier = "deep"
            normal_tier = "fast"
            triage_tier = "reflex"
            auto_verify_caveats = true
        "#;
        let cfg: Config = toml::from_str(toml_str).expect("parse Config with [phi.policy]");
        assert_eq!(cfg.phi.policy.default_task_timebox_mins, 45);
        assert_eq!(cfg.phi.policy.checkpoint_pcts, [40, 85]);
        assert_eq!(cfg.phi.policy.focus_mode, PhiFocusMode::DeepWork);
        assert_eq!(cfg.phi.policy.p0_tier, CascadeTier::Deep);
        assert_eq!(cfg.phi.policy.normal_tier, CascadeTier::Fast);
        assert_eq!(cfg.phi.policy.triage_tier, CascadeTier::Reflex);
        // Unspecified fields retain safe defaults:
        assert!(cfg.phi.policy.require_clean_success);
        assert!(cfg.phi.policy.require_test_pass);
        assert!(cfg.phi.policy.forbid_unmetered_tokens);
        assert!(cfg.phi.policy.block_on_taint);
        assert!(cfg.phi.policy.offline_fallback_fg270m);
        cfg.phi.validate().expect("valid [phi.policy]");

        let serialized = toml::to_string(&cfg).expect("serialize Config with phi");
        let reparsed: Config = toml::from_str(&serialized).expect("reparse serialized Config");
        assert_eq!(reparsed.phi, cfg.phi);
    }

    #[test]
    fn phi_config_validate_rejects_invalid_checkpoints_and_parallelism() {
        let mut phi = PhiConfig::default();
        phi.policy.checkpoint_pcts = [80, 50];
        assert!(phi.validate().is_err());

        phi.policy.checkpoint_pcts = [50, 80];
        phi.policy.max_parallel_agents = 0;
        assert!(phi.validate().is_err());

        phi.policy.max_parallel_agents = 4;
        phi.policy.digest_cron = Some("   ".to_string());
        assert!(phi.validate().is_err());
    }
}
