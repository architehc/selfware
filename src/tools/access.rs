//! ToolRegistry wrappers for unified access inspection (`access_check`) and
//! guarded access configuration (`access_set`).

use anyhow::{bail, Result};
use async_trait::async_trait;
use serde_json::{json, Value};
use std::path::PathBuf;

use crate::access::{
    check_access, set_access, AccessCheckRequest, AccessKind, AccessSetRequest, FolderAction,
    FolderListTarget,
};
use crate::config::SafetyConfig;
use crate::safety::ToolMetadata;
use crate::tools::{workspace_root, Tool};

fn resolve_workspace_path(raw: &str, root: &std::path::Path) -> String {
    let trimmed = raw.trim();
    if trimmed.is_empty()
        || trimmed.starts_with('~')
        || trimmed.starts_with('$')
        || trimmed.starts_with('*')
        || trimmed == "/"
    {
        return trimmed.to_string();
    }
    let pb = PathBuf::from(trimmed);
    if pb.is_absolute() {
        trimmed.to_string()
    } else {
        root.join(pb).to_string_lossy().into_owned()
    }
}

/// Read-only tool inspecting API key sources, endpoint safety, proxy/TLS env,
/// `[safety]` folder allowlists, repo trust, and device permissions.
#[derive(Default)]
pub struct AccessCheckTool {
    #[allow(dead_code)]
    safety_config: Option<SafetyConfig>,
}

impl AccessCheckTool {
    pub fn new() -> Self {
        Self {
            safety_config: None,
        }
    }

    pub fn with_safety_config(cfg: SafetyConfig) -> Self {
        Self {
            safety_config: Some(cfg),
        }
    }
}

#[async_trait]
impl Tool for AccessCheckTool {
    fn name(&self) -> &str {
        "access_check"
    }

    fn description(&self) -> &str {
        "Inspect API key sources, endpoint transport safety, proxy/TLS environment, [safety] folder allowlists, repo trust, and device-level permissions without failing on missing or malformed config."
    }

    fn schema(&self) -> Value {
        json!({
            "type": "object",
            "properties": {
                "kind": {
                    "type": "string",
                    "enum": ["all", "api", "endpoint", "proxy", "folder", "trust", "device"],
                    "description": "Access domain to inspect (default: all)."
                },
                "path": {
                    "type": "string",
                    "description": "Optional workspace, folder, config, or device path to inspect."
                },
                "endpoint": {
                    "type": "string",
                    "description": "Optional endpoint URL to inspect for TLS, proxy, or userinfo hazards."
                }
            },
            "required": []
        })
    }

    fn metadata(&self) -> ToolMetadata {
        ToolMetadata::read_only()
    }

    async fn execute(&self, args: Value) -> Result<Value> {
        let root = workspace_root::current().path();
        let kind_str = args
            .get("kind")
            .and_then(Value::as_str)
            .unwrap_or("all")
            .trim();
        let Some(kind) = AccessKind::parse(kind_str) else {
            bail!(
                "Invalid `kind` `{kind_str}` for `access_check` (expected one of: all, api, endpoint, proxy, folder, trust, device)."
            );
        };

        let mut req = AccessCheckRequest::for_cwd(kind, root.clone());
        req.path = args
            .get("path")
            .and_then(Value::as_str)
            .map(|p| resolve_workspace_path(p, &root));
        req.endpoint = args
            .get("endpoint")
            .and_then(Value::as_str)
            .map(|s| s.trim().to_string())
            .filter(|s| !s.is_empty());

        let report = check_access(&req).await;
        Ok(serde_json::to_value(report)?)
    }
}

/// Guarded configuration tool for API keys (OS keyring only), folder allowlists,
/// repo trust, proxy/TLS exports, and local file modes / foreground consent.
/// Defaults to dry-run (`apply: false`).
#[derive(Default)]
pub struct AccessSetTool {
    #[allow(dead_code)]
    safety_config: Option<SafetyConfig>,
}

impl AccessSetTool {
    pub fn new() -> Self {
        Self {
            safety_config: None,
        }
    }

    pub fn with_safety_config(cfg: SafetyConfig) -> Self {
        Self {
            safety_config: Some(cfg),
        }
    }
}

