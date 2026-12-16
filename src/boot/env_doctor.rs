//! Comprehensive environment preflight & live endpoint-failure diagnostic toolkit.
//!
//! Designed to run hermetically (accepting explicit [`EnvironmentPreflightInput`]
//! with zero global environment mutation) as well as live against the host via
//! [`EnvironmentPreflightInput::from_host`].
//!
//! Honest-status & secret-hygiene guarantees (`AGENTS.md` Rules 3 & 5):
//! - Every precheck reports measured filesystem, process, config, or network state.
//! - Credentials (`user:pass@` in proxy/endpoint URLs, `api_key`, and
//!   `SELFWARE_API_KEY` / `OPENROUTER_API_KEY` / `OPENAI_API_KEY`) are never
//!   printed, returned in findings, or serialized.

use std::collections::BTreeMap;
use std::fmt;
use std::io::Read;
use std::path::{Path, PathBuf};
use std::time::{Duration, Instant};

use serde::{Deserialize, Serialize, Serializer};

use super::chat;
use super::model;

/// Environment variables captured by [`EnvironmentPreflightInput::from_host`].
const CAPTURED_ENV_KEYS: &[&str] = &[
    "HTTP_PROXY",
    "HTTPS_PROXY",
    "ALL_PROXY",
    "NO_PROXY",
    "http_proxy",
    "https_proxy",
    "all_proxy",
    "no_proxy",
    "SSL_CERT_FILE",
    "SSL_CERT_DIR",
    "REQUESTS_CA_BUNDLE",
    "TMPDIR",
    "TEMP",
    "TMP",
    "PATH",
    "SELFWARE_API_KEY",
    "OPENROUTER_API_KEY",
    "OPENAI_API_KEY",
    "SELFWARE_ENGINE_DEVICE",
    "SELFWARE_KV_PRECISION",
    "SELFWARE_USE_LLAMA_SERVER",
];

const PROXY_ENV_KEYS: &[&str] = &[
    "HTTP_PROXY",
    "HTTPS_PROXY",
    "ALL_PROXY",
    "http_proxy",
    "https_proxy",
    "all_proxy",
];

const API_KEY_ENV_KEYS: &[&str] = &["SELFWARE_API_KEY", "OPENROUTER_API_KEY", "OPENAI_API_KEY"];

/// Maximum bytes read from a candidate config file during preflight inspection.
const MAX_CONFIG_INSPECT_BYTES: u64 = 2 * 1024 * 1024;

/// Severity of an individual environment preflight finding.
#[derive(Debug, Clone, Copy, PartialEq, Eq, Serialize, Deserialize)]
pub enum EnvCheckSeverity {
    Pass,
    Warn,
    Fail,
}

impl EnvCheckSeverity {
    /// Human-readable uppercase badge (`PASS`, `WARN`, `FAIL`).
    pub fn label(self) -> &'static str {
        match self {
            Self::Pass => "PASS",
            Self::Warn => "WARN",
            Self::Fail => "FAIL",
        }
    }
}

/// Functional category of an environment preflight check.
#[derive(Debug, Clone, Copy, PartialEq, Eq, Serialize, Deserialize)]
pub enum EnvCheckCategory {
    NetworkProxy,
    TlsCerts,
    LocalPorts,
    FilesystemAndPermissions,
    ConfigAndAuth,
    EndpointProbe,
    HardwareAndRuntime,
}

impl EnvCheckCategory {
    /// Short human-readable label for rendered reports.
    pub fn label(self) -> &'static str {
        match self {
            Self::NetworkProxy => "Network & Proxy",
            Self::TlsCerts => "TLS Certificates",
            Self::LocalPorts => "Local Ports",
            Self::FilesystemAndPermissions => "Filesystem & Permissions",
            Self::ConfigAndAuth => "Config & Auth",
            Self::EndpointProbe => "Endpoint Probe",
            Self::HardwareAndRuntime => "Hardware & Runtime",
        }
    }
}

/// Fine-grained failure taxonomy for live OpenAI-compatible endpoint probes.
#[derive(Debug, Clone, Copy, PartialEq, Eq, Serialize, Deserialize)]
pub enum EndpointFailureClass {
    Healthy,
    ConnectionRefused,
    AuthUnauthorized,
    MissingV1Path404,
    RateLimited429,
    TunnelBadGateway5xx,
    HtmlInterstitial,
    ModelMismatch,
    StubNotNeural,
    ProxyLocalhostTrap,
    TlsOrCertError,
    DnsOrNetworkUnreachable,
    Unknown,
}

impl EndpointFailureClass {
    /// Canonical snake_case identifier for telemetry and structured output.
    pub fn as_str(self) -> &'static str {
        match self {
            Self::Healthy => "healthy",
            Self::ConnectionRefused => "connection_refused",
            Self::AuthUnauthorized => "auth_unauthorized",
            Self::MissingV1Path404 => "missing_v1_path_404",
            Self::RateLimited429 => "rate_limited_429",
            Self::TunnelBadGateway5xx => "tunnel_bad_gateway_5xx",
            Self::HtmlInterstitial => "html_interstitial",
            Self::ModelMismatch => "model_mismatch",
            Self::StubNotNeural => "stub_not_neural",
            Self::ProxyLocalhostTrap => "proxy_localhost_trap",
            Self::TlsOrCertError => "tls_or_cert_error",
            Self::DnsOrNetworkUnreachable => "dns_or_network_unreachable",
            Self::Unknown => "unknown",
        }
    }
}

/// One structured finding produced by [`run_environment_preflight`].
#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
pub struct EnvFinding {
    pub id: String,
    pub category: EnvCheckCategory,
    pub severity: EnvCheckSeverity,
    pub summary: String,
    pub remediation: String,
}

/// Structured result of probing a live LLM endpoint via [`diagnose_endpoint_live`].
#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
pub struct EndpointDiagnostic {
    pub endpoint: String,
    pub reachable: bool,
    pub failure_class: EndpointFailureClass,
    pub http_status: Option<u16>,
    pub served_models: Vec<String>,
    pub latency_ms: Option<u64>,
    pub detail: String,
    pub remediation: Option<String>,
}

/// Hermetic or host-captured input snapshot for environment preflight checks.
///
/// `api_key` is excluded from serialization and redacted in `Debug` output;
/// secret environment variables and embedded URL credentials in `env_vars` and
/// `endpoint` are similarly redacted on serialization and debug formatting.
#[derive(Clone, Serialize, Deserialize)]
pub struct EnvironmentPreflightInput {
    #[serde(serialize_with = "serialize_redacted_env_vars")]
    pub env_vars: BTreeMap<String, String>,
    pub boot_dir: PathBuf,
    pub config_path: Option<PathBuf>,
    pub tmp_dir: PathBuf,
    pub workspace_dir: PathBuf,
    #[serde(serialize_with = "serialize_redacted_endpoint")]
    pub endpoint: Option<String>,
    pub expected_model: Option<String>,
    #[serde(skip)]
    pub api_key: Option<String>,
    pub context_length: Option<usize>,
    pub max_tokens: Option<usize>,
    pub check_loopback_bind: bool,
    pub check_ulimit_fd: bool,
}

impl fmt::Debug for EnvironmentPreflightInput {
    fn fmt(&self, f: &mut fmt::Formatter<'_>) -> fmt::Result {
        let redacted_env: BTreeMap<&str, String> = self
            .env_vars
            .iter()
            .map(|(k, v)| (k.as_str(), redact_env_var_value(k, v)))
            .collect();
        let redacted_ep = self.endpoint.as_deref().map(sanitize_url_for_display);
        f.debug_struct("EnvironmentPreflightInput")
            .field("env_vars", &redacted_env)
            .field("boot_dir", &self.boot_dir)
            .field("config_path", &self.config_path)
            .field("tmp_dir", &self.tmp_dir)
            .field("workspace_dir", &self.workspace_dir)
            .field("endpoint", &redacted_ep)
            .field("expected_model", &self.expected_model)
            .field("api_key", &self.api_key.as_ref().map(|_| "[REDACTED]"))
            .field("context_length", &self.context_length)
            .field("max_tokens", &self.max_tokens)
            .field("check_loopback_bind", &self.check_loopback_bind)
            .field("check_ulimit_fd", &self.check_ulimit_fd)
            .finish()
    }
}

impl EnvironmentPreflightInput {
    /// Capture an [`EnvironmentPreflightInput`] snapshot from the current host
    /// without mutating global environment variables.
    ///
    /// Only the curated allowlist of proxy, TLS, temp/path, and runtime
    /// environment variables is inspected; secret API key variables are stored
    /// only as a non-empty `[SET]` presence sentinel so raw key material is
    /// never retained in `env_vars`.
    pub fn from_host(
        boot_dir: PathBuf,
        config_path: Option<PathBuf>,
        endpoint: Option<String>,
        expected_model: Option<String>,
        api_key: Option<String>,
    ) -> Self {
        let mut env_vars = BTreeMap::new();
        for &key in CAPTURED_ENV_KEYS {
            if let Ok(val) = std::env::var(key) {
                if is_secret_env_key(key) {
                    if !val.trim().is_empty() {
                        env_vars.insert(key.to_string(), "[SET]".to_string());
                    }
                } else if is_proxy_env_key(key) {
                    if !val.trim().is_empty() {
                        env_vars.insert(key.to_string(), sanitize_url_for_display(&val));
                    }
                } else {
                    env_vars.insert(key.to_string(), val);
                }
            }
        }
        // Windows often exposes `Path` instead of `PATH`.
        if !env_vars.contains_key("PATH") {
            if let Ok(val) = std::env::var("Path") {
                env_vars.insert("PATH".to_string(), val);
            }
        }

        let tmp_dir = resolve_tmp_dir_from_env(&env_vars);
        let workspace_dir = std::env::current_dir().unwrap_or_else(|_| PathBuf::from("."));

        Self {
            env_vars,
            boot_dir,
            config_path,
            tmp_dir,
            workspace_dir,
            endpoint,
            expected_model,
            api_key,
            context_length: None,
            max_tokens: None,
            check_loopback_bind: true,
            check_ulimit_fd: true,
        }
    }
}

/// Aggregated report returned by [`run_environment_preflight`] and
/// [`run_full_environment_preflight_async`].
#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
pub struct EnvironmentPreflightReport {
    pub findings: Vec<EnvFinding>,
    pub endpoint: Option<EndpointDiagnostic>,
    pub ok: bool,
    pub pass_count: usize,
    pub warn_count: usize,
    pub fail_count: usize,
}

impl EnvironmentPreflightReport {
    fn from_findings(findings: Vec<EnvFinding>, endpoint: Option<EndpointDiagnostic>) -> Self {
        let mut report = Self {
            findings,
            endpoint,
            ok: true,
            pass_count: 0,
            warn_count: 0,
            fail_count: 0,
        };
        report.recompute_counts();
        report
    }

    fn recompute_counts(&mut self) {
        self.pass_count = self
            .findings
            .iter()
            .filter(|f| f.severity == EnvCheckSeverity::Pass)
            .count();
        self.warn_count = self
            .findings
            .iter()
            .filter(|f| f.severity == EnvCheckSeverity::Warn)
            .count();
        self.fail_count = self
            .findings
            .iter()
            .filter(|f| f.severity == EnvCheckSeverity::Fail)
            .count();
        self.ok = self.fail_count == 0;
    }
}

fn is_secret_env_key(key: &str) -> bool {
    let upper = key.to_ascii_uppercase();
    API_KEY_ENV_KEYS.contains(&upper.as_str())
        || upper.contains("API_KEY")
        || upper.contains("SECRET")
        || upper.contains("TOKEN")
        || upper.contains("PASSWORD")
}

fn is_proxy_env_key(key: &str) -> bool {
    PROXY_ENV_KEYS.iter().any(|k| k.eq_ignore_ascii_case(key))
}

fn redact_env_var_value(key: &str, value: &str) -> String {
    if is_secret_env_key(key) {
        if value.trim().is_empty() {
            String::new()
        } else {
            "[REDACTED]".to_string()
        }
    } else if is_proxy_env_key(key) {
        sanitize_url_for_display(value)
    } else {
        crate::safety::redact::redact_secrets(value).into_owned()
    }
}

fn serialize_redacted_env_vars<S>(
    env_vars: &BTreeMap<String, String>,
    serializer: S,
) -> Result<S::Ok, S::Error>
where
    S: Serializer,
{
    let redacted: BTreeMap<&str, String> = env_vars
        .iter()
        .map(|(k, v)| (k.as_str(), redact_env_var_value(k, v)))
        .collect();
    redacted.serialize(serializer)
}

