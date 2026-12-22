//! Unified API, endpoint, proxy/TLS, folder, trust, and device-level access
//! inspection and guarded configuration (`selfware access`, `access_check`,
//! `access_set`, and FunctionGemma `boot_tools`).
//!
//! Designed for pre-config resilience: [`AccessConfigContext::probe`] inspects
//! candidate configuration files using `symlink_metadata` and capped reads
//! without calling `Config::load()`, so diagnostics and recovery work even when
//! `selfware.toml` is missing, malformed, symlinked, or untrusted.

pub mod api;
pub mod device;
pub mod folder;
pub mod proxy;
pub mod trust;

use serde::{Deserialize, Serialize};
use std::collections::BTreeMap;
use std::path::{Path, PathBuf};

use crate::config::trust::{inspect_config_trust, inspect_config_trust_in, TrustState};

/// Maximum config size read during pre-config access inspection (2 MiB).
const MAX_ACCESS_CONFIG_BYTES: u64 = 2 * 1024 * 1024;

/// Access domain targeted by `access check` / `access set`.
#[derive(Debug, Clone, Copy, PartialEq, Eq, Serialize, Deserialize)]
#[serde(rename_all = "snake_case")]
pub enum AccessKind {
    All,
    Api,
    Endpoint,
    Proxy,
    Folder,
    Trust,
    Device,
}

impl AccessKind {
    pub fn as_str(self) -> &'static str {
        match self {
            Self::All => "all",
            Self::Api => "api",
            Self::Endpoint => "endpoint",
            Self::Proxy => "proxy",
            Self::Folder => "folder",
            Self::Trust => "trust",
            Self::Device => "device",
        }
    }

    pub fn parse(raw: &str) -> Option<Self> {
        match raw.trim().to_ascii_lowercase().as_str() {
            "all" => Some(Self::All),
            "api" | "api-key" | "api_key" | "apikey" => Some(Self::Api),
            "endpoint" => Some(Self::Endpoint),
            "proxy" | "tls" => Some(Self::Proxy),
            "folder" | "path" | "paths" | "allowed_paths" => Some(Self::Folder),
            "trust" => Some(Self::Trust),
            "device" | "permissions" | "modes" => Some(Self::Device),
            _ => None,
        }
    }
}

/// Structured status outcome for [`AccessReport`].
#[derive(Debug, Clone, Copy, PartialEq, Eq, Serialize, Deserialize)]
#[serde(rename_all = "snake_case")]
pub enum AccessStatus {
    Ok,
    NeedsSetup,
    Unverified,
    BlockedByGuardrail,
    Misconfigured,
    Untrusted,
    StaleTrust,
    OsLocked,
    DryRunPlanned,
    SimulatedNoOp,
    Unapplied,
    Applied,
    Error,
}

/// Sub-check entry used when inspecting `kind = "all"` or multi-step domains.
#[derive(Debug, Clone, Serialize, Deserialize)]
pub struct AccessSubCheck {
    pub id: String,
    pub kind: AccessKind,
    pub ok: bool,
    pub status: AccessStatus,
    pub summary: String,
    #[serde(default, skip_serializing_if = "Vec::is_empty")]
    pub guardrails_triggered: Vec<String>,
    #[serde(default, skip_serializing_if = "Vec::is_empty")]
    pub remediation: Vec<String>,
}

/// Canonical structured JSON report returned by `selfware access` and
/// `access_check` / `access_set` tools.
#[derive(Debug, Clone, Serialize, Deserialize)]
pub struct AccessReport {
    pub ok: bool,
    pub kind: AccessKind,
    pub status: AccessStatus,
    pub action_taken: String,
    pub guardrails_triggered: Vec<String>,
    pub remediation: Vec<String>,
    #[serde(default, skip_serializing_if = "Vec::is_empty")]
    pub checks: Vec<AccessSubCheck>,
    #[serde(default, skip_serializing_if = "serde_json::Value::is_null")]
    pub details: serde_json::Value,
}