#[async_trait]
impl Tool for AccessSetTool {
    fn name(&self) -> &str {
        "access_set"
    }

    fn description(&self) -> &str {
        "Validate (dry-run by default) or apply (`apply: true`) guarded access settings for `api-key` (OS keyring), `folder` ([safety] allowed_paths/denied_paths), `trust`, `proxy`, or `device` permissions while enforcing safety guardrails."
    }

    fn schema(&self) -> Value {
        json!({
            "type": "object",
            "properties": {
                "kind": {
                    "type": "string",
                    "enum": ["api-key", "folder", "trust", "proxy", "device"],
                    "description": "Access target kind to configure."
                },
                "target": {
                    "type": "string",
                    "description": "Target path, config file, endpoint, proxy variable/URL, or device target."
                },
                "value": {
                    "type": "string",
                    "description": "Optional value (e.g. mode, proxy URL, or API key; never embed raw user:pass@ in URLs)."
                },
                "list": {
                    "type": "string",
                    "enum": ["allowed", "denied"],
                    "description": "For kind=folder, choose `allowed` (default) or `denied`."
                },
                "action": {
                    "type": "string",
                    "enum": ["add", "remove"],
                    "description": "For kind=folder/trust, choose `add` (default) or `remove`."
                },
                "apply": {
                    "type": "boolean",
                    "description": "Persist changes to disk/keyring when true; defaults to dry-run (false)."
                },
                "allow_plaintext_remote": {
                    "type": "boolean",
                    "description": "Explicit opt-in for remote http:// endpoints (default: false)."
                }
            },
            "required": ["kind", "target"]
        })
    }

    fn metadata(&self) -> ToolMetadata {
        ToolMetadata::custom(false, false, crate::safety::RiskLevel::High, false, false)
    }

    async fn execute(&self, args: Value) -> Result<Value> {
        let root = workspace_root::current().path();
        let kind_raw = args
            .get("kind")
            .and_then(Value::as_str)
            .map(str::trim)
            .unwrap_or("");
        let kind = match kind_raw.to_ascii_lowercase().as_str() {
            "api-key" | "api_key" | "api" => AccessKind::Api,
            "folder" => AccessKind::Folder,
            "trust" => AccessKind::Trust,
            "proxy" => AccessKind::Proxy,
            "device" => AccessKind::Device,
            _ => {
                bail!(
                    "Invalid `kind` `{kind_raw}` for `access_set` (expected: api-key, folder, trust, proxy, device)."
                );
            }
        };

        let target_raw = args
            .get("target")
            .and_then(Value::as_str)
            .map(str::trim)
            .unwrap_or("");
        if target_raw.is_empty() {
            bail!("Missing required non-empty `target` for `access_set`.");
        }

        let target = if matches!(kind, AccessKind::Folder | AccessKind::Trust) {
            resolve_workspace_path(target_raw, &root)
        } else {
            target_raw.to_string()
        };

        let mut req = AccessSetRequest::dry_run(kind, target, root);
        req.value = args
            .get("value")
            .and_then(Value::as_str)
            .map(str::to_string);
        req.apply = args.get("apply").and_then(Value::as_bool).unwrap_or(false);
        req.allow_plaintext_remote = args
            .get("allow_plaintext_remote")
            .and_then(Value::as_bool)
            .unwrap_or(false);

        if let Some(list_str) = args.get("list").and_then(Value::as_str) {
            match list_str.trim().to_ascii_lowercase().as_str() {
                "allowed" | "" => req.list = FolderListTarget::Allowed,
                "denied" => req.list = FolderListTarget::Denied,
                other => bail!("Invalid `list` `{other}` (expected `allowed` or `denied`)."),
            }
        }
        if let Some(act_str) = args.get("action").and_then(Value::as_str) {
            match act_str.trim().to_ascii_lowercase().as_str() {
                "add" | "" => req.folder_action = FolderAction::Add,
                "remove" | "revoke" => {
                    req.folder_action = FolderAction::Remove;
                    req.revoke_trust = true;
                }
                other => bail!("Invalid `action` `{other}` (expected `add` or `remove`)."),
            }
        }

        let report = set_access(&req).await;
        Ok(serde_json::to_value(report)?)
    }
}