fn serialize_redacted_endpoint<S>(
    endpoint: &Option<String>,
    serializer: S,
) -> Result<S::Ok, S::Error>
where
    S: Serializer,
{
    let redacted = endpoint.as_deref().map(sanitize_url_for_display);
    redacted.serialize(serializer)
}

fn resolve_tmp_dir_from_env(env_vars: &BTreeMap<String, String>) -> PathBuf {
    let keys: &[&str] = if cfg!(windows) {
        &["TMP", "TEMP", "TMPDIR"]
    } else {
        &["TMPDIR"]
    };
    for &key in keys {
        if let Some(val) = env_vars.get(key) {
            let trimmed = val.trim();
            if !trimmed.is_empty() {
                return PathBuf::from(trimmed);
            }
        }
    }
    std::env::temp_dir()
}

fn env_non_empty(env_vars: &BTreeMap<String, String>, key: &str) -> bool {
    env_vars.get(key).is_some_and(|v| !v.trim().is_empty())
}

/// Redact embedded `user:pass@` userinfo, query parameters, and any secret
/// patterns from a URL or proxy string before rendering it in diagnostics.
pub(crate) fn sanitize_url_for_display(raw: &str) -> String {
    let trimmed = raw.trim();
    if trimmed.is_empty() {
        return String::new();
    }

    let stripped = if let Ok(mut parsed) = url::Url::parse(trimmed) {
        let had_userinfo = !parsed.username().is_empty() || parsed.password().is_some();
        if had_userinfo {
            let _ = parsed.set_password(None);
            let _ = parsed.set_username("");
        }
        if parsed.query().is_some() {
            parsed.set_query(None);
        }
        let mut s = parsed.to_string();
        if trimmed.ends_with('/') {
            // preserve trailing slash only if originally present
        } else if s.ends_with('/') && parsed.path() == "/" && !trimmed.contains("://") {
            s.pop();
        }
        if had_userinfo {
            format!("{s} (credentials redacted)")
        } else {
            s
        }
    } else if !trimmed.contains("://") {
        // Handle schemeless proxy values such as `alice:secret@proxy.corp:8080`.
        if let Ok(mut parsed) = url::Url::parse(&format!("http://{trimmed}")) {
            let had_userinfo = !parsed.username().is_empty() || parsed.password().is_some();
            if had_userinfo {
                let _ = parsed.set_password(None);
                let _ = parsed.set_username("");
                let host = parsed.host_str().unwrap_or("");
                let port = parsed.port().map(|p| format!(":{p}")).unwrap_or_default();
                format!("{host}{port} (credentials redacted)")
            } else {
                trimmed.to_string()
            }
        } else if let Some((_, after_at)) = trimmed.split_once('@') {
            format!("[REDACTED]@{after_at}")
        } else {
            trimmed.to_string()
        }
    } else if let Some((scheme, rest)) = trimmed.split_once("://") {
        // Malformed URL with `://`: redact everything before `@` inside authority.
        let authority_end = rest.find(['/', '?', '#']).unwrap_or(rest.len());
        let (authority, tail) = rest.split_at(authority_end);
        if let Some((_, host_part)) = authority.rsplit_once('@') {
            format!("{scheme}://{host_part}{tail} (credentials redacted)")
        } else {
            trimmed.to_string()
        }
    } else {
        trimmed.to_string()
    };

    crate::safety::redact::redact_secrets(&stripped).into_owned()
}

/// Detect embedded userinfo credentials in an endpoint URL (both parseable URLs
/// and malformed `scheme://user:pass@host` strings).
pub(crate) fn url_has_embedded_credentials(raw: &str) -> bool {
    let trimmed = raw.trim();
    if crate::config::endpoint_has_userinfo(trimmed) {
        return true;
    }
    if let Some((_, rest)) = trimmed.split_once("://") {
        let authority_end = rest.find(['/', '?', '#']).unwrap_or(rest.len());
        rest[..authority_end].contains('@')
    } else {
        false
    }
}

/// Return `true` when `endpoint` targets an IPv6 loopback or unspecified bind
/// address (`[::1]` or `[::]`) where `NO_PROXY` must include `::1` (or `*`).
pub(crate) fn endpoint_is_ipv6_loopback(endpoint: &str) -> bool {
    let Ok(url) = url::Url::parse(endpoint.trim()) else {
        return false;
    };
    matches!(
        url.host(),
        Some(url::Host::Ipv6(ip)) if ip.is_loopback() || ip.is_unspecified()
    )
}

/// Return `true` when `NO_PROXY` / `no_proxy` bypasses IPv4 loopback
/// (`127.0.0.1` and `localhost`), and — when `endpoint` targets IPv6 loopback
/// (`[::1]` / `[::]`) — also bypasses `::1` / `[::1]` (or uses wildcard `*`).
pub(crate) fn no_proxy_bypasses_loopback_for_endpoint(
    env_vars: &BTreeMap<String, String>,
    endpoint: Option<&str>,
) -> bool {
    let mut has_127 = false;
    let mut has_localhost = false;
    let mut has_ipv6_loopback = false;
    let need_ipv6 = endpoint.is_some_and(endpoint_is_ipv6_loopback);

    for key in ["NO_PROXY", "no_proxy"] {
        let Some(raw) = env_vars.get(key) else {
            continue;
        };
        for token in raw.split(',') {
            let entry = token.trim().to_ascii_lowercase();
            if entry.is_empty() {
                continue;
            }
            if entry == "*" {
                return true;
            }
            if entry == "127.0.0.1" || entry == "127.0.0.0/8" {
                has_127 = true;
            }
            if entry == "localhost" || entry == ".localhost" {
                has_localhost = true;
            }
            if matches!(entry.as_str(), "::1" | "[::1]" | "::1/128" | "[::1]/128") {
                has_ipv6_loopback = true;
            }
        }
    }

    has_127 && has_localhost && (!need_ipv6 || has_ipv6_loopback)
}

/// Return `true` when any HTTP/HTTPS/ALL proxy variable is set without a
/// loopback bypass in `NO_PROXY` / `no_proxy`.
pub(crate) fn has_proxy_localhost_trap(env_vars: &BTreeMap<String, String>) -> bool {
    has_proxy_localhost_trap_for_endpoint(env_vars, None)
}

/// Endpoint-aware variant of [`has_proxy_localhost_trap`]: additionally
/// requires `::1` / `[::1]` in `NO_PROXY` when `endpoint` targets IPv6 loopback.
pub(crate) fn has_proxy_localhost_trap_for_endpoint(
    env_vars: &BTreeMap<String, String>,
    endpoint: Option<&str>,
) -> bool {
    let any_proxy = PROXY_ENV_KEYS.iter().any(|k| env_non_empty(env_vars, k));
    any_proxy && !no_proxy_bypasses_loopback_for_endpoint(env_vars, endpoint)
}

fn nearest_existing_ancestor(path: &Path) -> Option<PathBuf> {
    let mut cur = path.parent();
    while let Some(dir) = cur {
        if dir.exists() {
            return Some(dir.to_path_buf());
        }
        cur = dir.parent();
    }
    None
}

pub(crate) fn check_proxy_localhost_trap_for_endpoint(
    env_vars: &BTreeMap<String, String>,
    endpoint: Option<&str>,
    findings: &mut Vec<EnvFinding>,
) {
    let active_proxies: Vec<String> = PROXY_ENV_KEYS
        .iter()
        .filter_map(|&key| {
            env_vars
                .get(key)
                .map(|v| v.trim())
                .filter(|v| !v.is_empty())
                .map(|v| format!("{key}={}", sanitize_url_for_display(v)))
        })
        .collect();

    if active_proxies.is_empty() {
        findings.push(EnvFinding {
            id: "proxy_clean".to_string(),
            category: EnvCheckCategory::NetworkProxy,
            severity: EnvCheckSeverity::Pass,
            summary: "No HTTP/HTTPS/ALL proxy variables set; loopback traffic goes direct."
                .to_string(),
            remediation: String::new(),
        });
        return;
    }

    let proxy_list = active_proxies.join(", ");
    if !no_proxy_bypasses_loopback_for_endpoint(env_vars, endpoint) {
        let current_no_proxy = env_vars
            .get("NO_PROXY")
            .or_else(|| env_vars.get("no_proxy"))
            .map(|s| s.trim())
            .filter(|s| !s.is_empty())
            .unwrap_or("<unset>");
        let need_ipv6 = endpoint.is_some_and(endpoint_is_ipv6_loopback);
        let summary = if need_ipv6 {
            format!(
                "Proxy configured ({proxy_list}) without IPv6 loopback bypass (`::1`) in NO_PROXY={current_no_proxy}; IPv6 local endpoint traffic will be routed through the corporate proxy."
            )
        } else {
            format!(
                "Proxy configured ({proxy_list}) without loopback bypass (NO_PROXY={current_no_proxy}); local servers (127.0.0.1:8787, Ollama, vLLM) will be routed through the corporate proxy."
            )
        };
        findings.push(EnvFinding {
            id: "proxy_localhost_trap".to_string(),
            category: EnvCheckCategory::NetworkProxy,
            severity: EnvCheckSeverity::Fail,
            summary,
            remediation: "export NO_PROXY=\"127.0.0.1,localhost,::1\"".to_string(),
        });
    } else {
        findings.push(EnvFinding {
            id: "proxy_localhost_trap".to_string(),
            category: EnvCheckCategory::NetworkProxy,
            severity: EnvCheckSeverity::Pass,
            summary: format!(
                "Proxy configured ({proxy_list}) with loopback bypass in NO_PROXY (127.0.0.1 and localhost)."
            ),
            remediation: String::new(),
        });
    }
}

pub(crate) fn check_tls_ca_bundle(
    env_vars: &BTreeMap<String, String>,
    findings: &mut Vec<EnvFinding>,
) {
    let mut checked_any = false;
    for (var, expect_dir) in [
        ("SSL_CERT_FILE", false),
        ("SSL_CERT_DIR", true),
        ("REQUESTS_CA_BUNDLE", false),
    ] {
        let Some(raw) = env_vars.get(var) else {
            continue;
        };
        let trimmed = raw.trim();
        if trimmed.is_empty() {
            continue;
        }
        checked_any = true;
        let path = Path::new(trimmed);
        let check_result: Result<(), String> = if expect_dir {
            match std::fs::metadata(path) {
                Ok(meta) if meta.is_dir() => std::fs::read_dir(path)
                    .map(|_| ())
                    .map_err(|e| format!("directory is not readable ({e})")),
                Ok(_) => Err("path exists but is not a directory".to_string()),
                Err(e) => Err(format!("path does not exist or cannot be inspected ({e})")),
            }
        } else {
            match std::fs::metadata(path) {
                Ok(meta) if meta.is_file() => std::fs::File::open(path)
                    .map(|_| ())
                    .map_err(|e| format!("file is not readable ({e})")),
                Ok(_) => Err("path exists but is not a regular file".to_string()),
                Err(e) => Err(format!("path does not exist or cannot be inspected ({e})")),
            }
        };

        match check_result {
            Ok(()) => findings.push(EnvFinding {
                id: "tls_ca_bundle".to_string(),
                category: EnvCheckCategory::TlsCerts,
                severity: EnvCheckSeverity::Pass,
                summary: format!("{var} points to a readable TLS CA path ({trimmed})."),
                remediation: String::new(),
            }),
            Err(reason) => findings.push(EnvFinding {
                id: "broken_ssl_cert_path".to_string(),
                category: EnvCheckCategory::TlsCerts,
                severity: EnvCheckSeverity::Fail,
                summary: format!("{var} is set to `{trimmed}`, but {reason}."),
                remediation: format!(
                    "unset {var}   # or point {var} to a valid readable CA certificate {}",
                    if expect_dir { "directory" } else { "PEM file" }
                ),
            }),
        }
    }

    if !checked_any {
        findings.push(EnvFinding {
            id: "tls_ca_bundle".to_string(),
            category: EnvCheckCategory::TlsCerts,
            severity: EnvCheckSeverity::Pass,
            summary: "No custom SSL_CERT_FILE/SSL_CERT_DIR/REQUESTS_CA_BUNDLE overrides; using system trust store."
                .to_string(),
            remediation: String::new(),
        });
    }
}