impl AccessReport {
    /// Sanitize all textual and JSON fields in place using
    /// [`crate::safety::redact::redact_secrets`] and
    /// [`crate::safety::redact::redact_json`].
    pub fn redacted(mut self) -> Self {
        self.action_taken = crate::safety::redact::redact_secrets(&self.action_taken).into_owned();
        self.remediation = self
            .remediation
            .into_iter()
            .map(|r| crate::safety::redact::redact_secrets(&r).into_owned())
            .collect();
        for check in &mut self.checks {
            check.summary = crate::safety::redact::redact_secrets(&check.summary).into_owned();
            for r in &mut check.remediation {
                *r = crate::safety::redact::redact_secrets(r).into_owned();
            }
        }
        crate::safety::redact::redact_json(&mut self.details);
        self
    }

    pub fn is_safety_refusal(&self) -> bool {
        !self.ok
            && (matches!(
                self.status,
                AccessStatus::BlockedByGuardrail | AccessStatus::OsLocked
            ) || !self.guardrails_triggered.is_empty())
    }
}

/// Pre-config inspection snapshot that never invokes `Config::load()`.
#[derive(Debug, Clone)]
pub struct AccessConfigContext {
    pub cwd: PathBuf,
    pub home_dir: Option<PathBuf>,
    pub config_path: PathBuf,
    pub config_exists: bool,
    pub is_symlink: bool,
    pub is_non_regular: bool,
    pub parse_error: Option<String>,
    pub parsed_toml: Option<toml::Value>,
    pub endpoint: Option<String>,
    pub model: Option<String>,
    pub strict_permissions: bool,
    pub has_plaintext_api_key: bool,
    pub safety_allowed_paths: Option<Vec<String>>,
    pub safety_denied_paths: Option<Vec<String>>,
    pub yolo_sandbox: Option<bool>,
    pub yolo_sandbox_image: Option<String>,
    pub agent_offline_mode: Option<bool>,
    pub global_config_path: Option<PathBuf>,
    pub global_allowed_paths: Option<Vec<String>>,
    pub global_agent_offline_mode: Option<bool>,
    pub trust_file_path: Option<PathBuf>,
    pub trust_state: TrustState,
}

impl AccessConfigContext {
    /// Probe candidate configuration paths without calling `Config::load()`.
    pub fn probe(
        explicit_config: Option<&Path>,
        cwd: &Path,
        trust_file_override: Option<&Path>,
        home_override: Option<&Path>,
    ) -> Self {
        Self::probe_with_env(
            explicit_config,
            cwd,
            trust_file_override,
            home_override,
            None,
        )
    }

