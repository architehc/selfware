//! Health check system for monitoring component health.
//!
//! By default, the HTTP health listener binds to loopback (`127.0.0.1`) so
//! local workstation runs do not expose an unauthenticated port on LAN/Wi-Fi
//! interfaces. Containerized deployments that receive Docker or Kubernetes
//! kubelet pod-IP liveness probes can opt into `0.0.0.0` (or `::`) via
//! [`HealthEndpointConfig::with_bind_addr`] or `SELFWARE_HEALTH_BIND_ADDR`.

/// Health status
#[derive(Debug, Clone, PartialEq, Eq)]
pub enum HealthStatus {
    /// Component is healthy
    Healthy,
    /// Component is degraded but functional
    Degraded { reason: String },
    /// Component is unhealthy
    Unhealthy { reason: String, severity: Severity },
}

/// Severity levels for unhealthy status
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum Severity {
    /// Warning - can continue operating
    Warning,
    /// Critical - should take action
    Critical,
    /// Fatal - system should stop
    Fatal,
}

/// Global health flag that can be updated by the supervision system.
/// Defaults to `true` (healthy) so that bare-bones deployments without
/// supervision still report liveness.
static GLOBAL_HEALTHY: std::sync::atomic::AtomicBool = std::sync::atomic::AtomicBool::new(true);

/// Update the global health flag used by the HTTP health endpoint.
pub fn set_global_healthy(healthy: bool) {
    GLOBAL_HEALTHY.store(healthy, std::sync::atomic::Ordering::Relaxed);
}

/// Epoch-milliseconds of the last agent-loop heartbeat. 0 means "no heartbeat
/// has ever been recorded" (bare-bones deployments), which is treated as
/// healthy so liveness isn't failed for callers that don't ping.
static LAST_HEARTBEAT_MS: std::sync::atomic::AtomicU64 = std::sync::atomic::AtomicU64::new(0);

fn now_ms() -> u64 {
    std::time::SystemTime::now()
        .duration_since(std::time::UNIX_EPOCH)
        .map(|d| d.as_millis() as u64)
        .unwrap_or(0)
}

/// Record a liveness heartbeat. Call this once per agent-loop iteration so the
/// health endpoint reflects real progress: a process whose loop is turning stays
/// healthy; one that hangs stops pinging and goes stale, so `systemd
/// WatchdogSec=` (or a k8s liveness probe) can actually restart it.
pub fn record_heartbeat() {
    // Never store 0 — that's the "never pinged" sentinel.
    LAST_HEARTBEAT_MS.store(now_ms().max(1), std::sync::atomic::Ordering::Relaxed);
}

/// Staleness threshold (seconds) before a heartbeat is considered dead. Default
/// is generous (a single step may legitimately take up to the step timeout);
/// operators can tune it via `SELFWARE_HEARTBEAT_STALE_SECS`.
fn heartbeat_stale_secs() -> u64 {
    std::env::var("SELFWARE_HEARTBEAT_STALE_SECS")
        .ok()
        .and_then(|s| s.parse::<u64>().ok())
        .filter(|&n| n > 0)
        .unwrap_or(900)
}

/// True unless a heartbeat was being recorded and has since gone stale.
fn heartbeat_healthy() -> bool {
    let last = LAST_HEARTBEAT_MS.load(std::sync::atomic::Ordering::Relaxed);
    if last == 0 {
        return true; // never pinged — don't fail liveness for non-supervised runs
    }
    now_ms().saturating_sub(last) <= heartbeat_stale_secs() * 1000
}

#[cfg(test)]
fn set_last_heartbeat_ms_for_test(ms: u64) {
    LAST_HEARTBEAT_MS.store(ms, std::sync::atomic::Ordering::Relaxed);
}