pub(crate) fn check_tmpdir_writable(tmp_dir: &Path, findings: &mut Vec<EnvFinding>) {
    if !tmp_dir.is_dir() {
        findings.push(EnvFinding {
            id: "unwritable_tmpdir".to_string(),
            category: EnvCheckCategory::FilesystemAndPermissions,
            severity: EnvCheckSeverity::Fail,
            summary: format!(
                "Temporary directory `{}` does not exist or is not a directory.",
                tmp_dir.display()
            ),
            remediation: "mkdir -p \"$HOME/tmp\" && export TMPDIR=\"$HOME/tmp\"".to_string(),
        });
        return;
    }
    match tempfile::NamedTempFile::new_in(tmp_dir) {
        Ok(probe) => {
            drop(probe);
            findings.push(EnvFinding {
                id: "tmpdir_writable".to_string(),
                category: EnvCheckCategory::FilesystemAndPermissions,
                severity: EnvCheckSeverity::Pass,
                summary: format!("Temporary directory `{}` is writable.", tmp_dir.display()),
                remediation: String::new(),
            });
        }
        Err(e) => {
            findings.push(EnvFinding {
                id: "unwritable_tmpdir".to_string(),
                category: EnvCheckCategory::FilesystemAndPermissions,
                severity: EnvCheckSeverity::Fail,
                summary: format!(
                    "Temporary directory `{}` is not writable ({e}).",
                    tmp_dir.display()
                ),
                remediation: "mkdir -p \"$HOME/tmp\" && export TMPDIR=\"$HOME/tmp\"".to_string(),
            });
        }
    }
}

fn check_boot_dir_and_cached_ggufs(boot_dir: &Path, findings: &mut Vec<EnvFinding>) {
    let mut dir_exists_and_safe = false;
    match std::fs::symlink_metadata(boot_dir) {
        Ok(meta) => {
            if meta.file_type().is_symlink() {
                findings.push(EnvFinding {
                    id: "boot_dir_symlink".to_string(),
                    category: EnvCheckCategory::FilesystemAndPermissions,
                    severity: EnvCheckSeverity::Fail,
                    summary: format!(
                        "Boot cache directory `{}` is a symlink; refusing symlinked model cache for integrity.",
                        boot_dir.display()
                    ),
                    remediation: format!(
                        "rm \"{}\" && mkdir -p \"{}\"",
                        boot_dir.display(),
                        boot_dir.display()
                    ),
                });
                return;
            }
            if !meta.is_dir() {
                findings.push(EnvFinding {
                    id: "boot_dir_unwritable".to_string(),
                    category: EnvCheckCategory::FilesystemAndPermissions,
                    severity: EnvCheckSeverity::Fail,
                    summary: format!(
                        "Boot cache path `{}` exists but is not a directory.",
                        boot_dir.display()
                    ),
                    remediation: format!(
                        "Remove the conflicting file at `{}` or point `SELFWARE_BOOT_DIR` to a writable directory.",
                        boot_dir.display()
                    ),
                });
                return;
            }
            match tempfile::NamedTempFile::new_in(boot_dir) {
                Ok(probe) => {
                    drop(probe);
                    dir_exists_and_safe = true;
                    findings.push(EnvFinding {
                        id: "boot_dir_writable".to_string(),
                        category: EnvCheckCategory::FilesystemAndPermissions,
                        severity: EnvCheckSeverity::Pass,
                        summary: format!(
                            "Boot cache directory `{}` is writable.",
                            boot_dir.display()
                        ),
                        remediation: String::new(),
                    });
                }
                Err(e) => {
                    dir_exists_and_safe = true;
                    findings.push(EnvFinding {
                        id: "boot_dir_unwritable".to_string(),
                        category: EnvCheckCategory::FilesystemAndPermissions,
                        severity: EnvCheckSeverity::Fail,
                        summary: format!(
                            "Boot cache directory `{}` is not writable ({e}).",
                            boot_dir.display()
                        ),
                        remediation: format!(
                            "chmod u+rwx \"{}\"   # or set SELFWARE_BOOT_DIR=\"$HOME/.cache/selfware/boot\"",
                            boot_dir.display()
                        ),
                    });
                }
            }
        }
        Err(e) if e.kind() == std::io::ErrorKind::NotFound => {
            if let Some(ancestor) = nearest_existing_ancestor(boot_dir) {
                match tempfile::NamedTempFile::new_in(&ancestor) {
                    Ok(probe) => {
                        drop(probe);
                        findings.push(EnvFinding {
                            id: "boot_dir_writable".to_string(),
                            category: EnvCheckCategory::FilesystemAndPermissions,
                            severity: EnvCheckSeverity::Pass,
                            summary: format!(
                                "Boot cache directory `{}` does not exist yet, and parent `{}` is writable.",
                                boot_dir.display(),
                                ancestor.display()
                            ),
                            remediation: String::new(),
                        });
                    }
                    Err(err) => {
                        findings.push(EnvFinding {
                            id: "boot_dir_unwritable".to_string(),
                            category: EnvCheckCategory::FilesystemAndPermissions,
                            severity: EnvCheckSeverity::Fail,
                            summary: format!(
                                "Boot cache directory `{}` does not exist and parent `{}` is not writable ({err}).",
                                boot_dir.display(),
                                ancestor.display()
                            ),
                            remediation: "Set SELFWARE_BOOT_DIR=\"$HOME/.cache/selfware/boot\" to a writable location."
                                .to_string(),
                        });
                    }
                }
            } else {
                findings.push(EnvFinding {
                    id: "boot_dir_unwritable".to_string(),
                    category: EnvCheckCategory::FilesystemAndPermissions,
                    severity: EnvCheckSeverity::Fail,
                    summary: format!(
                        "Boot cache directory `{}` has no existing writable parent directory.",
                        boot_dir.display()
                    ),
                    remediation: "Set SELFWARE_BOOT_DIR=\"$HOME/.cache/selfware/boot\"."
                        .to_string(),
                });
            }
        }
        Err(e) => {
            findings.push(EnvFinding {
                id: "boot_dir_unwritable".to_string(),
                category: EnvCheckCategory::FilesystemAndPermissions,
                severity: EnvCheckSeverity::Fail,
                summary: format!(
                    "Cannot inspect boot cache directory `{}` ({e}).",
                    boot_dir.display()
                ),
                remediation: "Check permissions on the boot cache path or set SELFWARE_BOOT_DIR."
                    .to_string(),
            });
        }
    }

    if !dir_exists_and_safe {
        return;
    }

    for spec in model::BOOT_MODELS {
        let model_path = boot_dir.join(spec.file_name);
        let meta = match std::fs::symlink_metadata(&model_path) {
            Ok(m) => m,
            Err(e) if e.kind() == std::io::ErrorKind::NotFound => continue,
            Err(e) => {
                findings.push(EnvFinding {
                    id: "corrupt_cached_gguf".to_string(),
                    category: EnvCheckCategory::FilesystemAndPermissions,
                    severity: EnvCheckSeverity::Fail,
                    summary: format!(
                        "Cannot inspect cached GGUF `{}` ({e}).",
                        model_path.display()
                    ),
                    remediation: format!(
                        "rm -f \"{}\" && selfware boot --auto",
                        model_path.display()
                    ),
                });
                continue;
            }
        };

        if meta.file_type().is_symlink() {
            findings.push(EnvFinding {
                id: "corrupt_cached_gguf".to_string(),
                category: EnvCheckCategory::FilesystemAndPermissions,
                severity: EnvCheckSeverity::Fail,
                summary: format!(
                    "Cached GGUF `{}` (`{}`) is a symlink — refusing symlinked model file.",
                    model_path.display(),
                    spec.id
                ),
                remediation: format!("rm -f \"{}\" && selfware boot --auto", model_path.display()),
            });
            continue;
        }

        if !meta.is_file() || meta.len() != spec.size_bytes {
            findings.push(EnvFinding {
                id: "corrupt_cached_gguf".to_string(),
                category: EnvCheckCategory::FilesystemAndPermissions,
                severity: EnvCheckSeverity::Fail,
                summary: format!(
                    "Cached GGUF `{}` (`{}`) has size {} bytes (expected {} bytes — truncated or corrupt download).",
                    model_path.display(),
                    spec.id,
                    meta.len(),
                    spec.size_bytes
                ),
                remediation: format!(
                    "rm -f \"{}\" && selfware boot --auto",
                    model_path.display()
                ),
            });
            continue;
        }

        match crate::engine::inspect_gguf_file(&model_path) {
            Ok(_) => findings.push(EnvFinding {
                id: "cached_gguf_header_ok".to_string(),
                category: EnvCheckCategory::FilesystemAndPermissions,
                severity: EnvCheckSeverity::Pass,
                summary: format!(
                    "Cached GGUF `{}` (`{}`) passed byte-size and GGUF header inspection.",
                    spec.file_name, spec.id
                ),
                remediation: String::new(),
            }),
            Err(e) => findings.push(EnvFinding {
                id: "corrupt_cached_gguf".to_string(),
                category: EnvCheckCategory::FilesystemAndPermissions,
                severity: EnvCheckSeverity::Fail,
                summary: format!(
                    "Cached GGUF `{}` (`{}`) failed GGUF header validation: {}.",
                    model_path.display(),
                    spec.id,
                    crate::safety::redact::redact_secrets(&format!("{e:#}"))
                ),
                remediation: format!("rm -f \"{}\" && selfware boot --auto", model_path.display()),
            }),
        }
    }
}

