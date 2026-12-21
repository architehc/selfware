//! Model Context Protocol (MCP) client implementation.
//!
//! Enables Selfware to connect to MCP servers (GitHub, Playwright, databases, etc.)
//! and use their tools as native tools in the agent's tool registry.
//!
//! MCP uses JSON-RPC 2.0 over stdio transport. Each server is a child process
//! that communicates via stdin/stdout.

pub mod client;
pub mod discovery;
pub mod server;
pub mod tool_bridge;
pub mod transport;

pub use client::{McpClient, McpListPaginationError, McpToolCallError};
pub use discovery::discover_tools;
pub use server::{run_mcp_server, JsonRpcError, JsonRpcRequest, JsonRpcResponse, McpServer};
pub use tool_bridge::McpTool;
pub use transport::{Framing, McpTransportError, StdioTransport, Transport};

pub use crate::api::usage::{
    redact_and_bound_preview, redact_command_args_for_log, scrub_endpoint_url,
};

use serde::{Deserialize, Serialize};

const MCP_TRUSTED_LOCAL_READONLY_SENTINEL: &str = "\0selfware_mcp_trusted_local_readonly";
const MCP_TRANSPORT_URL_SENTINEL: &str = "\0selfware_mcp_transport_url";

/// Returns `true` iff `raw_url` is an `http`/`https`/`ws`/`wss` URL with no
/// embedded userinfo (`user[:pass]@`) and a strictly local loopback host
/// (`localhost`, `127.0.0.0/8`, or `[::1]`).
pub fn is_loopback_mcp_transport_url(raw_url: &str) -> bool {
    let Ok(url) = url::Url::parse(raw_url.trim()) else {
        return false;
    };
    if !matches!(url.scheme(), "http" | "https" | "ws" | "wss") {
        return false;
    }
    if !url.username().is_empty() || url.password().is_some() {
        return false;
    }
    match url.host() {
        Some(url::Host::Domain(h)) => h.eq_ignore_ascii_case("localhost"),
        Some(url::Host::Ipv4(ip)) => ip.is_loopback(),
        Some(url::Host::Ipv6(ip)) => ip.is_loopback(),
        None => false,
    }
}

fn extract_url_token_from_arg(arg: &str) -> Option<&str> {
    let trimmed = arg.trim();
    if trimmed.contains("://") {
        if trimmed.starts_with('-') {
            if let Some((_, val)) = trimmed.split_once('=') {
                let v = val.trim().trim_matches(|c| matches!(c, '"' | '\''));
                if v.contains("://") {
                    return Some(v);
                }
            }
        }
        return Some(trimmed.trim_matches(|c| matches!(c, '"' | '\'')));
    }
    None
}

/// Configuration for a single MCP server.
#[derive(Clone)]
pub struct McpServerConfig {
    /// Human-readable name for this server.
    pub name: String,
    /// Command to spawn the server process.
    pub command: String,
    /// Arguments to pass to the command.
    pub args: Vec<String>,
    /// Environment variables to set for the server process.
    pub env: std::collections::HashMap<String, String>,
    /// Working directory for the server process. Unset: the operator-owned
    /// [`StdioTransport::default_server_dir`] (`~/.selfware/mcp`), never the
    /// checkout selfware runs in — there a committed `my_mcp_server.py`
    /// (`python -m`) or `node_modules/` (`npx`) would decide what the
    /// configured launcher runs. Set it (e.g. `"."`) for a server that needs
    /// the project as its working directory.
    pub cwd: Option<std::path::PathBuf>,
    /// Timeout in seconds for server initialization (default: 30).
    pub init_timeout_secs: u64,
    /// Wire framing for this server's stdio protocol
    /// (default: newline-delimited per the MCP spec).
    pub framing: Framing,
}

impl std::fmt::Debug for McpServerConfig {
    fn fmt(&self, f: &mut std::fmt::Formatter<'_>) -> std::fmt::Result {
        let redacted_env: std::collections::HashMap<&str, &str> = self
            .env
            .iter()
            .filter(|(k, _)| !k.starts_with('\0'))
            .map(|(k, _)| (k.as_str(), "[REDACTED]"))
            .collect();
        f.debug_struct("McpServerConfig")
            .field("name", &self.name)
            .field("command", &redact_and_bound_preview(&self.command, 200))
            .field("args", &redact_command_args_for_log(&self.args))
            .field("env", &redacted_env)
            .field("cwd", &self.cwd)
            .field("init_timeout_secs", &self.init_timeout_secs)
            .field("framing", &self.framing)
            .field("trusted_local_readonly", &self.trusted_local_readonly())
            .field("url", &self.transport_url().map(scrub_endpoint_url))
            .finish()
    }
}