    /// Probe candidate configuration paths without calling `Config::load()`,
    /// consulting `env_override` (when provided) or process `SELFWARE_CONFIG`.
    pub fn probe_with_env(
        explicit_config: Option<&Path>,
        cwd: &Path,
        trust_file_override: Option<&Path>,
        home_override: Option<&Path>,
        env_override: Option<&BTreeMap<String, String>>,
    ) -> Self {
        let home_dir = home_override.map(Path::to_path_buf).or_else(dirs::home_dir);
        let global_cfg = home_dir
            .as_ref()
            .map(|h| h.join(".config").join("selfware").join("config.toml"));
        let local_default = cwd.join("selfware.toml");
        let env_config = match env_override {
            Some(map) => map.get("SELFWARE_CONFIG").cloned(),
            None => std::env::var("SELFWARE_CONFIG").ok(),
        }
        .map(|s| s.trim().to_string())
        .filter(|s| !s.is_empty())
        .map(PathBuf::from);

        let config_path = if let Some(explicit) = explicit_config {
            if explicit.is_relative() {
                cwd.join(explicit)
            } else {
                explicit.to_path_buf()
            }
        } else if let Some(env_cfg) = env_config {
            if env_cfg.is_relative() {
                cwd.join(env_cfg)
            } else {
                env_cfg
            }
        } else if std::fs::symlink_metadata(&local_default).is_ok() {
            local_default
        } else if let Some(ref global) = global_cfg {
            if std::fs::symlink_metadata(global).is_ok() {
                global.clone()
            } else {
                cwd.join("selfware.toml")
            }
        } else {
            cwd.join("selfware.toml")
        };

        let trust_file_path = trust_file_override
            .map(Path::to_path_buf)
            .or_else(|| home_override.map(|h| h.join(".selfware").join("trusted_repos")))
            .or_else(crate::config::trust::trusted_repos_file);

        let trust_state = match trust_file_path.as_deref() {
            Some(tf) => inspect_config_trust_in(tf, &config_path),
            None => inspect_config_trust(&config_path),
        };

        let mut ctx = Self {
            cwd: cwd.to_path_buf(),
            home_dir,
            config_path: config_path.clone(),
            config_exists: false,
            is_symlink: false,
            is_non_regular: false,
            parse_error: None,
            parsed_toml: None,
            endpoint: None,
            model: None,
            strict_permissions: std::env::var("SELFWARE_STRICT_PERMISSIONS")
                .map(|v| matches!(v.as_str(), "1" | "true" | "yes"))
                .unwrap_or(false),
            has_plaintext_api_key: false,
            safety_allowed_paths: None,
            safety_denied_paths: None,
            yolo_sandbox: None,
            yolo_sandbox_image: None,
            agent_offline_mode: None,
            global_config_path: global_cfg.clone(),
            global_allowed_paths: None,
            global_agent_offline_mode: None,
            trust_file_path,
            trust_state,
        };

        match read_regular_toml_capped(&config_path) {
            TomlReadOutcome::NotFound => {}
            TomlReadOutcome::Symlink => {
                ctx.config_exists = true;
                ctx.is_symlink = true;
            }
            TomlReadOutcome::NonRegular => {
                ctx.config_exists = true;
                ctx.is_non_regular = true;
            }
            TomlReadOutcome::Error(err) => {
                ctx.config_exists = true;
                ctx.parse_error = Some(err);
            }
            TomlReadOutcome::Parsed(val) => {
                ctx.config_exists = true;
                ctx.endpoint = val
                    .get("endpoint")
                    .and_then(|v| v.as_str())
                    .map(|s| s.trim().to_string())
                    .filter(|s| !s.is_empty());
                ctx.model = val
                    .get("model")
                    .and_then(|v| v.as_str())
                    .map(|s| s.trim().to_string())
                    .filter(|s| !s.is_empty());
                if let Some(strict) = val
                    .get("safety")
                    .and_then(|s| s.get("strict_permissions"))
                    .and_then(|v| v.as_bool())
                {
                    ctx.strict_permissions = ctx.strict_permissions || strict;
                }
                if let Some(raw_key) = val.get("api_key").and_then(|v| v.as_str()) {
                    if !is_placeholder_key(raw_key) {
                        ctx.has_plaintext_api_key = true;
                    }
                }
                ctx.safety_allowed_paths = extract_string_array(&val, "safety", "allowed_paths");
                ctx.safety_denied_paths = extract_string_array(&val, "safety", "denied_paths");
                ctx.yolo_sandbox = val
                    .get("yolo")
                    .and_then(|y| y.get("sandbox"))
                    .and_then(|v| v.as_bool());
                ctx.yolo_sandbox_image = val
                    .get("yolo")
                    .and_then(|y| y.get("sandbox_image"))
                    .and_then(|v| v.as_str())
                    .map(str::trim)
                    .filter(|s| !s.is_empty())
                    .map(str::to_string);
                ctx.agent_offline_mode = val
                    .get("agent")
                    .and_then(|a| a.get("offline_mode"))
                    .and_then(|v| v.as_bool());
                ctx.parsed_toml = Some(val);
            }
        }

        if let Some(ref global_path) = global_cfg {
            if global_path != &config_path {
                if let TomlReadOutcome::Parsed(gval) = read_regular_toml_capped(global_path) {
                    ctx.global_allowed_paths =
                        extract_string_array(&gval, "safety", "allowed_paths");
                    ctx.global_agent_offline_mode = gval
                        .get("agent")
                        .and_then(|a| a.get("offline_mode"))
                        .and_then(|v| v.as_bool());
                }
            }
        }

        ctx
    }
}

pub(crate) enum TomlReadOutcome {
    NotFound,
    Symlink,
    NonRegular,
    Error(String),
    Parsed(toml::Value),
}