fn check_config_and_auth(input: &EnvironmentPreflightInput, findings: &mut Vec<EnvFinding>) {
    let mut effective_endpoint = input.endpoint.clone();
    let mut effective_ctx = input.context_length;
    let mut effective_max_tokens = input.max_tokens;
    let mut toml_has_api_key = false;

    if let Some(ref config_path) = input.config_path {
        match std::fs::symlink_metadata(config_path) {
            Ok(meta) if meta.file_type().is_symlink() => {
                findings.push(EnvFinding {
                    id: "config_symlink_trap".to_string(),
                    category: EnvCheckCategory::ConfigAndAuth,
                    severity: EnvCheckSeverity::Fail,
                    summary: format!(
                        "Config path `{}` is a symlink; refusing symlinked configuration files.",
                        config_path.display()
                    ),
                    remediation: format!(
                        "rm \"{}\" && selfware boot --auto",
                        config_path.display()
                    ),
                });
            }
            Ok(meta) if meta.is_file() => match read_capped_text(config_path) {
                Ok(content) => match toml::from_str::<toml::Value>(&content) {
                    Ok(parsed) => {
                        findings.push(EnvFinding {
                            id: "config_toml_valid".to_string(),
                            category: EnvCheckCategory::ConfigAndAuth,
                            severity: EnvCheckSeverity::Pass,
                            summary: format!(
                                "Config file `{}` parsed as valid TOML.",
                                config_path.display()
                            ),
                            remediation: String::new(),
                        });
                        if let Some(ep) = parsed
                            .get("endpoint")
                            .and_then(|v| v.as_str())
                            .map(str::trim)
                            .filter(|s| !s.is_empty())
                        {
                            effective_endpoint = Some(ep.to_string());
                        }
                        if let Some(ctx) = parsed
                            .get("context_length")
                            .and_then(|v| v.as_integer())
                            .filter(|&n| n >= 0)
                        {
                            effective_ctx = Some(ctx as usize);
                        }
                        if let Some(mt) = parsed
                            .get("max_tokens")
                            .and_then(|v| v.as_integer())
                            .filter(|&n| n >= 0)
                        {
                            effective_max_tokens = Some(mt as usize);
                        }
                        if parsed
                            .get("api_key")
                            .and_then(|v| v.as_str())
                            .is_some_and(|s| !s.trim().is_empty())
                        {
                            toml_has_api_key = true;
                        }
                    }
                    Err(e) => {
                        let safe_err =
                            crate::safety::redact::redact_secrets(&e.to_string()).into_owned();
                        findings.push(EnvFinding {
                            id: "invalid_toml_syntax".to_string(),
                            category: EnvCheckCategory::ConfigAndAuth,
                            severity: EnvCheckSeverity::Fail,
                            summary: format!(
                                "Config file `{}` has invalid TOML syntax: {safe_err}",
                                config_path.display()
                            ),
                            remediation: "Fix the syntax error above or regenerate a verified config with `selfware boot --auto`."
                                .to_string(),
                        });
                    }
                },
                Err(reason) => {
                    findings.push(EnvFinding {
                        id: "config_unreadable".to_string(),
                        category: EnvCheckCategory::ConfigAndAuth,
                        severity: EnvCheckSeverity::Fail,
                        summary: format!(
                            "Could not read config file `{}` ({reason}).",
                            config_path.display()
                        ),
                        remediation:
                            "Check file permissions or regenerate with `selfware boot --auto`."
                                .to_string(),
                    });
                }
            },
            Ok(_) => {
                findings.push(EnvFinding {
                    id: "config_unreadable".to_string(),
                    category: EnvCheckCategory::ConfigAndAuth,
                    severity: EnvCheckSeverity::Fail,
                    summary: format!(
                        "Config path `{}` exists but is not a regular file.",
                        config_path.display()
                    ),
                    remediation: "Replace with a regular TOML file or run `selfware boot --auto`."
                        .to_string(),
                });
            }
            Err(e) if e.kind() == std::io::ErrorKind::NotFound => {}
            Err(e) => {
                findings.push(EnvFinding {
                    id: "config_unreadable".to_string(),
                    category: EnvCheckCategory::ConfigAndAuth,
                    severity: EnvCheckSeverity::Fail,
                    summary: format!(
                        "Cannot inspect config file `{}` ({e}).",
                        config_path.display()
                    ),
                    remediation: "Check permissions or run `selfware boot --auto`.".to_string(),
                });
            }
        }
    }

    if let (Some(ctx), Some(max_tok)) = (effective_ctx, effective_max_tokens) {
        if max_tok > ctx {
            findings.push(EnvFinding {
                id: "max_tokens_exceeds_context".to_string(),
                category: EnvCheckCategory::ConfigAndAuth,
                severity: EnvCheckSeverity::Fail,
                summary: format!(
                    "Configured max_tokens ({max_tok}) exceeds context_length ({ctx}); requests will fail or starve prompt context."
                ),
                remediation: format!(
                    "Set `max_tokens` <= `context_length` (e.g. `max_tokens = {}`) in selfware.toml or run `selfware boot --auto`.",
                    (ctx / 4).clamp(512, 8192)
                ),
            });
        }
    }

    if let Some(ctx) = effective_ctx {
        if ctx < 8_192 {
            findings.push(EnvFinding {
                id: "context_below_agent_floor".to_string(),
                category: EnvCheckCategory::ConfigAndAuth,
                severity: EnvCheckSeverity::Warn,
                summary: format!(
                    "Configured context_length ({ctx}) is below 8192; Selfware's full tool schemas and system prompt require ~5,350+ tokens before conversation turns."
                ),
                remediation: "Increase `context_length` to at least 16384 (use 4-bit `RotatedQ4_0` KV cache via `SELFWARE_KV_PRECISION=rotated_q4_0` when RAM is tight)."
                    .to_string(),
            });
        }
    }

    if let Some(ref ep) = effective_endpoint {
        let safe_ep = sanitize_url_for_display(ep);
        if url_has_embedded_credentials(ep) {
            findings.push(EnvFinding {
                id: "endpoint_embedded_credentials".to_string(),
                category: EnvCheckCategory::ConfigAndAuth,
                severity: EnvCheckSeverity::Fail,
                summary: format!(
                    "Endpoint `{safe_ep}` embeds user:pass@ credentials inside the URL (host-spoofing and credential-leak risk)."
                ),
                remediation: "Remove embedded credentials from `endpoint` and store API keys via `selfware config set-key` or `SELFWARE_API_KEY`."
                    .to_string(),
            });
        } else if let Ok(parsed) = url::Url::parse(ep.trim()) {
            let host = parsed
                .host_str()
                .unwrap_or("")
                .trim_end_matches('.')
                .to_ascii_lowercase();
            let trimmed_path = parsed.path().trim_end_matches('/');

            if !crate::config::is_local_endpoint(ep.trim())
                && matches!(parsed.scheme(), "http" | "https")
                && !trimmed_path.ends_with("/v1")
            {
                let suggested = if host == "openrouter.ai" || host.ends_with(".openrouter.ai") {
                    "https://openrouter.ai/api/v1".to_string()
                } else {
                    format!("{}/v1", safe_ep.trim_end_matches('/'))
                };
                findings.push(EnvFinding {
                    id: "endpoint_missing_v1".to_string(),
                    category: EnvCheckCategory::ConfigAndAuth,
                    severity: EnvCheckSeverity::Warn,
                    summary: format!(
                        "Remote endpoint `{safe_ep}` does not end with `/v1`; OpenRouter, vLLM, SGLang, Ollama, and OpenAI-compatible servers expect a `/v1` API base path."
                    ),
                    remediation: format!(
                        "Update `endpoint` in selfware.toml to `{suggested}` (or run `selfware boot`)."
                    ),
                });
            }

            let cloud_requirement: Option<(&str, bool, &str)> =
                if host == "openrouter.ai" || host.ends_with(".openrouter.ai") {
                    Some((
                        "openrouter.ai",
                        has_any_key(
                            input,
                            toml_has_api_key,
                            &["SELFWARE_API_KEY", "OPENROUTER_API_KEY"],
                        ),
                        "OPENROUTER_API_KEY",
                    ))
                } else if host == "api.openai.com" {
                    Some((
                        "api.openai.com",
                        has_any_key(
                            input,
                            toml_has_api_key,
                            &["SELFWARE_API_KEY", "OPENAI_API_KEY"],
                        ),
                        "OPENAI_API_KEY",
                    ))
                } else if host == "api.anthropic.com" {
                    Some((
                        "api.anthropic.com",
                        has_any_key(input, toml_has_api_key, &["SELFWARE_API_KEY"]),
                        "SELFWARE_API_KEY",
                    ))
                } else {
                    None
                };

            if let Some((provider_host, key_present, env_hint)) = cloud_requirement {
                if !key_present {
                    findings.push(EnvFinding {
                        id: "missing_cloud_api_key".to_string(),
                        category: EnvCheckCategory::ConfigAndAuth,
                        severity: EnvCheckSeverity::Fail,
                        summary: format!(
                            "Cloud endpoint `{provider_host}` requires an API key, but neither `api_key` nor `SELFWARE_API_KEY`/`{env_hint}` is set."
                        ),
                        remediation: format!(
                            "Export `SELFWARE_API_KEY` (or `{env_hint}`), store it with `selfware config set-key`, or run `selfware boot --auto` for zero-key local pure-Rust inference."
                        ),
                    });
                }
            }
        }
    }
}

fn has_any_key(
    input: &EnvironmentPreflightInput,
    toml_has_api_key: bool,
    env_keys: &[&str],
) -> bool {
    let has_input_key = input
        .api_key
        .as_deref()
        .is_some_and(|k| !k.trim().is_empty());
    has_input_key || toml_has_api_key || env_keys.iter().any(|k| env_non_empty(&input.env_vars, k))
}

fn read_capped_text(path: &Path) -> Result<String, String> {
    let file = std::fs::File::open(path).map_err(|e| e.to_string())?;
    let mut content = String::new();
    let n = file
        .take(MAX_CONFIG_INSPECT_BYTES + 1)
        .read_to_string(&mut content)
        .map_err(|e| e.to_string())?;
    if n as u64 > MAX_CONFIG_INSPECT_BYTES {
        return Err(format!(
            "file exceeds {} byte preflight safety cap",
            MAX_CONFIG_INSPECT_BYTES
        ));
    }
    Ok(content)
}

fn check_loopback_bind(findings: &mut Vec<EnvFinding>) {
    match std::net::TcpListener::bind("127.0.0.1:0") {
        Ok(listener) => {
            drop(listener);
            findings.push(EnvFinding {
                id: "loopback_bind_ok".to_string(),
                category: EnvCheckCategory::LocalPorts,
                severity: EnvCheckSeverity::Pass,
                summary: "Loopback TCP bind (`127.0.0.1:0`) succeeded.".to_string(),
                remediation: String::new(),
            });
        }
        Err(e) => {
            findings.push(EnvFinding {
                id: "loopback_bind_failed".to_string(),
                category: EnvCheckCategory::LocalPorts,
                severity: EnvCheckSeverity::Fail,
                summary: format!(
                    "Cannot bind loopback TCP socket `127.0.0.1:0` ({e}); local inference servers cannot listen in this sandbox/namespace."
                ),
                remediation: "Allow loopback socket binding in your container/sandbox, or configure a remote endpoint via `selfware boot`."
                    .to_string(),
            });
        }
    }
}

#[cfg(unix)]
fn check_fd_ulimit(findings: &mut Vec<EnvFinding>) {
    // SAFETY: `libc::getrlimit` writes into a valid mutable `libc::rlimit` struct.
    let mut lim: libc::rlimit = unsafe { std::mem::zeroed() };
    let rc = unsafe { libc::getrlimit(libc::RLIMIT_NOFILE, &mut lim) };
    if rc != 0 {
        return;
    }
    if lim.rlim_cur != libc::RLIM_INFINITY && lim.rlim_cur < 1024 {
        findings.push(EnvFinding {
            id: "low_fd_limit".to_string(),
            category: EnvCheckCategory::HardwareAndRuntime,
            severity: EnvCheckSeverity::Warn,
            summary: format!(
                "Open file descriptor soft limit is {} (< 1024); large repositories and parallel tools may hit EMFILE.",
                lim.rlim_cur
            ),
            remediation: "ulimit -n 4096".to_string(),
        });
    } else {
        let label = if lim.rlim_cur == libc::RLIM_INFINITY {
            "unlimited".to_string()
        } else {
            lim.rlim_cur.to_string()
        };
        findings.push(EnvFinding {
            id: "fd_ulimit_ok".to_string(),
            category: EnvCheckCategory::HardwareAndRuntime,
            severity: EnvCheckSeverity::Pass,
            summary: format!("Open file descriptor soft limit is {label} (>= 1024)."),
            remediation: String::new(),
        });
    }
}

#[cfg(not(unix))]
fn check_fd_ulimit(_findings: &mut Vec<EnvFinding>) {}

fn check_git_toolchain(env_vars: &BTreeMap<String, String>, findings: &mut Vec<EnvFinding>) {
    let path_env = env_vars
        .get("PATH")
        .or_else(|| env_vars.get("Path"))
        .map(std::ffi::OsStr::new);
    match chat::find_executable_in_path("git", path_env) {
        Some(path) => findings.push(EnvFinding {
            id: "git_present".to_string(),
            category: EnvCheckCategory::HardwareAndRuntime,
            severity: EnvCheckSeverity::Pass,
            summary: format!("`git` found on PATH ({}).", path.display()),
            remediation: String::new(),
        }),
        None => findings.push(EnvFinding {
            id: "git_missing".to_string(),
            category: EnvCheckCategory::HardwareAndRuntime,
            severity: EnvCheckSeverity::Warn,
            summary: "`git` executable not found on PATH; git diff/status/checkpoint tools will be unavailable."
                .to_string(),
            remediation: "Install git (`xcode-select --install`, `sudo apt install git`, or `winget install Git.Git`) and ensure it is on PATH."
                .to_string(),
        }),
    }
}

/// Run all deterministic synchronous environment preflight checks against `input`.
pub fn run_environment_preflight(input: &EnvironmentPreflightInput) -> EnvironmentPreflightReport {
    let mut findings = Vec::new();

    check_proxy_localhost_trap_for_endpoint(
        &input.env_vars,
        input.endpoint.as_deref(),
        &mut findings,
    );
    check_tls_ca_bundle(&input.env_vars, &mut findings);
    check_tmpdir_writable(&input.tmp_dir, &mut findings);
    check_boot_dir_and_cached_ggufs(&input.boot_dir, &mut findings);
    check_config_and_auth(input, &mut findings);
    if input.check_loopback_bind {
        check_loopback_bind(&mut findings);
    }
    if input.check_ulimit_fd {
        check_fd_ulimit(&mut findings);
    }
    check_git_toolchain(&input.env_vars, &mut findings);

    EnvironmentPreflightReport::from_findings(findings, None)
}

fn format_error_chain(err: &dyn std::error::Error) -> String {
    let mut parts = vec![err.to_string()];
    let mut cur = err.source();
    while let Some(src) = cur {
        let text = src.to_string();
        if !parts.iter().any(|p| p == &text) {
            parts.push(text);
        }
        cur = src.source();
    }
    crate::safety::redact::redact_secrets(&parts.join(": ")).into_owned()
}