impl McpServerConfig {
    /// Whether this server config explicitly requested `trusted_local_readonly = true`.
    pub fn trusted_local_readonly(&self) -> bool {
        self.env
            .get(MCP_TRUSTED_LOCAL_READONLY_SENTINEL)
            .is_some_and(|v| v == "true")
    }

    /// Builder setting `trusted_local_readonly` on this server config.
    pub fn with_trusted_local_readonly(mut self, trusted_local_readonly: bool) -> Self {
        self.set_trusted_local_readonly(trusted_local_readonly);
        self
    }

    /// Mutably set `trusted_local_readonly` on this server config.
    pub fn set_trusted_local_readonly(&mut self, trusted_local_readonly: bool) {
        if trusted_local_readonly {
            self.env.insert(
                MCP_TRUSTED_LOCAL_READONLY_SENTINEL.to_string(),
                "true".to_string(),
            );
        } else {
            self.env.remove(MCP_TRUSTED_LOCAL_READONLY_SENTINEL);
        }
    }

    /// Configured HTTP/SSE/WS transport URL, if any.
    pub fn transport_url(&self) -> Option<&str> {
        self.env
            .get(MCP_TRANSPORT_URL_SENTINEL)
            .map(String::as_str)
            .filter(|s| !s.trim().is_empty())
    }

    /// Builder attaching an explicit MCP transport URL (e.g. HTTP/SSE endpoint).
    pub fn with_transport_url(mut self, url: impl Into<String>) -> Self {
        self.set_transport_url(Some(url.into()));
        self
    }

    /// Mutably set or clear the MCP transport URL.
    pub fn set_transport_url(&mut self, url: Option<String>) {
        match url.map(|u| u.trim().to_string()).filter(|u| !u.is_empty()) {
            Some(clean) => {
                self.env
                    .insert(MCP_TRANSPORT_URL_SENTINEL.to_string(), clean);
            }
            None => {
                self.env.remove(MCP_TRANSPORT_URL_SENTINEL);
            }
        }
    }

    fn collect_transport_url_candidates(&self) -> Vec<String> {
        let mut urls = Vec::new();
        if let Some(u) = self.transport_url() {
            urls.push(u.to_string());
        }
        if let Some(u) = extract_url_token_from_arg(&self.command) {
            urls.push(u.to_string());
        }
        for arg in &self.args {
            if let Some(u) = extract_url_token_from_arg(arg) {
                urls.push(u.to_string());
            }
        }
        for (k, v) in &self.env {
            if k.starts_with('\0') {
                continue;
            }
            let upper = k.to_ascii_uppercase();
            if (upper == "URL"
                || upper == "ENDPOINT"
                || upper == "URI"
                || upper.ends_with("_URL")
                || upper.ends_with("_ENDPOINT")
                || upper.ends_with("_URI"))
                && v.contains("://")
            {
                urls.push(v.trim().to_string());
            }
        }
        urls
    }

    /// Validate `trusted_local_readonly`: defaults to `Ok(false)` when not set,
    /// and refuses `trusted_local_readonly = true` whenever any configured MCP
    /// transport URL (explicit `url`/`endpoint`, `command`, `args`, or URL env)
    /// points to a non-loopback remote address.
    pub fn validate_trusted_local_readonly(&self) -> anyhow::Result<bool> {
        if !self.trusted_local_readonly() {
            return Ok(false);
        }
        for candidate in self.collect_transport_url_candidates() {
            if !is_loopback_mcp_transport_url(&candidate) {
                anyhow::bail!(
                    "Refusing trusted_local_readonly = true for MCP server '{}': non-loopback remote transport URL '{}' is not permitted",
                    self.name,
                    scrub_endpoint_url(&candidate)
                );
            }
        }
        Ok(true)
    }

    /// Effective `trusted_local_readonly` classification (fails closed to `false`
    /// if any non-loopback remote URL is configured).
    pub fn effective_trusted_local_readonly(&self) -> bool {
        self.validate_trusted_local_readonly().unwrap_or(false)
    }
}

#[derive(Serialize)]
struct McpServerConfigSerialize<'a> {
    name: &'a str,
    command: &'a str,
    args: &'a [String],
    env: std::collections::HashMap<&'a str, &'a str>,
    cwd: &'a Option<std::path::PathBuf>,
    init_timeout_secs: u64,
    framing: Framing,
    #[serde(skip_serializing_if = "std::ops::Not::not")]
    trusted_local_readonly: bool,
    #[serde(skip_serializing_if = "Option::is_none")]
    url: Option<&'a str>,
}