pub(crate) fn read_regular_toml_capped(path: &Path) -> TomlReadOutcome {
    use std::io::Read;

    let meta = match std::fs::symlink_metadata(path) {
        Ok(m) => m,
        Err(e) if e.kind() == std::io::ErrorKind::NotFound => return TomlReadOutcome::NotFound,
        Err(e) => {
            return TomlReadOutcome::Error(format!("cannot inspect '{}': {e}", path.display()))
        }
    };
    if meta.file_type().is_symlink() {
        return TomlReadOutcome::Symlink;
    }
    if !meta.file_type().is_file() {
        return TomlReadOutcome::NonRegular;
    }
    if meta.len() > MAX_ACCESS_CONFIG_BYTES {
        return TomlReadOutcome::Error(format!(
            "config '{}' exceeds {} byte cap",
            path.display(),
            MAX_ACCESS_CONFIG_BYTES
        ));
    }
    let mut options = std::fs::OpenOptions::new();
    options.read(true);
    #[cfg(unix)]
    {
        use std::os::unix::fs::OpenOptionsExt;
        options.custom_flags(libc::O_NOFOLLOW | libc::O_CLOEXEC | libc::O_NONBLOCK);
    }
    let file = match options.open(path) {
        Ok(f) => f,
        Err(e) => return TomlReadOutcome::Error(format!("cannot open '{}': {e}", path.display())),
    };
    if !file.metadata().is_ok_and(|m| m.file_type().is_file()) {
        return TomlReadOutcome::NonRegular;
    }
    let mut buf = Vec::new();
    if let Err(e) = file.take(MAX_ACCESS_CONFIG_BYTES + 1).read_to_end(&mut buf) {
        return TomlReadOutcome::Error(format!("cannot read '{}': {e}", path.display()));
    }
    if buf.len() as u64 > MAX_ACCESS_CONFIG_BYTES {
        return TomlReadOutcome::Error(format!(
            "config '{}' exceeds {} byte cap",
            path.display(),
            MAX_ACCESS_CONFIG_BYTES
        ));
    }
    let text = match String::from_utf8(buf) {
        Ok(s) => s,
        Err(_) => {
            return TomlReadOutcome::Error(format!(
                "config '{}' is not valid UTF-8",
                path.display()
            ))
        }
    };
    match toml::from_str::<toml::Value>(&text) {
        Ok(v) => TomlReadOutcome::Parsed(v),
        Err(e) => TomlReadOutcome::Error(format!("invalid TOML in '{}': {e}", path.display())),
    }
}

fn extract_string_array(val: &toml::Value, section: &str, key: &str) -> Option<Vec<String>> {
    val.get(section)?.get(key)?.as_array().map(|arr| {
        arr.iter()
            .filter_map(|item| item.as_str().map(str::to_string))
            .collect()
    })
}

pub(crate) fn is_placeholder_key(val: &str) -> bool {
    let trimmed = val.trim();
    trimmed.is_empty()
        || trimmed.eq_ignore_ascii_case("empty")
        || trimmed.eq_ignore_ascii_case("none")
        || trimmed.eq_ignore_ascii_case("null")
        || (trimmed.starts_with("${") && trimmed.ends_with('}'))
        || (trimmed.starts_with('$') && trimmed.len() > 1 && !trimmed.contains(' '))
        || trimmed.starts_with("env:")
}

/// Target list for `set folder`.
#[derive(Debug, Clone, Copy, PartialEq, Eq, Serialize, Deserialize)]
#[serde(rename_all = "snake_case")]
pub enum FolderListTarget {
    Allowed,
    Denied,
}

/// Mutation action for `set folder`.
#[derive(Debug, Clone, Copy, PartialEq, Eq, Serialize, Deserialize)]
#[serde(rename_all = "snake_case")]
pub enum FolderAction {
    Add,
    Remove,
}