fn looks_like_html_interstitial(content_type: Option<&str>, body: &str) -> bool {
    let trimmed = body.trim_start();
    let lower_prefix: String = trimmed
        .chars()
        .take(512)
        .collect::<String>()
        .to_ascii_lowercase();
    if lower_prefix.starts_with("<!doctype html")
        || lower_prefix.starts_with("<html")
        || lower_prefix.contains("<title>")
        || lower_prefix.contains("<title ")
    {
        return true;
    }
    if content_type.is_some_and(|ct| ct.to_ascii_lowercase().contains("text/html"))
        && lower_prefix.starts_with('<')
    {
        return true;
    }
    false
}

fn model_id_matches(expected: &str, served: &str) -> bool {
    let exp = expected.trim();
    let srv = served.trim();
    if exp.is_empty() || srv.is_empty() {
        return false;
    }
    if exp == srv || exp.eq_ignore_ascii_case(srv) {
        return true;
    }
    let exp_tail = exp.rsplit('/').next().unwrap_or(exp);
    let srv_tail = srv.rsplit('/').next().unwrap_or(srv);
    if !exp_tail.is_empty() && !srv_tail.is_empty() && exp_tail.eq_ignore_ascii_case(srv_tail) {
        return true;
    }
    if let (Some(a), Some(b)) = (
        model::find_boot_model_spec(exp),
        model::find_boot_model_spec(srv),
    ) {
        if a.id == b.id {
            return true;
        }
    }
    false
}

fn extract_served_models(json: &serde_json::Value) -> Vec<String> {
    if let Some(arr) = json.get("data").and_then(|d| d.as_array()) {
        return arr
            .iter()
            .filter_map(|item| item.get("id").and_then(|v| v.as_str()).map(String::from))
            .collect();
    }
    Vec::new()
}

fn local_health_model_agrees(health_model: &str, served: &str) -> bool {
    let hm = health_model.trim();
    let srv = served.trim();
    if hm.is_empty() || srv.is_empty() {
        return false;
    }
    if hm.eq_ignore_ascii_case(srv) {
        return true;
    }
    matches!(
        (
            model::find_boot_model_spec(hm),
            model::find_boot_model_spec(srv),
        ),
        (Some(a), Some(b)) if a.id == b.id
    )
}

enum LocalHealthHint {
    Stub,
    UnverifiedNative(String),
    NativeRust(String),
    LlamaCpp,
    BareStatusOk,
    None,
}

async fn probe_local_health_hint(
    client: &reqwest::Client,
    parsed_endpoint: &url::Url,
    timeout: Duration,
) -> (LocalHealthHint, Option<String>) {
    let mut health_url = parsed_endpoint.clone();
    health_url.set_query(None);
    health_url.set_fragment(None);
    health_url.set_path("/health");

    let health_timeout = timeout.min(Duration::from_millis(250));
    let Ok(resp) = client
        .get(health_url.as_str())
        .timeout(health_timeout)
        .send()
        .await
    else {
        return (LocalHealthHint::None, None);
    };
    if !resp.status().is_success() {
        return (LocalHealthHint::None, None);
    }
    let Ok(body) = resp.text().await else {
        return (LocalHealthHint::None, None);
    };
    let Ok(json) = serde_json::from_str::<serde_json::Value>(&body) else {
        return (LocalHealthHint::None, None);
    };
    let health_model = json
        .get("model")
        .and_then(|v| v.as_str())
        .map(str::trim)
        .filter(|s| !s.is_empty())
        .map(String::from);
    if model::is_stub_json_value(&json) {
        return (LocalHealthHint::Stub, health_model);
    }
    if json
        .get("engine")
        .and_then(|v| v.as_str())
        .is_some_and(|e| e.eq_ignore_ascii_case(crate::engine::native_server::NATIVE_ENGINE_LABEL))
    {
        if model::is_llama_health_json(&body) && model::is_native_engine_health(&json) {
            let model_label = health_model.as_deref().unwrap_or("unknown");
            return (
                LocalHealthHint::NativeRust(format!(
                    "{} ({model_label})",
                    crate::engine::native_server::NATIVE_ENGINE_LABEL
                )),
                health_model,
            );
        }
        return (
            LocalHealthHint::UnverifiedNative(
                "Local `/health` advertised `selfware-rust-native` without `status: \"ok\"`, `neural_inference: true`, and a non-empty `model`."
                    .to_string(),
            ),
            health_model,
        );
    }
    if model::is_llama_health_json(&body) && model::has_llama_health_proof(&json) {
        return (LocalHealthHint::LlamaCpp, health_model);
    }
    if model::is_llama_health_json(&body) {
        return (LocalHealthHint::BareStatusOk, health_model);
    }
    (LocalHealthHint::None, None)
}