pub async fn handle_health_connection(mut stream: tokio::net::TcpStream) {
    use tokio::io::{AsyncReadExt, AsyncWriteExt};

    // Drain up to 4 KiB of incoming HTTP request headers (until `\r\n\r\n` or
    // EOF) within a short timeout so closing the socket after writing the
    // response does not trigger a TCP RST when unread request bytes remain in
    // the kernel receive buffer.
    let mut buf = [0u8; 1024];
    let mut read_total = 0usize;
    let mut tail = Vec::with_capacity(64);
    let _ = tokio::time::timeout(std::time::Duration::from_millis(200), async {
        while read_total < 4096 {
            match stream.read(&mut buf).await {
                Ok(0) | Err(_) => break,
                Ok(n) => {
                    read_total += n;
                    tail.extend_from_slice(&buf[..n]);
                    if tail.windows(4).any(|w| w == b"\r\n\r\n")
                        || tail.windows(2).any(|w| w == b"\n\n")
                    {
                        break;
                    }
                    if tail.len() > 8 {
                        let keep_from = tail.len() - 4;
                        tail.drain(..keep_from);
                    }
                }
            }
        }
    })
    .await;

    let healthy = GLOBAL_HEALTHY.load(std::sync::atomic::Ordering::Relaxed) && heartbeat_healthy();
    let response = if healthy {
        "HTTP/1.1 200 OK\r\nContent-Type: text/plain\r\nConnection: close\r\nContent-Length: 8\r\n\r\nhealthy\n"
    } else {
        "HTTP/1.1 503 Service Unavailable\r\nContent-Type: text/plain\r\nConnection: close\r\nContent-Length: 10\r\n\r\nunhealthy\n"
    };
    let _ = stream.write_all(response.as_bytes()).await;
    let _ = stream.shutdown().await;
}

/// Configuration for the minimal HTTP health endpoint.
///
/// Defaults to loopback (`127.0.0.1`) for local safety; override via
/// [`Self::with_bind_addr`] or `SELFWARE_HEALTH_BIND_ADDR` (for example,
/// `0.0.0.0` in Docker / Kubernetes pod-IP liveness probes).
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub struct HealthEndpointConfig {
    bind_addr: std::net::IpAddr,
    port: u16,
}

impl HealthEndpointConfig {
    /// Create a health endpoint configuration bound to `127.0.0.1:<port>`.
    pub fn new(port: u16) -> Self {
        Self {
            bind_addr: std::net::IpAddr::V4(std::net::Ipv4Addr::LOCALHOST),
            port,
        }
    }

    /// Create a health endpoint configuration reading `SELFWARE_HEALTH_BIND_ADDR`
    /// when set to a valid IP literal, falling back to `127.0.0.1`.
    pub fn from_env_or_default(port: u16) -> Self {
        Self {
            bind_addr: resolve_health_bind_addr_from_env(),
            port,
        }
    }

    /// Override the IP address to bind (e.g. `IpAddr::V4(Ipv4Addr::UNSPECIFIED)`
    /// for container / Kubernetes kubelet pod-IP probes).
    pub fn with_bind_addr(mut self, bind_addr: std::net::IpAddr) -> Self {
        self.bind_addr = bind_addr;
        self
    }

    /// Configured bind IP address.
    pub fn bind_addr(&self) -> std::net::IpAddr {
        self.bind_addr
    }

    /// Configured TCP port.
    pub fn port(&self) -> u16 {
        self.port
    }

    /// Full socket address (`<bind_addr>:<port>`).
    pub fn socket_addr(&self) -> std::net::SocketAddr {
        std::net::SocketAddr::new(self.bind_addr, self.port)
    }

    /// Bind and serve the HTTP health endpoint indefinitely.
    pub async fn serve(self) -> anyhow::Result<()> {
        start_health_endpoint_on(self.socket_addr()).await
    }
}

fn parse_health_bind_addr(raw: Option<&str>) -> std::net::IpAddr {
    let default_loopback = std::net::IpAddr::V4(std::net::Ipv4Addr::LOCALHOST);
    let Some(trimmed) = raw.map(str::trim).filter(|s| !s.is_empty()) else {
        return default_loopback;
    };
    match trimmed.parse::<std::net::IpAddr>() {
        Ok(ip) => ip,
        Err(err) => {
            tracing::warn!(
                value = trimmed,
                error = %err,
                "Invalid SELFWARE_HEALTH_BIND_ADDR; falling back to 127.0.0.1"
            );
            default_loopback
        }
    }
}