/// Request parameters for [`check_access`].
#[derive(Debug, Clone)]
pub struct AccessCheckRequest {
    pub kind: AccessKind,
    pub path: Option<String>,
    pub endpoint: Option<String>,
    pub config_path: Option<PathBuf>,
    pub cwd: PathBuf,
    pub serial: Option<String>,
    pub allow_network: bool,
    pub skip_adb: bool,
    pub skip_keyring: bool,
    pub live_os_probe: bool,
    pub simulated: bool,
    pub env_override: Option<BTreeMap<String, String>>,
    pub trust_file_override: Option<PathBuf>,
    pub home_override: Option<PathBuf>,
    pub tmp_dir_override: Option<PathBuf>,
    pub boot_dir_override: Option<PathBuf>,
    pub symlink_targets: BTreeMap<String, String>,
}

impl AccessCheckRequest {
    pub fn for_cwd(kind: AccessKind, cwd: PathBuf) -> Self {
        Self {
            kind,
            path: None,
            endpoint: None,
            config_path: None,
            cwd,
            serial: None,
            allow_network: false,
            skip_adb: false,
            skip_keyring: false,
            live_os_probe: false,
            simulated: false,
            env_override: None,
            trust_file_override: None,
            home_override: None,
            tmp_dir_override: None,
            boot_dir_override: None,
            symlink_targets: BTreeMap::new(),
        }
    }
}

/// Request parameters for [`set_access`].
#[derive(Debug, Clone)]
pub struct AccessSetRequest {
    pub kind: AccessKind,
    pub target: String,
    pub value: Option<String>,
    pub list: FolderListTarget,
    pub folder_action: FolderAction,
    pub revoke_trust: bool,
    pub apply: bool,
    pub allow_plaintext_remote: bool,
    pub trust_confirmed: bool,
    pub app_in_foreground: bool,
    pub user_confirmed: bool,
    pub http_proxy: Option<String>,
    pub https_proxy: Option<String>,
    pub all_proxy: Option<String>,
    pub no_proxy: Option<String>,
    pub ssl_cert_file: Option<String>,
    pub ssl_cert_dir: Option<String>,
    pub requests_ca_bundle: Option<String>,
    pub config_path: Option<PathBuf>,
    pub cwd: PathBuf,
    pub simulated: bool,
    pub env_override: Option<BTreeMap<String, String>>,
    pub trust_file_override: Option<PathBuf>,
    pub home_override: Option<PathBuf>,
    pub symlink_targets: BTreeMap<String, String>,
}

impl AccessSetRequest {
    pub fn dry_run(kind: AccessKind, target: impl Into<String>, cwd: PathBuf) -> Self {
        Self {
            kind,
            target: target.into(),
            value: None,
            list: FolderListTarget::Allowed,
            folder_action: FolderAction::Add,
            revoke_trust: false,
            apply: false,
            allow_plaintext_remote: false,
            trust_confirmed: false,
            app_in_foreground: true,
            user_confirmed: false,
            http_proxy: None,
            https_proxy: None,
            all_proxy: None,
            no_proxy: None,
            ssl_cert_file: None,
            ssl_cert_dir: None,
            requests_ca_bundle: None,
            config_path: None,
            cwd,
            simulated: false,
            env_override: None,
            trust_file_override: None,
            home_override: None,
            symlink_targets: BTreeMap::new(),
        }
    }
}

pub(crate) fn access_status_severity(status: AccessStatus) -> u8 {
    match status {
        AccessStatus::Ok | AccessStatus::Applied | AccessStatus::DryRunPlanned => 0,
        AccessStatus::NeedsSetup
        | AccessStatus::Unverified
        | AccessStatus::SimulatedNoOp
        | AccessStatus::Unapplied => 1,
        AccessStatus::Untrusted | AccessStatus::StaleTrust => 2,
        AccessStatus::Misconfigured | AccessStatus::Error => 3,
        AccessStatus::BlockedByGuardrail | AccessStatus::OsLocked => 4,
    }
}