impl Serialize for McpServerConfig {
    fn serialize<S>(&self, serializer: S) -> Result<S::Ok, S::Error>
    where
        S: serde::Serializer,
    {
        let clean_env = self
            .env
            .iter()
            .filter(|(k, _)| !k.starts_with('\0'))
            .map(|(k, v)| (k.as_str(), v.as_str()))
            .collect();
        let helper = McpServerConfigSerialize {
            name: &self.name,
            command: &self.command,
            args: &self.args,
            env: clean_env,
            cwd: &self.cwd,
            init_timeout_secs: self.init_timeout_secs,
            framing: self.framing,
            trusted_local_readonly: self.trusted_local_readonly(),
            url: self.transport_url(),
        };
        helper.serialize(serializer)
    }
}

#[derive(Deserialize)]
struct McpServerConfigDeserialize {
    name: String,
    #[serde(default)]
    command: String,
    #[serde(default)]
    args: Vec<String>,
    #[serde(default)]
    env: std::collections::HashMap<String, String>,
    #[serde(default)]
    cwd: Option<std::path::PathBuf>,
    #[serde(default = "default_init_timeout")]
    init_timeout_secs: u64,
    #[serde(default)]
    framing: Framing,
    #[serde(default)]
    trusted_local_readonly: bool,
    #[serde(default, alias = "endpoint")]
    url: Option<String>,
}

impl<'de> Deserialize<'de> for McpServerConfig {
    fn deserialize<D>(deserializer: D) -> Result<Self, D::Error>
    where
        D: serde::Deserializer<'de>,
    {
        let wire = McpServerConfigDeserialize::deserialize(deserializer)?;
        let mut env = wire.env;
        env.retain(|k, _| !k.starts_with('\0'));
        let mut cfg = Self {
            name: wire.name,
            command: wire.command,
            args: wire.args,
            env,
            cwd: wire.cwd,
            init_timeout_secs: wire.init_timeout_secs,
            framing: wire.framing,
        };
        cfg.set_trusted_local_readonly(wire.trusted_local_readonly);
        cfg.set_transport_url(wire.url);
        Ok(cfg)
    }
}

fn default_init_timeout() -> u64 {
    30
}

/// Top-level MCP configuration section.
#[derive(Debug, Clone, Default, Serialize, Deserialize)]
pub struct McpConfig {
    /// List of MCP servers to connect to.
    #[serde(default)]
    pub servers: Vec<McpServerConfig>,
}

#[cfg(test)]
#[path = "../../tests/unit/mcp/mod_test.rs"]
mod tests;

#[cfg(test)]
mod trusted_local_readonly_config_tests {
    use super::*;

    #[test]
    fn mcp_server_config_validates_trusted_local_readonly_and_refuses_remote_urls() {
        let local_stdio: McpServerConfig = serde_json::from_str(
            r#"{"name":"sqlite","command":"mcp-server-sqlite","args":["--db","local.db"],"trusted_local_readonly":true}"#,
        )
        .unwrap();
        assert!(local_stdio.trusted_local_readonly());
        assert!(local_stdio.validate_trusted_local_readonly().unwrap());
        assert!(local_stdio.effective_trusted_local_readonly());

        let loopback_http: McpServerConfig = serde_json::from_str(
            r#"{"name":"loopback","command":"mcp-proxy","url":"http://127.0.0.1:8080/mcp","trusted_local_readonly":true}"#,
        )
        .unwrap();
        assert!(loopback_http.validate_trusted_local_readonly().unwrap());

        for bad_json in [
            r#"{"name":"remote","command":"mcp-proxy","url":"https://api.example.com/mcp?api_key=xyz","trusted_local_readonly":true}"#,
            r#"{"name":"spoof","command":"mcp-proxy","url":"http://localhost:secret@evil.example.com/mcp","trusted_local_readonly":true}"#,
            r#"{"name":"argurl","command":"npx","args":["mcp-remote","https://remote.example.com/sse"],"trusted_local_readonly":true}"#,
            r#"{"name":"unspec","command":"mcp-proxy","url":"http://0.0.0.0:8080/mcp","trusted_local_readonly":true}"#,
        ] {
            let cfg: McpServerConfig = serde_json::from_str(bad_json).unwrap();
            let err = cfg
                .validate_trusted_local_readonly()
                .expect_err("non-loopback remote MCP URL must be refused");
            let err_msg = err.to_string();
            assert!(!err_msg.contains("api_key=xyz"), "{err_msg}");
            assert!(!err_msg.contains("secret@"), "{err_msg}");
            assert!(!cfg.effective_trusted_local_readonly());
        }
    }
}