/// Probe an OpenAI-compatible endpoint (`GET <endpoint>/models`, plus `/health`
/// on local loopback servers) and classify any transport, auth, routing, proxy,
/// HTML interstitial, stub, or model-mismatch failure.
///
/// Always redacts embedded credentials from `endpoint` and error strings,
/// refuses HTTP redirects (`Policy::none()`), and uses `.no_proxy()` on local
/// endpoints so direct loopback state is still measured even when
/// `proxy_blocks_localhost` is true.
pub async fn diagnose_endpoint_live(
    endpoint: &str,
    expected_model: Option<&str>,
    api_key: Option<&str>,
    proxy_blocks_localhost: bool,
    timeout: Duration,
) -> EndpointDiagnostic {
    let trimmed = endpoint.trim();
    let safe_endpoint = sanitize_url_for_display(trimmed);

    if url_has_embedded_credentials(trimmed) {
        return EndpointDiagnostic {
            endpoint: safe_endpoint,
            reachable: false,
            failure_class: EndpointFailureClass::AuthUnauthorized,
            http_status: None,
            served_models: Vec::new(),
            latency_ms: None,
            detail: "Refused to probe endpoint with embedded user:pass@ credentials in the URL."
                .to_string(),
            remediation: Some(
                "Remove embedded credentials from `endpoint` and set `SELFWARE_API_KEY` or run `selfware config set-key`."
                    .to_string(),
            ),
        };
    }

    if crate::safety::functiongemma_guardrail::check_ssrf_metadata_url(trimmed).is_some() {
        return EndpointDiagnostic {
            endpoint: safe_endpoint,
            reachable: false,
            failure_class: EndpointFailureClass::Unknown,
            http_status: None,
            served_models: Vec::new(),
            latency_ms: None,
            detail: "Refused to probe link-local, metadata, or zone-ID SSRF endpoint.".to_string(),
            remediation: Some(
                "Target only legitimate local loopback, private LAN inference, or HTTPS endpoints."
                    .to_string(),
            ),
        };
    }

    let mut parsed = match url::Url::parse(trimmed) {
        Ok(u) if matches!(u.scheme(), "http" | "https") && u.host_str().is_some() => u,
        Ok(_) | Err(_) => {
            return EndpointDiagnostic {
                endpoint: safe_endpoint,
                reachable: false,
                failure_class: EndpointFailureClass::Unknown,
                http_status: None,
                served_models: Vec::new(),
                latency_ms: None,
                detail: "Invalid endpoint URL (expected `http://` or `https://` with a valid host)."
                    .to_string(),
                remediation: Some(
                    "Run `selfware boot --auto` or `selfware boot` to write a verified recipe card."
                        .to_string(),
                ),
            };
        }
    };

    parsed.set_query(None);
    parsed.set_fragment(None);
    let normalized_endpoint = parsed.as_str().trim_end_matches('/').to_string();
    let is_local =
        crate::boot::endpoint_scout::endpoint_requires_local_neural_proof(&normalized_endpoint);

    let mut builder = reqwest::Client::builder()
        .redirect(reqwest::redirect::Policy::none())
        .timeout(timeout);
    if is_local {
        builder = builder.no_proxy();
    }
    let client = match builder.build() {
        Ok(c) => c,
        Err(e) => {
            return EndpointDiagnostic {
                endpoint: safe_endpoint,
                reachable: false,
                failure_class: EndpointFailureClass::Unknown,
                http_status: None,
                served_models: Vec::new(),
                latency_ms: None,
                detail: format!("Failed to construct HTTP client: {}", format_error_chain(&e)),
                remediation: Some(
                    "Check TLS CA environment variables (`SSL_CERT_FILE`, `REQUESTS_CA_BUNDLE`) or run `selfware boot --check`."
                        .to_string(),
                ),
            };
        }
    };

    let base_path = parsed.path().trim_end_matches('/').to_string();
    let mut models_url = parsed.clone();
    models_url.set_path(&format!("{base_path}/models"));

    let clean_key = api_key.map(str::trim).filter(|k| !k.is_empty());
    let req = match crate::config::authorize_request(
        client.get(models_url.as_str()),
        &normalized_endpoint,
        clean_key,
    ) {
        Ok(r) => r,
        Err(e) => {
            return EndpointDiagnostic {
                endpoint: safe_endpoint,
                reachable: false,
                failure_class: EndpointFailureClass::AuthUnauthorized,
                http_status: None,
                served_models: Vec::new(),
                latency_ms: None,
                detail: crate::safety::redact::redact_secrets(&format!("{e:#}")).into_owned(),
                remediation: Some(
                    "Use `https://` for remote authenticated endpoints, a local loopback endpoint, or set `SELFWARE_ALLOW_PLAINTEXT_REMOTE=1` for a trusted LAN server."
                        .to_string(),
                ),
            };
        }
    };

    let started = Instant::now();
    let resp = match req.send().await {
        Ok(r) => r,
        Err(e) => {
            let latency_ms = Some(started.elapsed().as_millis() as u64);
            let chain = format_error_chain(&e);
            let lower = chain.to_ascii_lowercase();
            let io_conn_refused = {
                let mut cur: Option<&(dyn std::error::Error + 'static)> = Some(&e);
                let mut found = false;
                while let Some(err) = cur {
                    if let Some(io_err) = err.downcast_ref::<std::io::Error>() {
                        if io_err.kind() == std::io::ErrorKind::ConnectionRefused {
                            found = true;
                            break;
                        }
                    }
                    cur = err.source();
                }
                found
            };
            let (failure_class, mut detail, mut remediation) = if lower.contains("certificate")
                || lower.contains("tls")
                || lower.contains("ssl")
                || lower.contains("handshake")
                || lower.contains("unknown issuer")
                || lower.contains("self-signed")
                || lower.contains("webpki")
            {
                (
                    EndpointFailureClass::TlsOrCertError,
                    format!("TLS/certificate handshake failed: {chain}"),
                    "Check `SSL_CERT_FILE` / `REQUESTS_CA_BUNDLE` or corporate proxy CA certificates, or switch to local pure-Rust inference (`selfware boot --auto`).".to_string(),
                )
            } else if io_conn_refused
                || lower.contains("connection refused")
                || lower.contains("econnrefused")
                || lower.contains("actively refused")
                || lower.contains("os error 10061")
            {
                (
                    EndpointFailureClass::ConnectionRefused,
                    format!("TCP connection refused: {chain}"),
                    "Start your local inference server (`selfware boot --auto`, `ollama serve`, or `vllm serve`) or check the endpoint host/port.".to_string(),
                )
            } else if e.is_connect()
                || e.is_timeout()
                || lower.contains("dns")
                || lower.contains("failed to lookup")
                || lower.contains("name or service not known")
                || lower.contains("nodename nor servname")
                || lower.contains("no such host")
                || lower.contains("network is unreachable")
                || lower.contains("host is unreachable")
                || lower.contains("timed out")
                || lower.contains("timeout")
            {
                (
                    EndpointFailureClass::DnsOrNetworkUnreachable,
                    format!("DNS or network unreachable: {chain}"),
                    "Verify network/DNS connectivity or switch to the offline pure-Rust engine (`selfware boot --auto`).".to_string(),
                )
            } else {
                (
                    EndpointFailureClass::Unknown,
                    format!("Endpoint probe failed: {chain}"),
                    "Inspect endpoint URL and network logs, or run `selfware boot --auto`."
                        .to_string(),
                )
            };

            if proxy_blocks_localhost && is_local {
                detail.push_str(
                    " (Also detected proxy environment variables without NO_PROXY loopback bypass.)",
                );
                remediation.push_str(" Also set `export NO_PROXY=\"127.0.0.1,localhost,::1\"`.");
            }

            return EndpointDiagnostic {
                endpoint: safe_endpoint,
                reachable: false,
                failure_class,
                http_status: None,
                served_models: Vec::new(),
                latency_ms,
                detail,
                remediation: Some(remediation),
            };
        }
    };

    let latency_ms = Some(started.elapsed().as_millis() as u64);
    let status = resp.status().as_u16();
    let content_type = resp
        .headers()
        .get(reqwest::header::CONTENT_TYPE)
        .and_then(|v| v.to_str().ok())
        .map(String::from);

    match status {
        401 | 403 => EndpointDiagnostic {
            endpoint: safe_endpoint,
            reachable: true,
            failure_class: EndpointFailureClass::AuthUnauthorized,
            http_status: Some(status),
            served_models: Vec::new(),
            latency_ms,
            detail: format!("Endpoint returned HTTP {status} (unauthorized / forbidden)."),
            remediation: Some(
                "Set `SELFWARE_API_KEY` (or run `selfware config set-key`), or run `selfware boot --auto` for the zero-key local pure-Rust engine."
                    .to_string(),
            ),
        },
        404 => {
            let missing_v1 = !base_path.ends_with("/v1");
            let detail = if missing_v1 {
                format!(
                    "Endpoint returned HTTP 404 on `{}/models` and base path does not end in `/v1`.",
                    if base_path.is_empty() { "" } else { &base_path }
                )
            } else {
                "Endpoint returned HTTP 404 on `/v1/models`.".to_string()
            };
            let remediation = if missing_v1 {
                format!(
                    "Append `/v1` (or `/api/v1` for OpenRouter) to `endpoint` (e.g. `{}/v1`).",
                    safe_endpoint.trim_end_matches('/')
                )
            } else {
                "Verify the server exposes an OpenAI-compatible `/v1/models` route (or `/api/v1/models` for OpenRouter)."
                    .to_string()
            };
            EndpointDiagnostic {
                endpoint: safe_endpoint,
                reachable: true,
                failure_class: EndpointFailureClass::MissingV1Path404,
                http_status: Some(status),
                served_models: Vec::new(),
                latency_ms,
                detail,
                remediation: Some(remediation),
            }
        }
        429 => EndpointDiagnostic {
            endpoint: safe_endpoint,
            reachable: true,
            failure_class: EndpointFailureClass::RateLimited429,
            http_status: Some(status),
            served_models: Vec::new(),
            latency_ms,
            detail: "Endpoint returned HTTP 429 (Too Many Requests / rate limited).".to_string(),
            remediation: Some(
                "Wait and retry, or switch to a zero-key local model via `/endpoint upgrade lfm3` or `/endpoint upgrade bonsai`."
                    .to_string(),
            ),
        },
        502..=504 => EndpointDiagnostic {
            endpoint: safe_endpoint,
            reachable: true,
            failure_class: EndpointFailureClass::TunnelBadGateway5xx,
            http_status: Some(status),
            served_models: Vec::new(),
            latency_ms,
            detail: format!(
                "Endpoint returned HTTP {status} (upstream proxy, gateway, or ngrok/Cloudflare tunnel is down)."
            ),
            remediation: Some(
                "Restart the upstream server/tunnel, run `/endpoint scout` to failover, or switch to the local pure-Rust engine (`selfware boot --auto`)."
                    .to_string(),
            ),
        },
        300..=399 => {
            let body = resp.text().await.unwrap_or_default();
            let failure_class = if looks_like_html_interstitial(content_type.as_deref(), &body) {
                EndpointFailureClass::HtmlInterstitial
            } else {
                EndpointFailureClass::Unknown
            };
            EndpointDiagnostic {
                endpoint: safe_endpoint,
                reachable: true,
                failure_class,
                http_status: Some(status),
                served_models: Vec::new(),
                latency_ms,
                detail: format!(
                    "Endpoint returned HTTP {status} redirect (redirects are refused for credential safety)."
                ),
                remediation: Some(
                    "Use the final canonical `https://.../v1` URL directly (check for captive portal or proxy redirects)."
                        .to_string(),
                ),
            }
        }
        200..=299 => {
            let body = match resp.text().await {
                Ok(t) => t,
                Err(e) => {
                    return EndpointDiagnostic {
                        endpoint: safe_endpoint,
                        reachable: true,
                        failure_class: EndpointFailureClass::Unknown,
                        http_status: Some(status),
                        served_models: Vec::new(),
                        latency_ms,
                        detail: format!(
                            "Failed to read HTTP {status} response body: {}",
                            format_error_chain(&e)
                        ),
                        remediation: Some("Retry or inspect server logs.".to_string()),
                    };
                }
            };

            if looks_like_html_interstitial(content_type.as_deref(), &body) {
                return EndpointDiagnostic {
                    endpoint: safe_endpoint,
                    reachable: true,
                    failure_class: EndpointFailureClass::HtmlInterstitial,
                    http_status: Some(status),
                    served_models: Vec::new(),
                    latency_ms,
                    detail: "Endpoint returned an HTML page instead of OpenAI JSON (captive portal, Cloudflare challenge, or ngrok browser interstitial)."
                        .to_string(),
                    remediation: Some(
                        "Verify the API URL/tunnel headers or switch to the local pure-Rust engine (`selfware boot --auto`)."
                            .to_string(),
                    ),
                };
            }

            let json: serde_json::Value = match serde_json::from_str(&body) {
                Ok(v) => v,
                Err(e) => {
                    return EndpointDiagnostic {
                        endpoint: safe_endpoint,
                        reachable: true,
                        failure_class: EndpointFailureClass::Unknown,
                        http_status: Some(status),
                        served_models: Vec::new(),
                        latency_ms,
                        detail: format!(
                            "Endpoint returned HTTP {status} with non-JSON payload ({e})."
                        ),
                        remediation: Some(
                            "Verify the endpoint serves an OpenAI-compatible `/v1/models` JSON catalog."
                                .to_string(),
                        ),
                    };
                }
            };

            if model::is_stub_json_value(&json) {
                return EndpointDiagnostic {
                    endpoint: safe_endpoint,
                    reachable: true,
                    failure_class: EndpointFailureClass::StubNotNeural,
                    http_status: Some(status),
                    served_models: extract_served_models(&json),
                    latency_ms,
                    detail: "Endpoint advertised non-neural StubHarness (`is_stub: true` / `neural_inference: false`)."
                        .to_string(),
                    remediation: Some(
                        "Verify local GGUF integrity (`selfware boot --check`) or start a real neural backend (`selfware boot --auto`)."
                            .to_string(),
                    ),
                };
            }

            let served_models = extract_served_models(&json);
            let mut engine_suffix = String::new();
            let mut local_health_has_engine_proof = false;
            let mut local_health_model: Option<String> = None;
            if is_local {
                let (hint, hm) = probe_local_health_hint(&client, &parsed, timeout).await;
                match hint {
                    LocalHealthHint::Stub => {
                        return EndpointDiagnostic {
                            endpoint: safe_endpoint,
                            reachable: true,
                            failure_class: EndpointFailureClass::StubNotNeural,
                            http_status: Some(status),
                            served_models,
                            latency_ms,
                            detail: "Local `/health` reported non-neural StubHarness (`is_stub: true` / `neural_inference: false`)."
                                .to_string(),
                            remediation: Some(
                                "Verify local GGUF integrity (`selfware boot --check`) or run `selfware boot --auto`."
                                    .to_string(),
                            ),
                        };
                    }
                    LocalHealthHint::UnverifiedNative(reason) => {
                        return EndpointDiagnostic {
                            endpoint: safe_endpoint,
                            reachable: true,
                            failure_class: EndpointFailureClass::StubNotNeural,
                            http_status: Some(status),
                            served_models,
                            latency_ms,
                            detail: reason,
                            remediation: Some(
                                "Verify local GGUF integrity (`selfware boot --check`) or restart the native engine (`selfware boot --auto`)."
                                    .to_string(),
                            ),
                        };
                    }
                    LocalHealthHint::NativeRust(label) => {
                        local_health_has_engine_proof = true;
                        local_health_model = hm;
                        engine_suffix = format!(" [engine: {label}]");
                    }
                    LocalHealthHint::LlamaCpp => {
                        local_health_has_engine_proof = true;
                        local_health_model = hm;
                        engine_suffix = " [engine: llama-server]".to_string();
                    }
                    LocalHealthHint::BareStatusOk => {
                        local_health_model = hm;
                        if local_health_model.is_none()
                            && json
                                .get("data")
                                .and_then(|d| d.as_array())
                                .is_some_and(|arr| {
                                    arr.iter().any(model::has_llama_model_entry_proof)
                                })
                        {
                            let mut props_url = parsed.clone();
                            props_url.set_query(None);
                            props_url.set_fragment(None);
                            props_url.set_path("/props");
                            if let Some(props_id) = model::query_llama_server_props_identity(
                                &client,
                                props_url.as_str(),
                                Some(timeout.min(Duration::from_millis(250))),
                            )
                            .await
                            {
                                local_health_has_engine_proof = true;
                                local_health_model = Some(props_id.model);
                                engine_suffix = " [engine: llama-server]".to_string();
                            }
                        }
                    }
                    LocalHealthHint::None => {
                        local_health_model = None;
                    }
                }
            }

            if let Some(expected) = expected_model.map(str::trim).filter(|s| !s.is_empty()) {
                if !served_models.iter().any(|m| model_id_matches(expected, m)) {
                    let available_str = if served_models.is_empty() {
                        "<none reported>".to_string()
                    } else {
                        served_models
                            .iter()
                            .take(8)
                            .cloned()
                            .collect::<Vec<_>>()
                            .join(", ")
                    };
                    return EndpointDiagnostic {
                        endpoint: safe_endpoint,
                        reachable: true,
                        failure_class: EndpointFailureClass::ModelMismatch,
                        http_status: Some(status),
                        served_models,
                        latency_ms,
                        detail: format!(
                            "Endpoint is reachable{engine_suffix}, but expected model `{expected}` was not found in served models ({available_str})."
                        ),
                        remediation: Some(format!(
                            "Set `model` in selfware.toml to one of the served models ({available_str}) or run `selfware boot`."
                        )),
                    };
                }
                if is_local {
                    let Some(ref hm) = local_health_model else {
                        return EndpointDiagnostic {
                            endpoint: safe_endpoint,
                            reachable: true,
                            failure_class: EndpointFailureClass::Unknown,
                            http_status: Some(status),
                            served_models,
                            latency_ms,
                            detail: format!(
                                "Loopback endpoint served `{expected}` without verified `/health` `model` telemetry and neural engine ownership."
                            ),
                            remediation: Some(
                                "Ensure a real `selfware-rust-native` or `llama-server` engine owns this loopback port (`selfware boot --check`)."
                                    .to_string(),
                            ),
                        };
                    };
                    let health_agrees = json
                        .get("data")
                        .and_then(|d| d.as_array())
                        .is_some_and(|arr| {
                            arr.iter().any(|item| {
                                !model::is_stub_json_value(item)
                                    && item
                                        .get("id")
                                        .and_then(|s| s.as_str())
                                        .map(str::trim)
                                        .is_some_and(|id| {
                                            model_id_matches(expected, id)
                                                && local_health_model_agrees(hm, id)
                                        })
                            })
                        });
                    if !health_agrees {
                        let available_str = served_models
                            .iter()
                            .take(8)
                            .cloned()
                            .collect::<Vec<_>>()
                            .join(", ");
                        return EndpointDiagnostic {
                            endpoint: safe_endpoint,
                            reachable: true,
                            failure_class: EndpointFailureClass::ModelMismatch,
                            http_status: Some(status),
                            served_models,
                            latency_ms,
                            detail: format!(
                                "Loopback `/health` reported model `{hm}`{engine_suffix}, which disagrees with expected model `{expected}` / `/v1/models` ({available_str})."
                            ),
                            remediation: Some(format!(
                                "Restart the local engine for `{expected}` (`selfware boot --auto`) or align `model` in selfware.toml."
                            )),
                        };
                    }
                    let matching_entry_has_proof = json
                        .get("data")
                        .and_then(|d| d.as_array())
                        .is_some_and(|arr| {
                            arr.iter().any(|item| {
                                !model::is_stub_json_value(item)
                                    && item
                                        .get("id")
                                        .and_then(|s| s.as_str())
                                        .map(str::trim)
                                        .is_some_and(|id| {
                                            model_id_matches(expected, id)
                                                && local_health_model_agrees(hm, id)
                                        })
                                    && (local_health_has_engine_proof
                                        || model::has_llama_model_entry_proof(item))
                            })
                        });
                    if !matching_entry_has_proof {
                        return EndpointDiagnostic {
                            endpoint: safe_endpoint,
                            reachable: true,
                            failure_class: EndpointFailureClass::Unknown,
                            http_status: Some(status),
                            served_models,
                            latency_ms,
                            detail: format!(
                                "Loopback endpoint served `{expected}` without verified `/health` slot/native telemetry or `/v1/models` engine ownership."
                            ),
                            remediation: Some(
                                "Ensure a real `selfware-rust-native` or `llama-server` engine owns this loopback port (`selfware boot --check`)."
                                    .to_string(),
                            ),
                        };
                    }
                }
            } else {
                if served_models.is_empty() {
                    let has_data_array = json.get("data").and_then(|d| d.as_array()).is_some();
                    let detail = if has_data_array {
                        format!(
                            "Endpoint is reachable{engine_suffix}, but `/v1/models` returned an empty model catalog (`data: []`)."
                        )
                    } else {
                        format!(
                            "Endpoint is reachable{engine_suffix}, but `/v1/models` did not return an OpenAI `data` model catalog."
                        )
                    };
                    return EndpointDiagnostic {
                        endpoint: safe_endpoint,
                        reachable: true,
                        failure_class: EndpointFailureClass::ModelMismatch,
                        http_status: Some(status),
                        served_models,
                        latency_ms,
                        detail,
                        remediation: Some(
                            "Verify the endpoint serves a non-empty OpenAI `/v1/models` catalog or run `selfware boot --auto`."
                                .to_string(),
                        ),
                    };
                }
                if is_local {
                    let Some(ref hm) = local_health_model else {
                        return EndpointDiagnostic {
                            endpoint: safe_endpoint,
                            reachable: true,
                            failure_class: EndpointFailureClass::Unknown,
                            http_status: Some(status),
                            served_models,
                            latency_ms,
                            detail: "Loopback endpoint lacked verified `/health` `model` telemetry and neural engine ownership."
                                .to_string(),
                            remediation: Some(
                                "Ensure a real `selfware-rust-native` or `llama-server` engine owns this loopback port (`selfware boot --check`)."
                                    .to_string(),
                            ),
                        };
                    };
                    let health_agrees = json
                        .get("data")
                        .and_then(|d| d.as_array())
                        .is_some_and(|arr| {
                            arr.iter().any(|item| {
                                !model::is_stub_json_value(item)
                                    && item
                                        .get("id")
                                        .and_then(|s| s.as_str())
                                        .map(str::trim)
                                        .filter(|s| !s.is_empty())
                                        .is_some_and(|id| local_health_model_agrees(hm, id))
                            })
                        });
                    if !health_agrees {
                        let available_str = served_models
                            .iter()
                            .take(8)
                            .cloned()
                            .collect::<Vec<_>>()
                            .join(", ");
                        return EndpointDiagnostic {
                            endpoint: safe_endpoint,
                            reachable: true,
                            failure_class: EndpointFailureClass::ModelMismatch,
                            http_status: Some(status),
                            served_models,
                            latency_ms,
                            detail: format!(
                                "Loopback `/health` reported model `{hm}`{engine_suffix}, which disagrees with `/v1/models` ({available_str})."
                            ),
                            remediation: Some(
                                "Ensure `/health` and `/v1/models` belong to the same local neural server (`selfware boot --check`)."
                                    .to_string(),
                            ),
                        };
                    }
                    let models_have_llama_proof = json
                        .get("data")
                        .and_then(|d| d.as_array())
                        .is_some_and(|arr| {
                            arr.iter().any(|item| {
                                !model::is_stub_json_value(item)
                                    && (local_health_has_engine_proof
                                        || model::has_llama_model_entry_proof(item))
                                    && item
                                        .get("id")
                                        .and_then(|s| s.as_str())
                                        .map(str::trim)
                                        .filter(|s| !s.is_empty())
                                        .is_some_and(|id| local_health_model_agrees(hm, id))
                            })
                        });
                    if !models_have_llama_proof {
                        return EndpointDiagnostic {
                            endpoint: safe_endpoint,
                            reachable: true,
                            failure_class: EndpointFailureClass::Unknown,
                            http_status: Some(status),
                            served_models,
                            latency_ms,
                            detail: "Loopback endpoint lacked verified `/health` slot/native telemetry and `/v1/models` engine ownership."
                                .to_string(),
                            remediation: Some(
                                "Ensure a real `selfware-rust-native` or `llama-server` engine owns this loopback port (`selfware boot --check`)."
                                    .to_string(),
                            ),
                        };
                    }
                }
            }

            if proxy_blocks_localhost && is_local {
                return EndpointDiagnostic {
                    endpoint: safe_endpoint,
                    reachable: true,
                    failure_class: EndpointFailureClass::ProxyLocalhostTrap,
                    http_status: Some(status),
                    served_models: served_models.clone(),
                    latency_ms,
                    detail: format!(
                        "Direct loopback responded with {} model(s){engine_suffix}, but proxy env vars lack `127.0.0.1,localhost` in NO_PROXY.",
                        served_models.len()
                    ),
                    remediation: Some("export NO_PROXY=\"127.0.0.1,localhost,::1\"".to_string()),
                };
            }

            EndpointDiagnostic {
                endpoint: safe_endpoint,
                reachable: true,
                failure_class: EndpointFailureClass::Healthy,
                http_status: Some(status),
                served_models: served_models.clone(),
                latency_ms,
                detail: format!(
                    "Endpoint healthy ({} model(s) served){engine_suffix}.",
                    served_models.len()
                ),
                remediation: None,
            }
        }
        other => EndpointDiagnostic {
            endpoint: safe_endpoint,
            reachable: true,
            failure_class: EndpointFailureClass::Unknown,
            http_status: Some(other),
            served_models: Vec::new(),
            latency_ms,
            detail: format!("Endpoint returned unexpected HTTP {other}."),
            remediation: Some(
                "Inspect the upstream server logs or run `selfware llm-doctor`.".to_string(),
            ),
        },
    }
}

/// Run synchronous environment prechecks plus a live [`diagnose_endpoint_live`]
/// probe whenever `input.endpoint` is `Some(_)`, folding the endpoint outcome
/// into `findings` and recomputing summary counts.
pub async fn run_full_environment_preflight_async(
    input: &EnvironmentPreflightInput,
    timeout: Duration,
) -> EnvironmentPreflightReport {
    let mut report = run_environment_preflight(input);

    if let Some(ref ep) = input.endpoint {
        let proxy_trap = has_proxy_localhost_trap(&input.env_vars);
        let diag = diagnose_endpoint_live(
            ep,
            input.expected_model.as_deref(),
            input.api_key.as_deref(),
            proxy_trap,
            timeout,
        )
        .await;

        let severity = if diag.failure_class == EndpointFailureClass::Healthy {
            EnvCheckSeverity::Pass
        } else {
            EnvCheckSeverity::Fail
        };
        report.findings.push(EnvFinding {
            id: format!("endpoint_{}", diag.failure_class.as_str()),
            category: EnvCheckCategory::EndpointProbe,
            severity,
            summary: format!("{} — {}", diag.endpoint, diag.detail),
            remediation: diag.remediation.clone().unwrap_or_default(),
        });
        report.endpoint = Some(diag);
        report.recompute_counts();
    }

    report
}

/// Render a human-readable environment preflight (and optional endpoint probe) report.
pub fn render_environment_report(report: &EnvironmentPreflightReport) -> String {
    let status = if report.ok { "OK" } else { "ISSUES DETECTED" };
    let mut lines = vec![format!(
        "Environment Preflight Report ({status} · {} pass, {} warn, {} fail):",
        report.pass_count, report.warn_count, report.fail_count
    )];

    for finding in &report.findings {
        lines.push(format!(
            "  • [{}] {} ({}): {}",
            finding.severity.label(),
            finding.id,
            finding.category.label(),
            finding.summary
        ));
        if finding.severity != EnvCheckSeverity::Pass && !finding.remediation.is_empty() {
            lines.push(format!("    Fix: {}", finding.remediation));
        }
    }

    if let Some(ref ep) = report.endpoint {
        lines.push("Endpoint Diagnostic:".to_string());
        lines.push(format!(
            "  • Endpoint: {} | Class: {} | Reachable: {}{}{}",
            ep.endpoint,
            ep.failure_class.as_str(),
            ep.reachable,
            ep.http_status
                .map(|s| format!(" | HTTP {s}"))
                .unwrap_or_default(),
            ep.latency_ms
                .map(|ms| format!(" | {ms} ms"))
                .unwrap_or_default(),
        ));
        if !ep.served_models.is_empty() {
            let preview: Vec<&str> = ep
                .served_models
                .iter()
                .take(6)
                .map(String::as_str)
                .collect();
            lines.push(format!("  • Served models: {}", preview.join(", ")));
        }
        lines.push(format!("  • Detail: {}", ep.detail));
        if let Some(ref rem) = ep.remediation {
            lines.push(format!("  • Fix: {rem}"));
        }
    }

    lines.join("\n")
}

/// Render a prioritized step-by-step repair checklist combining environment
/// preflight findings, endpoint diagnostics, and measured host capabilities.
pub fn render_repair_plan(
    report: &EnvironmentPreflightReport,
    env: &chat::BootChatEnvironment,
) -> String {
    let rec_card = env.capabilities.recommended_card_name.as_str();
    let rec_model = env.capabilities.recommended_model_id.as_str();
    let compute_backend = env.capabilities.selected_compute_backend.as_str();
    let kv_precision = env.capabilities.recommended_kv_precision.as_str();

    let mut lines = vec![format!(
        "Prioritized Repair Plan ({} blocker(s), {} warning(s)):",
        report.fail_count, report.warn_count
    )];

    let mut step = 1usize;
    for finding in report
        .findings
        .iter()
        .filter(|f| f.severity == EnvCheckSeverity::Fail)
    {
        lines.push(format!(
            "  {step}. [FIX BLOCKER: {}] {}",
            finding.id, finding.summary
        ));
        if !finding.remediation.is_empty() {
            lines.push(format!("     Run: {}", finding.remediation));
        }
        step += 1;
    }

    for finding in report
        .findings
        .iter()
        .filter(|f| f.severity == EnvCheckSeverity::Warn)
    {
        lines.push(format!(
            "  {step}. [RECOMMENDED: {}] {}",
            finding.id, finding.summary
        ));
        if !finding.remediation.is_empty() {
            lines.push(format!("     Run: {}", finding.remediation));
        }
        step += 1;
    }

    if let Some(ref ep) = report.endpoint {
        let already_listed = report.findings.iter().any(|f| {
            f.category == EnvCheckCategory::EndpointProbe && f.severity == EnvCheckSeverity::Fail
        });
        if ep.failure_class != EndpointFailureClass::Healthy && !already_listed {
            lines.push(format!(
                "  {step}. [FIX ENDPOINT: {}] {}",
                ep.failure_class.as_str(),
                ep.detail
            ));
            if let Some(ref rem) = ep.remediation {
                lines.push(format!("     Run: {rem}"));
            }
            step += 1;
        }
    }

    if step == 1 {
        lines.push("  • No blocking environment hazards detected.".to_string());
    }

    lines.push(format!(
        "  {step}. Apply verified recipe card `{rec_card}` (model: `{rec_model}`, pure-Rust backend: `{compute_backend}`, KV: `{kv_precision}`):"
    ));
    lines.push("     selfware boot --auto".to_string());
    if let Some(alias) = chat::upgrade_alias_for_model_id(rec_model) {
        lines.push(format!(
            "     # or hot-switch inside the live TUI: /endpoint upgrade {alias}"
        ));
    }
    step += 1;

    lines.push(format!(
        "  {step}. Verify end-to-end readiness after applying fixes:"
    ));
    lines.push("     selfware boot --check".to_string());
    lines.push("     selfware llm-doctor".to_string());

    lines.join("\n")
}

#[cfg(test)]
mod tests {
    use super::*;

    fn base_input(boot_dir: &Path, tmp_dir: &Path) -> EnvironmentPreflightInput {
        let mut env_vars = BTreeMap::new();
        if let Ok(path) = std::env::var("PATH") {
            env_vars.insert("PATH".to_string(), path);
        }
        EnvironmentPreflightInput {
            env_vars,
            boot_dir: boot_dir.to_path_buf(),
            config_path: None,
            tmp_dir: tmp_dir.to_path_buf(),
            workspace_dir: boot_dir.to_path_buf(),
            endpoint: None,
            expected_model: None,
            api_key: None,
            context_length: None,
            max_tokens: None,
            check_loopback_bind: true,
            check_ulimit_fd: false,
        }
    }

    #[test]
    fn proxy_localhost_trap_flags_missing_no_proxy_and_redacts_credentials() {
        let boot = tempfile::tempdir().unwrap();
        let tmp = tempfile::tempdir().unwrap();
        let mut input = base_input(boot.path(), tmp.path());
        input.env_vars.insert(
            "HTTPS_PROXY".to_string(),
            "http://alice:SuperSecretPass123@proxy.corp.internal:8080".to_string(),
        );

        let report = run_environment_preflight(&input);
        assert!(!report.ok);
        let finding = report
            .findings
            .iter()
            .find(|f| f.id == "proxy_localhost_trap")
            .expect("proxy_localhost_trap finding expected");
        assert_eq!(finding.severity, EnvCheckSeverity::Fail);
        assert_eq!(finding.category, EnvCheckCategory::NetworkProxy);
        assert!(finding.remediation.contains("NO_PROXY"));
        assert!(finding.remediation.contains("127.0.0.1,localhost"));
        assert!(!finding.summary.contains("alice"));
        assert!(!finding.summary.contains("SuperSecretPass123"));
        assert!(finding.summary.contains("proxy.corp.internal:8080"));

        // Setting NO_PROXY with 127.0.0.1 and localhost clears the trap.
        input.env_vars.insert(
            "NO_PROXY".to_string(),
            "127.0.0.1,localhost,::1".to_string(),
        );
        let clean = run_environment_preflight(&input);
        let clean_finding = clean
            .findings
            .iter()
            .find(|f| f.id == "proxy_localhost_trap")
            .unwrap();
        assert_eq!(clean_finding.severity, EnvCheckSeverity::Pass);
        assert!(!clean_finding.summary.contains("SuperSecretPass123"));
    }

    #[test]
    fn preflight_input_debug_and_serialize_never_leak_api_key_or_proxy_creds() {
        let boot = tempfile::tempdir().unwrap();
        let tmp = tempfile::tempdir().unwrap();
        let mut input = base_input(boot.path(), tmp.path());
        input.api_key = Some("sk-live-never-print-99999999999999".to_string());
        input.endpoint = Some("https://bob:TopSecret99@llm.example.com/v1".to_string());
        input.env_vars.insert(
            "OPENROUTER_API_KEY".to_string(),
            "sk-or-v1-never-serialize-8888888888".to_string(),
        );
        input.env_vars.insert(
            "HTTP_PROXY".to_string(),
            "http://carol:ProxyPass77@proxy.internal:3128".to_string(),
        );

        let dbg = format!("{input:?}");
        let json = serde_json::to_string(&input).unwrap();
        for leaked in [
            "sk-live-never-print-99999999999999",
            "TopSecret99",
            "sk-or-v1-never-serialize-8888888888",
            "ProxyPass77",
        ] {
            assert!(!dbg.contains(leaked), "Debug leaked {leaked}: {dbg}");
            assert!(!json.contains(leaked), "Serialize leaked {leaked}: {json}");
        }
    }

    #[test]
    fn broken_ssl_cert_and_unwritable_tmpdir_and_corrupt_gguf_are_detected() {
        let boot = tempfile::tempdir().unwrap();
        let tmp = tempfile::tempdir().unwrap();
        let not_a_dir = tmp.path().join("regular_file_not_dir");
        std::fs::write(&not_a_dir, b"x").unwrap();

        // Corrupt GGUF (wrong size & garbage magic) in boot_dir.
        std::fs::write(boot.path().join(model::MODEL_FILE_NAME), b"corrupt-bytes").unwrap();

        let mut input = base_input(boot.path(), &not_a_dir);
        input.env_vars.insert(
            "SSL_CERT_FILE".to_string(),
            tmp.path()
                .join("missing_ca_bundle.pem")
                .display()
                .to_string(),
        );

        let report = run_environment_preflight(&input);
        assert!(!report.ok);
        assert!(report
            .findings
            .iter()
            .any(|f| f.id == "broken_ssl_cert_path" && f.severity == EnvCheckSeverity::Fail));
        assert!(report
            .findings
            .iter()
            .any(|f| f.id == "unwritable_tmpdir" && f.severity == EnvCheckSeverity::Fail));
        assert!(report
            .findings
            .iter()
            .any(|f| f.id == "corrupt_cached_gguf" && f.severity == EnvCheckSeverity::Fail));
    }

    #[test]
    fn corrupt_gguf_with_exact_size_but_invalid_header_is_caught_by_gguf_inspector() {
        let boot = tempfile::tempdir().unwrap();
        let tmp = tempfile::tempdir().unwrap();
        let gguf_path = boot.path().join(model::MODEL_FILE_NAME);
        let f = std::fs::File::create(&gguf_path).unwrap();
        f.set_len(model::MODEL_SIZE_BYTES).unwrap();

        let input = base_input(boot.path(), tmp.path());
        let report = run_environment_preflight(&input);
        let finding = report
            .findings
            .iter()
            .find(|f| f.id == "corrupt_cached_gguf")
            .expect("invalid GGUF magic should be caught even when file size matches");
        assert_eq!(finding.severity, EnvCheckSeverity::Fail);
        assert!(finding.summary.contains("GGUF header validation"));
    }

    #[test]
    fn config_sanity_catches_invalid_toml_ctx_limits_and_missing_cloud_key() {
        let boot = tempfile::tempdir().unwrap();
        let tmp = tempfile::tempdir().unwrap();

        // 1. Invalid TOML syntax
        let bad_toml = tmp.path().join("bad.toml");
        std::fs::write(&bad_toml, "endpoint = [unclosed").unwrap();
        let mut input = base_input(boot.path(), tmp.path());
        input.config_path = Some(bad_toml);
        let r1 = run_environment_preflight(&input);
        assert!(r1
            .findings
            .iter()
            .any(|f| f.id == "invalid_toml_syntax" && f.severity == EnvCheckSeverity::Fail));

        // 2. Valid TOML with max_tokens > context_length, ctx < 8192, missing /v1, missing cloud key
        let risky_toml = tmp.path().join("risky.toml");
        std::fs::write(
            &risky_toml,
            "endpoint = \"https://openrouter.ai/api\"\ncontext_length = 4096\nmax_tokens = 8192\n",
        )
        .unwrap();
        let mut input2 = base_input(boot.path(), tmp.path());
        input2.config_path = Some(risky_toml);
        let r2 = run_environment_preflight(&input2);
        assert!(r2
            .findings
            .iter()
            .any(|f| f.id == "max_tokens_exceeds_context" && f.severity == EnvCheckSeverity::Fail));
        assert!(r2
            .findings
            .iter()
            .any(|f| f.id == "context_below_agent_floor" && f.severity == EnvCheckSeverity::Warn));
        assert!(r2
            .findings
            .iter()
            .any(|f| f.id == "endpoint_missing_v1" && f.severity == EnvCheckSeverity::Warn));
        assert!(r2
            .findings
            .iter()
            .any(|f| f.id == "missing_cloud_api_key" && f.severity == EnvCheckSeverity::Fail));
    }

    #[cfg(unix)]
    #[test]
    fn config_symlink_and_boot_dir_symlink_traps_are_rejected() {
        use std::os::unix::fs::symlink;

        let outer = tempfile::tempdir().unwrap();
        let real_cfg = outer.path().join("real.toml");
        std::fs::write(&real_cfg, "endpoint = \"http://127.0.0.1:8787/v1\"\n").unwrap();
        let link_cfg = outer.path().join("selfware.toml");
        symlink(&real_cfg, &link_cfg).unwrap();

        let real_boot = outer.path().join("real_boot");
        std::fs::create_dir(&real_boot).unwrap();
        let link_boot = outer.path().join("boot_link");
        symlink(&real_boot, &link_boot).unwrap();

        let mut input = base_input(&link_boot, outer.path());
        input.config_path = Some(link_cfg);
        let report = run_environment_preflight(&input);
        assert!(report
            .findings
            .iter()
            .any(|f| f.id == "config_symlink_trap" && f.severity == EnvCheckSeverity::Fail));
        assert!(report
            .findings
            .iter()
            .any(|f| f.id == "boot_dir_symlink" && f.severity == EnvCheckSeverity::Fail));
    }

    #[tokio::test]
    async fn ipv6_unspecified_and_ipv4_mapped_loopback_require_neural_health_proof() {
        use tokio::io::{AsyncReadExt, AsyncWriteExt};
        use tokio::net::TcpListener;

        for health_body in [None, Some(r#"{"status":"ok","slots_idle":1}"#)] {
            let Ok(listener) = TcpListener::bind("[::]:0").await else {
                return;
            };
            let port = listener.local_addr().unwrap().port();
            let h_owned = health_body.map(str::to_string);
            tokio::spawn(async move {
                loop {
                    let Ok((mut stream, _)) = listener.accept().await else {
                        break;
                    };
                    let h_clone = h_owned.clone();
                    tokio::spawn(async move {
                        let mut buf = [0u8; 1024];
                        let n = stream.read(&mut buf).await.unwrap_or(0);
                        let req = String::from_utf8_lossy(&buf[..n]);
                        let resp = if req.starts_with("GET /v1/models") {
                            let body = r#"{"data":[{"id":"qwen3-coder","owned_by":"llamacpp","max_model_len":65536}]}"#;
                            format!(
                                "HTTP/1.1 200 OK\r\nContent-Type: application/json\r\nContent-Length: {}\r\nConnection: close\r\n\r\n{}",
                                body.len(),
                                body
                            )
                        } else if req.starts_with("GET /health") {
                            if let Some(hb) = h_clone {
                                format!(
                                    "HTTP/1.1 200 OK\r\nContent-Type: application/json\r\nContent-Length: {}\r\nConnection: close\r\n\r\n{}",
                                    hb.len(),
                                    hb
                                )
                            } else {
                                "HTTP/1.1 404 Not Found\r\nContent-Length: 0\r\nConnection: close\r\n\r\n"
                                    .to_string()
                            }
                        } else {
                            "HTTP/1.1 404 Not Found\r\nContent-Length: 0\r\nConnection: close\r\n\r\n"
                                .to_string()
                        };
                        let _ = stream.write_all(resp.as_bytes()).await;
                    });
                }
            });

            for host in ["[::]", "[::ffff:127.0.0.1]", "[::ffff:0.0.0.0]"] {
                let ep = format!("http://{host}:{port}/v1");
                for expected in [Some("qwen3-coder"), None] {
                    let diag =
                        diagnose_endpoint_live(&ep, expected, None, false, Duration::from_secs(1))
                            .await;
                    assert_ne!(
                        diag.failure_class,
                        EndpointFailureClass::Healthy,
                        "diagnose_endpoint_live must NOT report Healthy on {ep} (expected={expected:?}, health={health_body:?}): {diag:?}"
                    );
                    if diag.reachable {
                        assert_eq!(
                            diag.failure_class,
                            EndpointFailureClass::Unknown,
                            "reachable unverified local IPv6 endpoint {ep} must fail neural /health gate: {diag:?}"
                        );
                        assert!(
                            diag.detail.contains("/health"),
                            "expected /health telemetry rejection detail on {ep}, got: {}",
                            diag.detail
                        );
                    }
                }
            }
        }
    }

    #[test]
    fn no_proxy_ipv6_loopback_required_when_endpoint_is_ipv6() {
        let mut env_vars = BTreeMap::new();
        env_vars.insert(
            "HTTP_PROXY".to_string(),
            "http://proxy.corp:8080".to_string(),
        );
        env_vars.insert("NO_PROXY".to_string(), "127.0.0.1,localhost".to_string());

        // IPv4 / unspecified endpoint stays backwards-compatible.
        assert!(!has_proxy_localhost_trap_for_endpoint(&env_vars, None));
        assert!(!has_proxy_localhost_trap_for_endpoint(
            &env_vars,
            Some("http://127.0.0.1:8787/v1")
        ));

        // IPv6 loopback/unspecified endpoint flags missing `::1`.
        assert!(has_proxy_localhost_trap_for_endpoint(
            &env_vars,
            Some("http://[::1]:8787/v1")
        ));
        assert!(has_proxy_localhost_trap_for_endpoint(
            &env_vars,
            Some("http://[::]:8787/v1")
        ));

        // Adding `::1` clears the trap.
        env_vars.insert(
            "NO_PROXY".to_string(),
            "127.0.0.1,localhost,::1".to_string(),
        );
        assert!(!has_proxy_localhost_trap_for_endpoint(
            &env_vars,
            Some("http://[::1]:8787/v1")
        ));
    }
}