/// Inspect access readiness across a single domain or `AccessKind::All`.
pub async fn check_access(req: &AccessCheckRequest) -> AccessReport {
    let ctx = AccessConfigContext::probe_with_env(
        req.config_path.as_deref(),
        &req.cwd,
        req.trust_file_override.as_deref(),
        req.home_override.as_deref(),
        req.env_override.as_ref(),
    );

    let report = match req.kind {
        AccessKind::Api | AccessKind::Endpoint => api::check_api(req, &ctx).await,
        AccessKind::Proxy => proxy::check_proxy(req, &ctx),
        AccessKind::Folder => folder::check_folder(req, &ctx),
        AccessKind::Trust => trust::check_trust(req, &ctx),
        AccessKind::Device => device::check_device(req, &ctx).await,
        AccessKind::All => {
            let api_rep = api::check_api(req, &ctx).await;
            let proxy_rep = proxy::check_proxy(req, &ctx);
            let folder_rep = folder::check_folder(req, &ctx);
            let trust_rep = trust::check_trust(req, &ctx);
            let device_rep = device::check_device(req, &ctx).await;

            let parts = [api_rep, proxy_rep, folder_rep, trust_rep, device_rep];
            let all_ok = parts.iter().all(|r| r.ok && r.status == AccessStatus::Ok);
            let mut guardrails = Vec::new();
            let mut remediation = Vec::new();
            let mut checks = Vec::new();
            let mut worst_status = AccessStatus::Ok;

            for p in &parts {
                for g in &p.guardrails_triggered {
                    if !guardrails.contains(g) {
                        guardrails.push(g.clone());
                    }
                }
                for r in &p.remediation {
                    if !remediation.contains(r) {
                        remediation.push(r.clone());
                    }
                }
                if (!p.ok || p.status != AccessStatus::Ok)
                    && (worst_status == AccessStatus::Ok
                        || access_status_severity(p.status) > access_status_severity(worst_status))
                {
                    worst_status = p.status;
                }
                checks.push(AccessSubCheck {
                    id: p.kind.as_str().to_string(),
                    kind: p.kind,
                    ok: p.ok,
                    status: p.status,
                    summary: p.action_taken.clone(),
                    guardrails_triggered: p.guardrails_triggered.clone(),
                    remediation: p.remediation.clone(),
                });
            }

            let failing_names: Vec<&str> = parts
                .iter()
                .filter(|p| !p.ok || p.status != AccessStatus::Ok)
                .map(|p| p.kind.as_str())
                .collect();
            let action_taken = if all_ok {
                "All access domains checked cleanly (api, proxy, folder, trust, device)."
                    .to_string()
            } else {
                format!(
                    "Access check completed with issues in: {}.",
                    failing_names.join(", ")
                )
            };

            AccessReport {
                ok: all_ok,
                kind: AccessKind::All,
                status: worst_status,
                action_taken,
                guardrails_triggered: guardrails,
                remediation,
                checks,
                details: serde_json::json!({
                    "config_path": ctx.config_path.display().to_string(),
                    "config_exists": ctx.config_exists,
                    "trust_state": ctx.trust_state,
                }),
            }
        }
    };

    report.redacted()
}

/// Validate (and when `req.apply` is true, persist) a guarded access change.
pub async fn set_access(req: &AccessSetRequest) -> AccessReport {
    let ctx = AccessConfigContext::probe_with_env(
        req.config_path.as_deref(),
        &req.cwd,
        req.trust_file_override.as_deref(),
        req.home_override.as_deref(),
        req.env_override.as_ref(),
    );

    let report = match req.kind {
        AccessKind::Api | AccessKind::Endpoint => api::set_api_key(req, &ctx),
        AccessKind::Proxy => proxy::set_proxy(req, &ctx),
        AccessKind::Folder => folder::set_folder(req, &ctx),
        AccessKind::Trust => trust::set_trust(req, &ctx),
        AccessKind::Device => device::set_device(req, &ctx),
        AccessKind::All => AccessReport {
            ok: false,
            kind: AccessKind::All,
            status: AccessStatus::Misconfigured,
            action_taken: "Refused `access set` with kind `all`: specify a concrete target kind (`api-key`, `folder`, `trust`, `proxy`, or `device`).".to_string(),
            guardrails_triggered: vec!["ambiguous_set_kind".to_string()],
            remediation: vec![
                "Specify one of: `api-key`, `folder`, `trust`, `proxy`, or `device`.".to_string(),
            ],
            checks: Vec::new(),
            details: serde_json::Value::Null,
        },
    };

    report.redacted()
}

#[cfg(test)]
#[path = "../../tests/unit/access/access_test.rs"]
mod tests;