fn resolve_health_bind_addr_from_env() -> std::net::IpAddr {
    let val = std::env::var("SELFWARE_HEALTH_BIND_ADDR").ok();
    parse_health_bind_addr(val.as_deref())
}

async fn start_health_endpoint_on(addr: std::net::SocketAddr) -> anyhow::Result<()> {
    use tokio::net::TcpListener;

    let listener = TcpListener::bind(addr).await?;
    tracing::info!("Health endpoint listening on {}", addr);

    loop {
        if let Ok((stream, _)) = listener.accept().await {
            handle_health_connection(stream).await;
        }
    }
}

/// Start a minimal HTTP health endpoint on the given port.
///
/// Binds `127.0.0.1:<port>` by default for local safety, or
/// `<SELFWARE_HEALTH_BIND_ADDR>:<port>` when `SELFWARE_HEALTH_BIND_ADDR` is set
/// (e.g. `0.0.0.0` for Docker `HEALTHCHECK` and Kubernetes kubelet pod-IP
/// liveness probes). Returns **200** with body `healthy\n` when healthy, or
/// **503** with body `unhealthy\n` otherwise.
pub async fn start_health_endpoint(port: u16) -> anyhow::Result<()> {
    HealthEndpointConfig::from_env_or_default(port)
        .serve()
        .await
}

/// Start a minimal HTTP health endpoint bound explicitly to `bind_addr:port`.
pub async fn start_health_endpoint_with_bind_addr(
    bind_addr: std::net::IpAddr,
    port: u16,
) -> anyhow::Result<()> {
    HealthEndpointConfig::new(port)
        .with_bind_addr(bind_addr)
        .serve()
        .await
}

/// Start health endpoint if `SELFWARE_HEALTH_PORT` env var is set (binding
/// `SELFWARE_HEALTH_BIND_ADDR` or `127.0.0.1` by default).
/// Spawns the server as a background tokio task.
pub fn maybe_start_health_endpoint() {
    if let Ok(port_str) = std::env::var("SELFWARE_HEALTH_PORT") {
        if let Ok(port) = port_str.parse::<u16>() {
            let cfg = HealthEndpointConfig::from_env_or_default(port);
            tokio::spawn(async move {
                if let Err(e) = cfg.serve().await {
                    tracing::error!("Health endpoint failed: {}", e);
                }
            });
        }
    }
}

#[cfg(test)]
#[path = "../../tests/unit/supervision/health/health_test.rs"]
mod heartbeat_tests;

#[cfg(test)]
#[path = "../../tests/unit/supervision/health/health_main_test.rs"]
mod tests;

#[cfg(test)]
mod bind_addr_tests {
    use super::*;
    use std::net::{IpAddr, Ipv4Addr};

    #[test]
    fn health_endpoint_config_defaults_to_loopback_and_supports_with_bind_addr_and_env() {
        let default_cfg = HealthEndpointConfig::new(8088);
        assert_eq!(default_cfg.bind_addr(), IpAddr::V4(Ipv4Addr::LOCALHOST));
        assert_eq!(default_cfg.port(), 8088);
        assert_eq!(default_cfg.socket_addr(), "127.0.0.1:8088".parse().unwrap());

        let container_cfg = default_cfg.with_bind_addr(IpAddr::V4(Ipv4Addr::UNSPECIFIED));
        assert_eq!(container_cfg.bind_addr(), IpAddr::V4(Ipv4Addr::UNSPECIFIED));
        assert_eq!(container_cfg.socket_addr(), "0.0.0.0:8088".parse().unwrap());

        assert_eq!(
            parse_health_bind_addr(None),
            IpAddr::V4(Ipv4Addr::LOCALHOST)
        );
        assert_eq!(
            parse_health_bind_addr(Some("0.0.0.0")),
            IpAddr::V4(Ipv4Addr::UNSPECIFIED)
        );
        assert_eq!(
            parse_health_bind_addr(Some("not-an-ip")),
            IpAddr::V4(Ipv4Addr::LOCALHOST)
        );
    }
}
