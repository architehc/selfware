//! Window management for desktop automation.
//!
//! Provides cross-platform window listing, focusing, resizing, and application control.
//!
//! # Linux Implementation
//!
//! Uses a hybrid approach supporting both X11 and Wayland:
//! - **X11**: Uses `wmctrl` and `xdotool` commands
//! - **Wayland**: Uses `wlr-randr` for wlroots compositors, with fallbacks
//! - Detects display server via `$XDG_SESSION_TYPE` environment variable
//!
//! Required tools (install via package manager):
//! - `wmctrl` - Window listing and focus control
//! - `xdotool` - Window manipulation and input simulation
//! - `xprop` - Window property queries (optional, for better app name detection)

use anyhow::Result;
use serde::{Deserialize, Serialize};
use std::env;
#[cfg(any(target_os = "linux", test))]
use tracing::warn;
use tracing::{debug, info};

use super::SESSION_ENV_VARS;
use crate::safety::process_env::sanitize_command_env_preserve;

// ==========================================================================
// Window policy — optional placement/ownership rules.
//
// With NO policy configured the window manager behaves like any normal
// desktop tool: every window may be moved/resized/minimized/closed, there are
// no bounds, and `wmctrl -e` positions are sent as-is.
//
// `[computer.window_policy]` can opt into:
// - `owned_title_prefix`: only windows whose title starts with the prefix may
//   be moved, resized, minimized or closed (one gate for every mutating op).
// - `visible_region`: moves and resizes must leave the window inside it.
// - `request_scale`: divisor for `wmctrl -e` POSITION requests (mutter at
//   200% scaling doubles them, so it needs 2); sizes pass through 1:1.
// - `verify_after_move`: re-read `wmctrl -lG` after a move/resize, correct a
//   wayward landing once, and fail loudly rather than leave it off-screen.
//
// The maintainer's desktop (AGENTS.md Rule 6) is reproduced by the block in
// docs/configuration.md. These helpers are pure so they can be unit-tested
// without touching real windows.
// ==========================================================================

pub use crate::config::{VisibleRegion, WindowPolicy};

/// Translate a device-coordinate target into the `wmctrl -e` position
/// request for a compositor that multiplies requests by `scale` (mutter at
/// 200% doubles them, so `scale = 2` there). `scale` 0 or 1 passes the target
/// through. Division truncates: exact for multiples of `scale`, otherwise at
/// most `scale - 1` device pixels short — never past the target.
#[cfg_attr(not(any(target_os = "linux", test)), allow(dead_code))]
pub(crate) fn wmctrl_request_position(x: i32, y: i32, scale: u32) -> (i32, i32) {
    let s = scale.max(1) as i32;
    (x / s, y / s)
}

/// Whether a window at (x, y) of `width` x `height` lies entirely inside
/// `region`.
#[cfg_attr(
    not(any(target_os = "linux", target_os = "macos", target_os = "windows", test)),
    allow(dead_code)
)]
pub(crate) fn placement_inside_region(
    region: &VisibleRegion,
    x: i32,
    y: i32,
    width: u32,
    height: u32,
) -> bool {
    let w = i32::try_from(width).unwrap_or(i32::MAX);
    let h = i32::try_from(height).unwrap_or(i32::MAX);
    x >= region.x_min
        && x.saturating_add(w) <= region.x_max
        && y >= region.y_min
        && y.saturating_add(h) <= region.y_max
}

/// Clamp a placement target into `region`, for the "fix it immediately"
/// correction step. A window larger than the region is pinned to its
/// top-left corner.
#[cfg_attr(not(any(target_os = "linux", test)), allow(dead_code))]
pub(crate) fn clamp_to_region(
    region: &VisibleRegion,
    x: i32,
    y: i32,
    width: u32,
    height: u32,
) -> (i32, i32) {
    let w = i32::try_from(width).unwrap_or(i32::MAX);
    let h = i32::try_from(height).unwrap_or(i32::MAX);
    let x_max = region.x_max.saturating_sub(w).max(region.x_min);
    let y_max = region.y_max.saturating_sub(h).max(region.y_min);
    (x.clamp(region.x_min, x_max), y.clamp(region.y_min, y_max))
}

/// Whether `title` is owned under `prefix` (trimmed title starts with it).
/// No prefix means every window is owned.
#[cfg_attr(
    not(any(target_os = "linux", target_os = "macos", target_os = "windows", test)),
    allow(dead_code)
)]
pub(crate) fn window_title_owned(prefix: Option<&str>, title: &str) -> bool {
    match prefix {
        None => true,
        Some(p) => title.trim().starts_with(p),
    }
}

/// Format the `wmctrl -e` gravity,x,y,w,h argument to restore `orig` using
/// `request_scale` for `(x, y)` and 1:1 device dimensions for `(w, h)`.
#[cfg_attr(not(any(target_os = "linux", test)), allow(dead_code))]
pub(crate) fn rollback_wmctrl_e_arg(orig: (i32, i32, u32, u32), scale: u32) -> String {
    let (req_x, req_y) = wmctrl_request_position(orig.0, orig.1, scale);
    format!("0,{},{},{},{}", req_x, req_y, orig.2, orig.3)
}

/// Byte offset right after the `field_count`-th whitespace-delimited field in `line`.
#[cfg_attr(not(any(target_os = "linux", test)), allow(dead_code))]
fn nth_whitespace_field_end(line: &str, field_count: usize) -> Option<usize> {
    if field_count == 0 {
        return Some(0);
    }
    let bytes = line.as_bytes();
    let mut idx = 0;
    let len = bytes.len();
    for _ in 0..field_count {
        while idx < len && bytes[idx].is_ascii_whitespace() {
            idx += 1;
        }
        if idx >= len {
            return None;
        }
        while idx < len && !bytes[idx].is_ascii_whitespace() {
            idx += 1;
        }
    }
    Some(idx)
}

/// Parse one `wmctrl -l -G -p` line (`0xID desktop pid x y w h client_machine title...`)
/// by whitespace column positions rather than `line.find(hostname)`.
#[cfg_attr(not(any(target_os = "linux", test)), allow(dead_code))]
pub(crate) fn parse_wmctrl_line_with_geom(
    line: &str,
) -> Option<(u64, i32, i32, u32, u32, &str, &str)> {
    let mut iter = line.split_whitespace();
    let hex_id = iter.next()?;
    let _desktop = iter.next()?;
    let _pid = iter.next()?;
    let x = iter.next()?.parse::<i32>().ok()?;
    let y = iter.next()?.parse::<i32>().ok()?;
    let width = iter.next()?.parse::<u32>().ok()?;
    let height = iter.next()?.parse::<u32>().ok()?;
    let hostname = iter.next()?;
    let wid = u64::from_str_radix(hex_id.trim_start_matches("0x"), 16).ok()?;
    if wid == 0 {
        return None;
    }
    let host_end = nth_whitespace_field_end(line, 8)?;
    let title = line[host_end..].trim();
    if title.is_empty() {
        return None;
    }
    Some((wid, x, y, width, height, hostname, title))
}

/// Parse one `wmctrl -l -p` line (`0xID desktop pid client_machine title...`)
/// by whitespace column positions rather than `line.find(hostname)`.
#[cfg_attr(not(any(target_os = "linux", test)), allow(dead_code))]
pub(crate) fn parse_wmctrl_line_no_geom(line: &str) -> Option<(u64, &str, &str)> {
    let mut iter = line.split_whitespace();
    let hex_id = iter.next()?;
    let _desktop = iter.next()?;
    let _pid = iter.next()?;
    let hostname = iter.next()?;
    let wid = u64::from_str_radix(hex_id.trim_start_matches("0x"), 16).ok()?;
    if wid == 0 {
        return None;
    }
    let host_end = nth_whitespace_field_end(line, 4)?;
    let title = line[host_end..].trim();
    if title.is_empty() {
        return None;
    }
    Some((wid, hostname, title))
}

/// Extract `(x, y, width, height)` strictly from `wmctrl -l -G -p` output
/// (`0xID desktop pid x y w h client_machine title...`), immune to numeric hostnames.
#[cfg_attr(not(any(target_os = "linux", test)), allow(dead_code))]
fn window_geometry_from_wmctrl_lgp(stdout: &[u8], id: u64) -> Option<(i32, i32, u32, u32)> {
    for line in String::from_utf8_lossy(stdout).lines() {
        let parts: Vec<&str> = line.split_whitespace().collect();
        if parts.len() < 8 {
            continue;
        }
        let Ok(wid) = u64::from_str_radix(parts[0].trim_start_matches("0x"), 16) else {
            continue;
        };
        if wid != id {
            continue;
        }
        if let (Ok(_pid), Ok(x), Ok(y), Ok(width), Ok(height)) = (
            parts[2].parse::<u32>(),
            parts[3].parse::<i32>(),
            parts[4].parse::<i32>(),
            parts[5].parse::<u32>(),
            parts[6].parse::<u32>(),
        ) {
            return Some((x, y, width, height));
        }
    }
    None
}

/// Extract (x, y, width, height) for `id` from `wmctrl -l -G -p` or `wmctrl -l -G`
/// output — the post-placement sanity check's data source.
#[cfg_attr(not(test), allow(dead_code))]
fn window_geometry_from_wmctrl_lg(stdout: &[u8], id: u64) -> Option<(i32, i32, u32, u32)> {
    for line in String::from_utf8_lossy(stdout).lines() {
        let parts: Vec<&str> = line.split_whitespace().collect();
        if parts.len() < 7 {
            continue;
        }
        let Ok(wid) = u64::from_str_radix(parts[0].trim_start_matches("0x"), 16) else {
            continue;
        };
        if wid != id {
            continue;
        }
        // `wmctrl -l -G -p` with a non-empty title has >= 9 columns:
        // `0xID desktop pid x y w h hostname title...`
        if parts.len() >= 9 && parts[2].parse::<u32>().is_ok() {
            if let (Ok(x), Ok(y), Ok(width), Ok(height)) = (
                parts[3].parse::<i32>(),
                parts[4].parse::<i32>(),
                parts[5].parse::<u32>(),
                parts[6].parse::<u32>(),
            ) {
                return Some((x, y, width, height));
            }
        }
        // `wmctrl -l -G` (without `-p`) has 8+ columns: `0xID desktop x y w h hostname title`
        if let (Ok(x), Ok(y), Ok(width), Ok(height)) = (
            parts[2].parse::<i32>(),
            parts[3].parse::<i32>(),
            parts[4].parse::<u32>(),
            parts[5].parse::<u32>(),
        ) {
            return Some((x, y, width, height));
        }
    }
    None
}

#[cfg(target_os = "macos")]
use anyhow::Context;
#[cfg(target_os = "macos")]
use std::collections::HashMap;
#[cfg(target_os = "macos")]
use std::sync::{Arc, Mutex};

/// Unique window identifier.
#[derive(Debug, Clone, PartialEq, Eq, Hash, Serialize, Deserialize)]
pub struct WindowId(pub u64);

/// Information about a window.
#[derive(Debug, Clone, Serialize, Deserialize)]
pub struct WindowInfo {
    /// Platform-specific window ID.
    pub id: WindowId,
    /// Window title.
    pub title: String,
    /// Application/process name.
    pub app_name: String,
    /// Window position (x, y).
    pub x: i32,
    pub y: i32,
    /// Window size.
    pub width: u32,
    pub height: u32,
    /// Whether the window is currently focused.
    pub is_focused: bool,
    /// Whether the window is minimized.
    pub is_minimized: bool,
}

/// Display server type for Linux.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum DisplayServer {
    /// X11 display server
    X11,
    /// Wayland display server
    Wayland,
    /// Unknown or unsupported display server
    Unknown,
}

impl DisplayServer {
    /// Detect the current display server from environment variables.
    pub fn detect() -> Self {
        // Check XDG_SESSION_TYPE first
        match env::var("XDG_SESSION_TYPE").as_deref() {
            Ok("wayland") => return DisplayServer::Wayland,
            Ok("x11") => return DisplayServer::X11,
            _ => {}
        }

        // Fallback: Check if WAYLAND_DISPLAY is set
        if env::var("WAYLAND_DISPLAY").is_ok() {
            return DisplayServer::Wayland;
        }

        // Fallback: Check if DISPLAY is set (X11)
        if env::var("DISPLAY").is_ok() {
            return DisplayServer::X11;
        }

        DisplayServer::Unknown
    }

    /// Check if this display server is supported for window management.
    pub fn is_supported(&self) -> bool {
        matches!(self, DisplayServer::X11 | DisplayServer::Wayland)
    }
}

/// Window manager that uses the appropriate platform backend.
pub struct WindowManager {
    /// Detected display server (Linux only)
    #[cfg(target_os = "linux")]
    display_server: DisplayServer,
    /// Mapping from WindowId to app name for macOS focus operations
    #[cfg(target_os = "macos")]
    window_id_to_app: Arc<Mutex<HashMap<WindowId, String>>>,
    /// Optional placement/ownership policy (`[computer.window_policy]`).
    /// `None` means unrestricted.
    policy: Option<WindowPolicy>,
}

impl WindowManager {
    /// A window manager with no policy: no ownership gate, no bounds, and no
    /// position scaling.
    pub fn new() -> Self {
        Self::with_policy(None)
    }

    /// A window manager enforcing `policy` (or unrestricted when `None`).
    pub fn with_policy(policy: Option<WindowPolicy>) -> Self {
        #[cfg(target_os = "linux")]
        {
            let display_server = DisplayServer::detect();
            info!("Detected display server: {:?}", display_server);
            Self {
                display_server,
                policy,
            }
        }

        #[cfg(target_os = "macos")]
        {
            Self {
                window_id_to_app: Arc::new(Mutex::new(HashMap::new())),
                policy,
            }
        }

        #[cfg(not(any(target_os = "macos", target_os = "linux")))]
        {
            Self { policy }
        }
    }

    /// A window manager configured from the `[computer]` config section.
    pub fn from_config(config: &crate::config::ComputerConfig) -> Self {
        Self::with_policy(config.window_policy.clone())
    }

    /// The active window policy, if any.
    pub fn policy(&self) -> Option<&WindowPolicy> {
        self.policy.as_ref()
    }

    /// Get the detected display server (Linux only).
    #[cfg(target_os = "linux")]
    pub fn display_server(&self) -> DisplayServer {
        self.display_server
    }

    /// Check if window management is available on this platform.
    pub async fn is_available(&self) -> bool {
        #[cfg(target_os = "linux")]
        {
            if !self.display_server.is_supported() {
                return false;
            }
            // Check if required tools are available
            self.check_tool_available("wmctrl").await || self.check_tool_available("xdotool").await
        }

        #[cfg(target_os = "macos")]
        {
            self.check_tool_available("osascript").await
        }

        #[cfg(target_os = "windows")]
        {
            super::xdotool::can_use_native_windows_powershell()
        }

        #[cfg(not(any(target_os = "macos", target_os = "linux", target_os = "windows")))]
        {
            false
        }
    }

    #[cfg(any(target_os = "linux", target_os = "macos"))]
    async fn check_tool_available(&self, tool: &str) -> bool {
        let mut cmd = tokio::process::Command::new("which");
        sanitize_command_env_preserve(&mut cmd, SESSION_ENV_VARS);
        cmd.arg(tool)
            .output()
            .await
            .map(|o| o.status.success())
            .unwrap_or(false)
    }

    /// List all visible windows.
    pub async fn list_windows(&self) -> Result<Vec<WindowInfo>> {
        #[cfg(target_os = "macos")]
        {
            self.list_windows_macos().await
        }
        #[cfg(target_os = "linux")]
        {
            self.list_windows_linux().await
        }
        #[cfg(target_os = "windows")]
        {
            self.list_windows_windows().await
        }
        #[cfg(not(any(target_os = "macos", target_os = "linux", target_os = "windows")))]
        {
            anyhow::bail!("window listing is not supported on this platform")
        }
    }

    /// Get the currently focused window.
    pub async fn get_active_window(&self) -> Result<WindowInfo> {
        #[cfg(target_os = "linux")]
        {
            self.get_active_window_linux().await
        }
        #[cfg(not(target_os = "linux"))]
        {
            let windows = self.list_windows().await?;
            windows
                .into_iter()
                .find(|w| w.is_focused)
                .ok_or_else(|| anyhow::anyhow!("No active window found"))
        }
    }

    /// Focus a window by ID.
    pub async fn focus_window(&self, id: &WindowId) -> Result<()> {
        debug!("Focusing window: {:?}", id);
        #[cfg(target_os = "linux")]
        {
            self.focus_window_linux(id).await?;
        }
        #[cfg(target_os = "macos")]
        {
            self.focus_window_macos(id).await?;
        }
        #[cfg(target_os = "windows")]
        {
            self.focus_window_windows(id).await?;
        }
        #[cfg(not(any(target_os = "linux", target_os = "macos", target_os = "windows")))]
        {
            anyhow::bail!(
                "window focus_window({:?}) is not supported on this platform",
                id
            );
        }
        #[cfg(any(target_os = "linux", target_os = "macos", target_os = "windows"))]
        Ok(())
    }

    /// Resize a window by ID.
    pub async fn resize_window(&self, id: &WindowId, width: u32, height: u32) -> Result<()> {
        debug!("Resizing window {:?} to {}x{}", id, width, height);
        #[cfg(target_os = "linux")]
        {
            self.resize_window_linux(id, width, height).await?;
            Ok(())
        }
        #[cfg(target_os = "macos")]
        {
            self.resize_window_macos(id, width, height).await?;
            Ok(())
        }
        #[cfg(target_os = "windows")]
        {
            self.resize_window_windows(id, width, height).await?;
            Ok(())
        }
        #[cfg(not(any(target_os = "linux", target_os = "macos", target_os = "windows")))]
        {
            anyhow::bail!(
                "window resize_window({:?}, {}x{}) is not supported on this platform",
                id,
                width,
                height
            );
        }
    }

    /// Move a window to specific coordinates.
    pub async fn move_window(&self, id: &WindowId, x: i32, y: i32) -> Result<()> {
        debug!("Moving window {:?} to position {}, {}", id, x, y);
        #[cfg(target_os = "linux")]
        {
            self.move_window_linux(id, x, y).await?;
            Ok(())
        }
        #[cfg(target_os = "macos")]
        {
            self.move_window_macos(id, x, y).await?;
            Ok(())
        }
        #[cfg(target_os = "windows")]
        {
            self.move_window_windows(id, x, y).await?;
            Ok(())
        }
        #[cfg(not(any(target_os = "linux", target_os = "macos", target_os = "windows")))]
        {
            anyhow::bail!(
                "window move_window({:?}, {}, {}) is not supported on this platform",
                id,
                x,
                y
            );
        }
    }

    /// Minimize a window.
    pub async fn minimize_window(&self, id: &WindowId) -> Result<()> {
        debug!("Minimizing window {:?}", id);
        #[cfg(target_os = "linux")]
        {
            self.minimize_window_linux(id).await?;
            Ok(())
        }
        #[cfg(target_os = "macos")]
        {
            self.minimize_window_macos(id).await?;
            Ok(())
        }
        #[cfg(target_os = "windows")]
        {
            self.minimize_window_windows(id).await?;
            Ok(())
        }
        #[cfg(not(any(target_os = "linux", target_os = "macos", target_os = "windows")))]
        {
            anyhow::bail!(
                "window minimize_window({:?}) is not supported on this platform",
                id
            );
        }
    }

    /// Close a window.
    pub async fn close_window(&self, id: &WindowId) -> Result<()> {
        debug!("Closing window {:?}", id);
        #[cfg(target_os = "linux")]
        {
            self.close_window_linux(id).await?;
            Ok(())
        }
        #[cfg(target_os = "macos")]
        {
            self.close_window_macos(id).await?;
            Ok(())
        }
        #[cfg(target_os = "windows")]
        {
            self.close_window_windows(id).await?;
            Ok(())
        }
        #[cfg(not(any(target_os = "linux", target_os = "macos", target_os = "windows")))]
        {
            anyhow::bail!(
                "window close_window({:?}) is not supported on this platform",
                id
            );
        }
    }

    /// Validate an application name before passing it to desktop launchers.
    pub(crate) fn validate_app_name(app_name: &str) -> Result<&str> {
        let trimmed = app_name.trim();
        if trimmed.is_empty() {
            anyhow::bail!("Application name cannot be empty");
        }
        if trimmed.contains('/')
            || trimmed.contains('\\')
            || trimmed.contains('\0')
            || trimmed.contains("..")
        {
            anyhow::bail!(
                "Invalid application name '{}': path separators and traversal sequences are not allowed",
                app_name
            );
        }
        Ok(trimmed)
    }

    /// Launch an application.
    pub async fn launch_app(&self, app_name: &str) -> Result<()> {
        let app_name = Self::validate_app_name(app_name)?;
        info!("Launching application: {}", app_name);

        #[cfg(target_os = "macos")]
        {
            let mut cmd = tokio::process::Command::new("open");
            sanitize_command_env_preserve(&mut cmd, SESSION_ENV_VARS);
            let output = cmd
                .arg("-a")
                .arg(app_name)
                .output()
                .await
                .map_err(|e| anyhow::anyhow!("Failed to launch '{}': {}", app_name, e))?;
            if !output.status.success() {
                let stderr = String::from_utf8_lossy(&output.stderr);
                anyhow::bail!("Failed to launch '{}': {}", app_name, stderr.trim());
            }
            Ok(())
        }

        #[cfg(target_os = "linux")]
        {
            // Try to find the application in PATH
            let mut cmd = tokio::process::Command::new("which");
            sanitize_command_env_preserve(&mut cmd, SESSION_ENV_VARS);
            let which_output = cmd.arg(app_name).output().await;

            let exists = matches!(which_output, Ok(ref o) if o.status.success());

            if !exists {
                // Try common desktop file locations
                let desktop_file = format!("/usr/share/applications/{}.desktop", app_name);
                if tokio::fs::try_exists(&desktop_file).await.unwrap_or(false) {
                    let mut cmd = tokio::process::Command::new("gtk-launch");
                    sanitize_command_env_preserve(&mut cmd, SESSION_ENV_VARS);
                    cmd.arg(app_name)
                        .spawn()
                        .map_err(|e| anyhow::anyhow!("Failed to launch '{}': {}", app_name, e))?;
                    return Ok(());
                }

                anyhow::bail!("Application '{}' not found in PATH", app_name);
            }

            let mut cmd = tokio::process::Command::new(app_name);
            sanitize_command_env_preserve(&mut cmd, SESSION_ENV_VARS);
            cmd.spawn()
                .map_err(|e| anyhow::anyhow!("Failed to launch '{}': {}", app_name, e))?;
            Ok(())
        }

        #[cfg(target_os = "windows")]
        {
            let mut cmd = tokio::process::Command::new("powershell.exe");
            sanitize_command_env_preserve(&mut cmd, SESSION_ENV_VARS);
            let output = cmd
                .args([
                    "-NoProfile",
                    "-NonInteractive",
                    "-Command",
                    "Start-Process -FilePath ([string]$env:SELFWARE_LAUNCH_APP)",
                ])
                .env("SELFWARE_LAUNCH_APP", app_name)
                .output()
                .await
                .map_err(|e| anyhow::anyhow!("Failed to launch '{}': {}", app_name, e))?;
            if !output.status.success() {
                let stderr = String::from_utf8_lossy(&output.stderr);
                anyhow::bail!("Failed to launch '{}': {}", app_name, stderr.trim());
            }
            Ok(())
        }

        #[cfg(not(any(target_os = "linux", target_os = "macos", target_os = "windows")))]
        {
            anyhow::bail!(
                "launch_app('{}') is not supported on this platform",
                app_name
            );
        }
    }

    // ==================== Linux Implementations ====================

    #[cfg(target_os = "linux")]
    async fn list_windows_linux(&self) -> Result<Vec<WindowInfo>> {
        match self.display_server {
            DisplayServer::X11 => match self.list_windows_wmctrl().await {
                Ok(windows) => Ok(windows),
                Err(wmctrl_err) => match self.list_windows_xdotool().await {
                    Ok(windows) => Ok(windows),
                    Err(xdotool_err) => resolve_linux_window_listing(
                        DisplayServer::X11,
                        Some(Err(wmctrl_err)),
                        Some(Err(xdotool_err)),
                    ),
                },
            },
            DisplayServer::Wayland => {
                // Wayland has limited window management support; wmctrl may work via XWayland
                warn!("Wayland window management is limited; trying available tools");
                let wmctrl_res = self.list_windows_wmctrl().await;
                resolve_linux_window_listing(DisplayServer::Wayland, Some(wmctrl_res), None)
            }
            DisplayServer::Unknown => {
                resolve_linux_window_listing(DisplayServer::Unknown, None, None)
            }
        }
    }

    #[cfg(target_os = "linux")]
    async fn list_windows_wmctrl(&self) -> Result<Vec<WindowInfo>> {
        // Try with geometry info first (-G flag)
        let mut cmd = tokio::process::Command::new("wmctrl");
        sanitize_command_env_preserve(&mut cmd, SESSION_ENV_VARS);
        let output = cmd
            .args(["-l", "-G", "-p"])
            .output()
            .await
            .map_err(|e| anyhow::anyhow!("wmctrl not available: {}", e))?;

        if !output.status.success() {
            // Try without -G flag for older wmctrl versions
            let mut cmd = tokio::process::Command::new("wmctrl");
            sanitize_command_env_preserve(&mut cmd, SESSION_ENV_VARS);
            let output_no_geom = cmd
                .args(["-l", "-p"])
                .output()
                .await
                .map_err(|e| anyhow::anyhow!("wmctrl not available: {}", e))?;

            if !output_no_geom.status.success() {
                anyhow::bail!("wmctrl failed with status {}", output_no_geom.status);
            }

            return self
                .parse_wmctrl_output_no_geom(&output_no_geom.stdout)
                .await;
        }

        self.parse_wmctrl_output_with_geom(&output.stdout).await
    }

    #[cfg(target_os = "linux")]
    async fn parse_wmctrl_output_with_geom(&self, stdout: &[u8]) -> Result<Vec<WindowInfo>> {
        let active_id = self.get_active_window_id_xdotool().await.ok();
        let stdout_str = String::from_utf8_lossy(stdout);
        let mut windows = Vec::new();

        for line in stdout_str.lines() {
            let Some((wid, x, y, width, height, hostname, title_str)) =
                parse_wmctrl_line_with_geom(line)
            else {
                continue;
            };
            let title = title_str.to_string();

            let is_focused = active_id.as_ref() == Some(&wid);

            // Try to get better app name using xprop
            let app_name = self
                .get_window_class_xprop(wid)
                .await
                .unwrap_or_else(|_| hostname.to_string());

            windows.push(WindowInfo {
                id: WindowId(wid),
                title,
                app_name,
                x,
                y,
                width,
                height,
                is_focused,
                is_minimized: false, // wmctrl doesn't provide this info
            });
        }

        Ok(windows)
    }

    #[cfg(target_os = "linux")]
    async fn parse_wmctrl_output_no_geom(&self, stdout: &[u8]) -> Result<Vec<WindowInfo>> {
        let active_id = self.get_active_window_id_xdotool().await.ok();
        let stdout_str = String::from_utf8_lossy(stdout);
        let mut windows = Vec::new();

        for line in stdout_str.lines() {
            let Some((wid, hostname, title_str)) = parse_wmctrl_line_no_geom(line) else {
                continue;
            };
            let title = title_str.to_string();

            let is_focused = active_id.as_ref() == Some(&wid);

            // Try to get geometry from xdotool
            let (x, y, width, height) = self
                .get_window_geometry_xdotool(wid)
                .await
                .unwrap_or((0, 0, 0, 0));

            // Try to get better app name using xprop
            let app_name = self
                .get_window_class_xprop(wid)
                .await
                .unwrap_or_else(|_| hostname.to_string());

            windows.push(WindowInfo {
                id: WindowId(wid),
                title,
                app_name,
                x,
                y,
                width,
                height,
                is_focused,
                is_minimized: false,
            });
        }

        Ok(windows)
    }

    #[cfg(target_os = "linux")]
    async fn get_window_class_xprop(&self, wid: u64) -> Result<String> {
        let mut cmd = tokio::process::Command::new("xprop");
        sanitize_command_env_preserve(&mut cmd, SESSION_ENV_VARS);
        let output = cmd
            .args(["-id", &format!("0x{:x}", wid), "WM_CLASS"])
            .output()
            .await
            .map_err(|e| anyhow::anyhow!("xprop not available: {}", e))?;

        if !output.status.success() {
            anyhow::bail!("xprop failed");
        }

        let stdout = String::from_utf8_lossy(&output.stdout);
        // Parse: WM_CLASS(STRING) = "instance", "class"
        if let Some(eq_pos) = stdout.find(" = \"") {
            // Parse WM_CLASS(STRING) = "instance", "class"
            let rest = &stdout[eq_pos + 3..];
            let quoted: Vec<&str> = rest
                .split('"')
                .enumerate()
                .filter(|(i, _)| i % 2 == 1)
                .map(|(_, s)| s)
                .collect();
            if let Some(class) = quoted.get(1) {
                return Ok(class.to_string());
            } else if let Some(instance) = quoted.first() {
                return Ok(instance.to_string());
            }
        }

        anyhow::bail!("Could not parse WM_CLASS")
    }

    #[cfg(target_os = "linux")]
    async fn get_window_geometry_xdotool(&self, wid: u64) -> Result<(i32, i32, u32, u32)> {
        let mut cmd = tokio::process::Command::new("xdotool");
        sanitize_command_env_preserve(&mut cmd, SESSION_ENV_VARS);
        let output = cmd
            .args(["getwindowgeometry", &wid.to_string()])
            .output()
            .await
            .map_err(|e| anyhow::anyhow!("xdotool not available: {}", e))?;

        if !output.status.success() {
            anyhow::bail!("xdotool getwindowgeometry failed");
        }

        let stdout = String::from_utf8_lossy(&output.stdout);
        let mut x = 0i32;
        let mut y = 0i32;
        let mut width = 0u32;
        let mut height = 0u32;

        for line in stdout.lines() {
            if line.contains("Position:") {
                // Format: Position: 100,200 (screen: 0)
                if let Some(pos_start) = line.find("Position: ") {
                    let pos_str = &line[pos_start + 10..];
                    if let Some(comma_pos) = pos_str.find(',') {
                        if let Some(paren_pos) = pos_str.find('(') {
                            x = pos_str[..comma_pos].trim().parse().unwrap_or(0);
                            y = pos_str[comma_pos + 1..paren_pos]
                                .trim()
                                .parse()
                                .unwrap_or(0);
                        }
                    }
                }
            } else if line.contains("Geometry:") {
                // Format: Geometry: 800x600
                if let Some(geom_start) = line.find("Geometry: ") {
                    let geom_str = &line[geom_start + 10..];
                    if let Some(x_pos) = geom_str.find('x') {
                        width = geom_str[..x_pos].trim().parse().unwrap_or(0);
                        height = geom_str[x_pos + 1..].trim().parse().unwrap_or(0);
                    }
                }
            }
        }

        Ok((x, y, width, height))
    }

    #[cfg(target_os = "linux")]
    async fn list_windows_xdotool(&self) -> Result<Vec<WindowInfo>> {
        let mut cmd = tokio::process::Command::new("xdotool");
        sanitize_command_env_preserve(&mut cmd, SESSION_ENV_VARS);
        let output = cmd
            .args(["search", "--onlyvisible", "--name", ""])
            .output()
            .await
            .map_err(|e| anyhow::anyhow!("xdotool not available: {}", e))?;

        if !output.status.success() {
            let raw_stderr = String::from_utf8_lossy(&output.stderr);
            let stderr = crate::safety::redact::redact_secrets(raw_stderr.trim());
            // xdotool search exits 1 with empty stdout/stderr when connected to X11
            // and 0 visible windows match; an X11 connection failure writes to stderr.
            if output.status.code() == Some(1) && output.stdout.is_empty() && stderr.is_empty() {
                return Ok(Vec::new());
            }
            if stderr.is_empty() {
                anyhow::bail!("xdotool search failed with status {}", output.status);
            }
            anyhow::bail!("xdotool search failed: {}", stderr);
        }

        let active_id = self.get_active_window_id_xdotool().await.ok();
        let stdout = String::from_utf8_lossy(&output.stdout);
        let mut windows = Vec::new();

        for line in stdout.lines() {
            let wid: u64 = match line.trim().parse() {
                Ok(id) => id,
                Err(_) => continue,
            };

            let mut cmd = tokio::process::Command::new("xdotool");
            sanitize_command_env_preserve(&mut cmd, SESSION_ENV_VARS);
            let name_output = cmd.args(["getwindowname", &wid.to_string()]).output().await;

            let title = match name_output {
                Ok(out) if out.status.success() => {
                    String::from_utf8_lossy(&out.stdout).trim().to_string()
                }
                _ => String::new(),
            };

            // Skip windows with no title
            if title.is_empty() {
                continue;
            }

            let is_focused = active_id.as_ref() == Some(&wid);

            // Get geometry
            let (x, y, width, height) = self
                .get_window_geometry_xdotool(wid)
                .await
                .unwrap_or((0, 0, 0, 0));

            // Get app name
            let app_name = self
                .get_window_class_xprop(wid)
                .await
                .unwrap_or_else(|_| title.clone());

            windows.push(WindowInfo {
                id: WindowId(wid),
                title: title.clone(),
                app_name,
                x,
                y,
                width,
                height,
                is_focused,
                is_minimized: false,
            });
        }

        Ok(windows)
    }

    #[cfg(target_os = "linux")]
    async fn get_active_window_id_xdotool(&self) -> Result<u64> {
        let mut cmd = tokio::process::Command::new("xdotool");
        sanitize_command_env_preserve(&mut cmd, SESSION_ENV_VARS);
        let output = cmd
            .arg("getactivewindow")
            .output()
            .await
            .map_err(|e| anyhow::anyhow!("xdotool not available: {}", e))?;

        if !output.status.success() {
            anyhow::bail!("xdotool getactivewindow failed");
        }

        let id_str = String::from_utf8_lossy(&output.stdout);
        id_str
            .trim()
            .parse::<u64>()
            .map_err(|e| anyhow::anyhow!("Failed to parse window id: {}", e))
    }

    #[cfg(target_os = "linux")]
    async fn get_active_window_linux(&self) -> Result<WindowInfo> {
        let wid = self.get_active_window_id_xdotool().await?;

        let mut cmd = tokio::process::Command::new("xdotool");
        sanitize_command_env_preserve(&mut cmd, SESSION_ENV_VARS);
        let name_output = cmd
            .args(["getwindowname", &wid.to_string()])
            .output()
            .await?;

        let title = if name_output.status.success() {
            String::from_utf8_lossy(&name_output.stdout)
                .trim()
                .to_string()
        } else {
            String::new()
        };

        let app_name = self
            .get_window_class_xprop(wid)
            .await
            .unwrap_or_else(|_| title.clone());

        let (x, y, width, height) = self
            .get_window_geometry_xdotool(wid)
            .await
            .unwrap_or((0, 0, 0, 0));

        Ok(WindowInfo {
            id: WindowId(wid),
            title,
            app_name,
            x,
            y,
            width,
            height,
            is_focused: true,
            is_minimized: false,
        })
    }

    #[cfg(target_os = "linux")]
    async fn focus_window_linux(&self, id: &WindowId) -> Result<()> {
        linux_focus_window_with_ops(self.policy.as_ref(), self, id).await
    }

    #[cfg(target_os = "linux")]
    async fn focus_window_raw_linux(&self, id: &WindowId) -> Result<()> {
        let id_str = format!("0x{:x}", id.0);

        // Try wmctrl first
        let mut cmd = tokio::process::Command::new("wmctrl");
        sanitize_command_env_preserve(&mut cmd, SESSION_ENV_VARS);
        let wmctrl_result = cmd.args(["-i", "-a", &id_str]).output().await;

        if let Ok(output) = &wmctrl_result {
            if output.status.success() {
                debug!("Focused window {} via wmctrl", id_str);
                return Ok(());
            }
            let stderr = String::from_utf8_lossy(&output.stderr);
            debug!("wmctrl focus failed: {}", stderr);
        }
        if let Err(e) = &wmctrl_result {
            debug!("wmctrl not available: {}", e);
        }

        // Fall back to xdotool
        let mut cmd = tokio::process::Command::new("xdotool");
        sanitize_command_env_preserve(&mut cmd, SESSION_ENV_VARS);
        match cmd
            .args(["windowactivate", &id.0.to_string()])
            .output()
            .await
        {
            Ok(output) if output.status.success() => {
                debug!("Focused window {} via xdotool", id.0);
                Ok(())
            }
            Ok(output) => {
                let stderr = String::from_utf8_lossy(&output.stderr);
                anyhow::bail!("xdotool windowactivate failed: {}", stderr);
            }
            Err(e) => {
                anyhow::bail!("Neither wmctrl nor xdotool succeeded: {}", e);
            }
        }
    }

    #[cfg(target_os = "linux")]
    async fn is_window_maximized_xprop(&self, wid: u64) -> bool {
        let mut cmd = tokio::process::Command::new("xprop");
        sanitize_command_env_preserve(&mut cmd, SESSION_ENV_VARS);
        let Ok(output) = cmd
            .args(["-id", &format!("0x{:x}", wid), "_NET_WM_STATE"])
            .output()
            .await
        else {
            return false;
        };
        if !output.status.success() {
            return false;
        }
        let s = String::from_utf8_lossy(&output.stdout);
        s.contains("_NET_WM_STATE_MAXIMIZED_VERT") || s.contains("_NET_WM_STATE_MAXIMIZED_HORZ")
    }

    #[cfg(target_os = "linux")]
    async fn clear_wmctrl_maximized_state(&self, id: &WindowId) {
        let mut cmd = tokio::process::Command::new("wmctrl");
        sanitize_command_env_preserve(&mut cmd, SESSION_ENV_VARS);
        let _ = cmd
            .args([
                "-i",
                "-r",
                &format!("0x{:x}", id.0),
                "-b",
                "remove,maximized_vert,maximized_horz",
            ])
            .output()
            .await;
    }

    #[cfg(target_os = "linux")]
    async fn add_wmctrl_maximized_state(&self, id: &WindowId) {
        let mut cmd = tokio::process::Command::new("wmctrl");
        sanitize_command_env_preserve(&mut cmd, SESSION_ENV_VARS);
        let _ = cmd
            .args([
                "-i",
                "-r",
                &format!("0x{:x}", id.0),
                "-b",
                "add,maximized_vert,maximized_horz",
            ])
            .output()
            .await;
    }

    #[cfg(target_os = "linux")]
    async fn wmctrl_move_resize_raw(&self, id: &WindowId, e_arg: &str) -> bool {
        let mut cmd = tokio::process::Command::new("wmctrl");
        sanitize_command_env_preserve(&mut cmd, SESSION_ENV_VARS);
        cmd.args(["-i", "-r", &format!("0x{:x}", id.0), "-e", e_arg])
            .output()
            .await
            .is_ok_and(|o| o.status.success())
    }

    #[cfg(target_os = "linux")]
    async fn xdotool_move_raw(&self, id: &WindowId, x: i32, y: i32) -> Result<()> {
        let mut cmd = tokio::process::Command::new("xdotool");
        sanitize_command_env_preserve(&mut cmd, SESSION_ENV_VARS);
        let result = cmd
            .args([
                "windowmove",
                &id.0.to_string(),
                &x.to_string(),
                &y.to_string(),
            ])
            .output()
            .await
            .map_err(|e| anyhow::anyhow!("xdotool not available: {}", e))?;
        if !result.status.success() {
            let stderr = String::from_utf8_lossy(&result.stderr);
            anyhow::bail!("Failed to move window: {}", stderr);
        }
        Ok(())
    }

    #[cfg(target_os = "linux")]
    async fn xdotool_resize_raw(&self, id: &WindowId, width: u32, height: u32) -> Result<()> {
        let mut cmd = tokio::process::Command::new("xdotool");
        sanitize_command_env_preserve(&mut cmd, SESSION_ENV_VARS);
        let result = cmd
            .args([
                "windowsize",
                &id.0.to_string(),
                &width.to_string(),
                &height.to_string(),
            ])
            .output()
            .await
            .map_err(|e| anyhow::anyhow!("xdotool not available: {}", e))?;
        if !result.status.success() {
            let stderr = String::from_utf8_lossy(&result.stderr);
            anyhow::bail!("Failed to resize window: {}", stderr);
        }
        Ok(())
    }

    #[cfg(target_os = "linux")]
    async fn resize_window_linux(&self, id: &WindowId, width: u32, height: u32) -> Result<()> {
        linux_resize_window_with_ops(self.policy.as_ref(), self, id, width, height).await
    }

    #[cfg(target_os = "linux")]
    async fn move_window_linux(&self, id: &WindowId, x: i32, y: i32) -> Result<()> {
        linux_move_window_with_ops(self.policy.as_ref(), self, id, x, y).await
    }

    /// Run `wmctrl -l -G -p` (falling back to `xdotool getwindowgeometry` on X11 when
    /// `wmctrl` is unavailable) and return the geometry of `id`.
    #[cfg(target_os = "linux")]
    async fn verify_wmctrl_placement(&self, id: &WindowId) -> Result<Option<(i32, i32, u32, u32)>> {
        let mut cmd = tokio::process::Command::new("wmctrl");
        sanitize_command_env_preserve(&mut cmd, SESSION_ENV_VARS);
        match cmd.args(["-l", "-G", "-p"]).output().await {
            Ok(output) if output.status.success() => {
                Ok(window_geometry_from_wmctrl_lgp(&output.stdout, id.0))
            }
            wmctrl_failure => {
                if self.display_server == DisplayServer::X11 {
                    if let Ok(geom) = self.get_window_geometry_xdotool(id.0).await {
                        return Ok(Some(geom));
                    }
                }
                match wmctrl_failure {
                    Ok(output) => {
                        let raw_stderr = String::from_utf8_lossy(&output.stderr);
                        let stderr = crate::safety::redact::redact_secrets(raw_stderr.trim());
                        if stderr.is_empty() {
                            anyhow::bail!("wmctrl -l -G -p failed with status {}", output.status);
                        }
                        anyhow::bail!("wmctrl -l -G -p failed: {}", stderr);
                    }
                    Err(e) => anyhow::bail!("wmctrl not available: {}", e),
                }
            }
        }
    }

    #[cfg(target_os = "linux")]
    async fn minimize_window_linux(&self, id: &WindowId) -> Result<()> {
        linux_minimize_window_with_ops(self.policy.as_ref(), self, id).await
    }

    #[cfg(target_os = "linux")]
    async fn minimize_window_raw_linux(&self, id: &WindowId) -> Result<()> {
        let mut cmd = tokio::process::Command::new("xdotool");
        sanitize_command_env_preserve(&mut cmd, SESSION_ENV_VARS);
        let result = cmd
            .args(["windowminimize", &id.0.to_string()])
            .output()
            .await
            .map_err(|e| anyhow::anyhow!("xdotool not available: {}", e))?;

        if result.status.success() {
            debug!("Minimized window {}", id.0);
            Ok(())
        } else {
            let mut cmd = tokio::process::Command::new("wmctrl");
            sanitize_command_env_preserve(&mut cmd, SESSION_ENV_VARS);
            let result = cmd
                .args(["-i", "-r", &format!("0x{:x}", id.0), "-b", "add,hidden"])
                .output()
                .await;

            match result {
                Ok(output) if output.status.success() => {
                    debug!("Minimized window {} via wmctrl", id.0);
                    Ok(())
                }
                _ => {
                    let stderr = result
                        .as_ref()
                        .map(|o| String::from_utf8_lossy(&o.stderr).to_string())
                        .unwrap_or_default();
                    anyhow::bail!("Failed to minimize window: {}", stderr)
                }
            }
        }
    }

    #[cfg(target_os = "linux")]
    async fn close_window_linux(&self, id: &WindowId) -> Result<()> {
        linux_close_window_with_ops(self.policy.as_ref(), self, id).await
    }

    #[cfg(target_os = "linux")]
    async fn close_window_raw_linux(&self, id: &WindowId) -> Result<()> {
        let mut cmd = tokio::process::Command::new("wmctrl");
        sanitize_command_env_preserve(&mut cmd, SESSION_ENV_VARS);
        let result = cmd
            .args(["-i", "-c", &format!("0x{:x}", id.0)])
            .output()
            .await;

        if let Ok(output) = result {
            if output.status.success() {
                debug!("Closed window {} via wmctrl", id.0);
                return Ok(());
            }
        }

        let mut cmd = tokio::process::Command::new("xdotool");
        sanitize_command_env_preserve(&mut cmd, SESSION_ENV_VARS);
        let result = cmd
            .args(["windowclose", &id.0.to_string()])
            .output()
            .await
            .map_err(|e| anyhow::anyhow!("xdotool not available: {}", e))?;

        if result.status.success() {
            debug!("Closed window {} via xdotool", id.0);
            Ok(())
        } else {
            let stderr = String::from_utf8_lossy(&result.stderr);
            anyhow::bail!("Failed to close window: {}", stderr)
        }
    }

    // ==================== macOS Implementations ====================

    #[cfg(target_os = "macos")]
    async fn list_windows_macos(&self) -> Result<Vec<WindowInfo>> {
        // Query `{unix id, name}` of every visible application process in one argv-safe script
        let mut cmd = tokio::process::Command::new("osascript");
        sanitize_command_env_preserve(&mut cmd, SESSION_ENV_VARS);
        let output = cmd
            .args([
                "-e",
                "set outLines to {}",
                "-e",
                "tell application \"System Events\"",
                "-e",
                "repeat with proc in (every application process whose visible is true)",
                "-e",
                "try\nset end of outLines to ((unix id of proc) as text) & \"\\t\" & (name of proc)\nend try",
                "-e",
                "end repeat",
                "-e",
                "end tell",
                "-e",
                "set AppleScript's text item delimiters to \"\\n\"",
                "-e",
                "return outLines as text",
            ])
            .output()
            .await?;

        if !output.status.success() {
            let stderr = String::from_utf8_lossy(&output.stderr);
            if stderr.contains("not allowed") || stderr.contains("assistive") {
                anyhow::bail!(
                    "Accessibility permissions required. \
                     Please enable System Settings > Privacy & Security > Accessibility for this application."
                );
            }
            anyhow::bail!("osascript failed: {}", stderr);
        }

        let stdout = String::from_utf8_lossy(&output.stdout);
        let visible_procs = parse_macos_visible_processes(&stdout);

        // Get the frontmost process unix id
        let mut cmd = tokio::process::Command::new("osascript");
        sanitize_command_env_preserve(&mut cmd, SESSION_ENV_VARS);
        let frontmost_output = cmd
            .args([
                "-e",
                "tell application \"System Events\" to get unix id of first application process whose frontmost is true",
            ])
            .output()
            .await;

        let frontmost_pid: Option<i32> = match frontmost_output {
            Ok(out) if out.status.success() => String::from_utf8_lossy(&out.stdout)
                .trim()
                .parse::<i32>()
                .ok(),
            _ => None,
        };

        // Build the new id->identity mappings locally so we never hold a std::sync::Mutex
        // guard across an `.await`.
        let mut new_id_to_app: HashMap<WindowId, String> = HashMap::new();
        let mut new_identities: HashMap<WindowId, MacosWindowIdentity> = HashMap::new();
        let mut refreshed_pids: Vec<i32> = Vec::with_capacity(visible_procs.len());
        let mut windows = Vec::new();

        for (pid, app_name) in visible_procs {
            refreshed_pids.push(pid);
            let list_args = build_macos_list_process_windows_args(pid, &app_name);
            let mut cmd = tokio::process::Command::new("osascript");
            sanitize_command_env_preserve(&mut cmd, SESSION_ENV_VARS);
            let window_output = cmd.args(&list_args).output().await;

            let proc_windows = match window_output {
                Ok(out) if out.status.success() => {
                    let text = String::from_utf8_lossy(&out.stdout);
                    parse_macos_process_windows(&text)
                }
                _ => Vec::new(),
            };

            for pw in proc_windows {
                let window_id = encode_macos_window_id(pid, pw.window_index);
                new_id_to_app.insert(window_id.clone(), app_name.clone());
                new_identities.insert(
                    window_id.clone(),
                    MacosWindowIdentity {
                        pid,
                        app_name: app_name.clone(),
                        window_title: pw.window_title.clone(),
                        window_index: pw.window_index,
                        x: pw.x,
                        y: pw.y,
                        width: pw.width,
                        height: pw.height,
                    },
                );

                let is_focused = frontmost_pid == Some(pid) && pw.window_index == 1;

                windows.push(WindowInfo {
                    id: window_id,
                    title: pw.window_title,
                    app_name: app_name.clone(),
                    x: pw.x,
                    y: pw.y,
                    width: pw.width,
                    height: pw.height,
                    is_focused,
                    is_minimized: pw.is_minimized,
                });
            }
        }

        if let Ok(mut id_to_app) = self.window_id_to_app.lock() {
            id_to_app.retain(|wid, _| {
                let pid = (wid.0 >> 16) as i32;
                !refreshed_pids.contains(&pid)
            });
            id_to_app.extend(new_id_to_app);
        }
        if let Ok(mut reg) = global_macos_window_registry().lock() {
            reg.retain(|_, entry| !refreshed_pids.contains(&entry.pid));
            reg.extend(new_identities);
        }

        Ok(windows)
    }

    #[cfg(target_os = "macos")]
    fn enforce_macos_ownership(
        &self,
        id: &WindowId,
        window_title: &str,
        action: &str,
    ) -> Result<()> {
        if let Some(prefix) = self
            .policy
            .as_ref()
            .and_then(|p| p.owned_title_prefix.as_deref())
        {
            if !window_title_owned(Some(prefix), window_title) {
                anyhow::bail!(
                    "Refusing to {action} window {:?} ('{}'): title does not start with \
                     '{prefix}' (computer.window_policy.owned_title_prefix)",
                    id,
                    window_title
                );
            }
        }
        Ok(())
    }

    #[cfg(target_os = "macos")]
    async fn focus_window_macos(&self, id: &WindowId) -> Result<()> {
        let target = self.resolve_macos_target(id)?;
        let app_name = target.app_name().to_string();
        self.enforce_macos_ownership(id, target.ownership_title(), "focus")?;
        let _ = verify_macos_target_live(id, &target).await?;
        debug!("Focusing macOS window for app: {}", app_name);
        match &target {
            MacosResolvedTarget::Identity(ident) => {
                let args = build_macos_focus_identity_args(ident);
                run_macos_window_osascript(&args, "focus").await?;
            }
            MacosResolvedTarget::LegacyAppName(name) => {
                run_macos_focus_script(name).await?;
            }
        }
        info!("Focused macOS window for app: {}", app_name);
        Ok(())
    }

    #[cfg(target_os = "macos")]
    async fn move_window_macos(&self, id: &WindowId, x: i32, y: i32) -> Result<()> {
        let target = self.resolve_macos_target(id)?;
        self.enforce_macos_ownership(id, target.ownership_title(), "move")?;
        let (orig_x, orig_y, cur_w, cur_h) = verify_macos_target_live(id, &target).await?;
        let region = self.policy.as_ref().and_then(|p| p.visible_region);
        if let Some(region) = region {
            validate_macos_move_precheck(id, &region, x, y, cur_w, cur_h)?;
        }
        let args = match &target {
            MacosResolvedTarget::Identity(ident) => build_macos_move_identity_args(ident, x, y),
            MacosResolvedTarget::LegacyAppName(name) => build_macos_move_args(name, x, y),
        };
        run_macos_window_osascript(&args, "move").await?;
        if let Some(region) = region {
            let landed = probe_macos_landed_geometry(id, &target, (x, y, cur_w, cur_h)).await?;
            if let Err(err) = validate_macos_landed_geometry(id, &region, landed, "move") {
                let rollback_args = match &target {
                    MacosResolvedTarget::Identity(ident) => {
                        build_macos_move_identity_args(ident, orig_x, orig_y)
                    }
                    MacosResolvedTarget::LegacyAppName(name) => {
                        build_macos_move_args(name, orig_x, orig_y)
                    }
                };
                let _ = run_macos_window_osascript(&rollback_args, "move").await;
                return Err(err);
            }
        }
        Ok(())
    }

    #[cfg(target_os = "macos")]
    async fn resize_window_macos(&self, id: &WindowId, width: u32, height: u32) -> Result<()> {
        if width == 0 || height == 0 {
            anyhow::bail!("Window dimensions must be non-zero ({}x{})", width, height);
        }
        let target = self.resolve_macos_target(id)?;
        self.enforce_macos_ownership(id, target.ownership_title(), "resize")?;
        let (cur_x, cur_y, orig_w, orig_h) = verify_macos_target_live(id, &target).await?;
        let region = self.policy.as_ref().and_then(|p| p.visible_region);
        if let Some(region) = region {
            validate_macos_resize_precheck(id, &region, cur_x, cur_y, width, height)?;
        }
        let args = match &target {
            MacosResolvedTarget::Identity(ident) => {
                build_macos_resize_identity_args(ident, width, height)
            }
            MacosResolvedTarget::LegacyAppName(name) => {
                build_macos_resize_args(name, width, height)
            }
        };
        run_macos_window_osascript(&args, "resize").await?;
        if let Some(region) = region {
            let landed =
                probe_macos_landed_geometry(id, &target, (cur_x, cur_y, width, height)).await?;
            if let Err(err) = validate_macos_landed_geometry(id, &region, landed, "resize") {
                if orig_w > 0 && orig_h > 0 {
                    let rollback_args = match &target {
                        MacosResolvedTarget::Identity(ident) => {
                            build_macos_resize_identity_args(ident, orig_w, orig_h)
                        }
                        MacosResolvedTarget::LegacyAppName(name) => {
                            build_macos_resize_args(name, orig_w, orig_h)
                        }
                    };
                    let _ = run_macos_window_osascript(&rollback_args, "resize").await;
                }
                return Err(err);
            }
        }
        Ok(())
    }

    #[cfg(target_os = "macos")]
    async fn minimize_window_macos(&self, id: &WindowId) -> Result<()> {
        let target = self.resolve_macos_target(id)?;
        self.enforce_macos_ownership(id, target.ownership_title(), "minimize")?;
        let _ = verify_macos_target_live(id, &target).await?;
        let args = match &target {
            MacosResolvedTarget::Identity(ident) => build_macos_minimize_identity_args(ident),
            MacosResolvedTarget::LegacyAppName(name) => build_macos_minimize_args(name),
        };
        run_macos_window_osascript(&args, "minimize").await
    }

    #[cfg(target_os = "macos")]
    async fn close_window_macos(&self, id: &WindowId) -> Result<()> {
        let target = self.resolve_macos_target(id)?;
        self.enforce_macos_ownership(id, target.ownership_title(), "close")?;
        let _ = verify_macos_target_live(id, &target).await?;
        let args = match &target {
            MacosResolvedTarget::Identity(ident) => build_macos_close_identity_args(ident),
            MacosResolvedTarget::LegacyAppName(name) => build_macos_close_args(name),
        };
        run_macos_window_osascript(&args, "close").await
    }

    #[cfg(target_os = "macos")]
    fn resolve_macos_target(&self, id: &WindowId) -> Result<MacosResolvedTarget> {
        let global_hit = global_macos_window_registry()
            .lock()
            .map_err(|e| anyhow::anyhow!("macOS global window registry poisoned: {}", e))?
            .get(id)
            .cloned();
        if let Some(ident) = global_hit {
            return Ok(MacosResolvedTarget::Identity(ident));
        }
        if let Some(app_name) = self.lookup_macos_app_name(id)? {
            return Ok(MacosResolvedTarget::LegacyAppName(app_name));
        }
        None.context("Unknown window ID. Call list_windows() first to refresh the window list.")
    }

    #[cfg(target_os = "macos")]
    fn lookup_macos_app_name(&self, id: &WindowId) -> Result<Option<String>> {
        let id_to_app = self
            .window_id_to_app
            .lock()
            .map_err(|e| anyhow::anyhow!("macOS window ID map poisoned: {}", e))?;
        Ok(id_to_app.get(id).cloned())
    }
}

/// Build `osascript` argv that passes `app_name` via `on run argv` (`item 1 of argv`)
/// rather than interpolating untrusted characters into AppleScript source.
#[cfg(any(target_os = "macos", test))]
pub(crate) fn build_macos_focus_args(app_name: &str) -> Vec<String> {
    vec![
        "-e".to_string(),
        "on run argv".to_string(),
        "-e".to_string(),
        "set targetApp to item 1 of argv".to_string(),
        "-e".to_string(),
        "tell application targetApp to activate".to_string(),
        "-e".to_string(),
        "tell application \"System Events\" to tell process targetApp\n    set frontmost to true\n    try\n        perform action \"AXRaise\" of window 1\n    end try\nend tell".to_string(),
        "-e".to_string(),
        "end run".to_string(),
        "--".to_string(),
        app_name.to_string(),
    ]
}

/// Run an AppleScript focus invocation via `osascript` `on run argv`.
#[cfg(all(target_os = "macos", not(test)))]
async fn run_macos_focus_script(app_name: &str) -> Result<()> {
    let mut cmd = tokio::process::Command::new("osascript");
    sanitize_command_env_preserve(&mut cmd, SESSION_ENV_VARS);
    let args = build_macos_focus_args(app_name);
    let output = cmd.args(&args).output().await?;

    if !output.status.success() {
        let stderr = String::from_utf8_lossy(&output.stderr);
        if stderr.contains("not allowed") || stderr.contains("assistive") {
            anyhow::bail!(
                "Accessibility permissions required. \
                 Please enable System Settings > Privacy & Security > Accessibility for this application."
            );
        }
        anyhow::bail!("Failed to focus window: {}", stderr);
    }
    Ok(())
}

/// No-op osascript stub for tests.
///
/// Without this, tests running on macOS actually activate and raise real desktop
/// application windows, violating Rule 6 ("stay inside visible region, touch only your own windows").
#[cfg(all(target_os = "macos", test))]
async fn run_macos_focus_script(app_name: &str) -> Result<()> {
    let _ = build_macos_focus_args(app_name);
    Ok(())
}

#[cfg(any(target_os = "macos", test))]
pub(crate) fn build_macos_move_args(app_name: &str, x: i32, y: i32) -> Vec<String> {
    vec![
        "-e".to_string(),
        "on run argv".to_string(),
        "-e".to_string(),
        "set targetApp to item 1 of argv".to_string(),
        "-e".to_string(),
        "set posX to (item 2 of argv) as integer".to_string(),
        "-e".to_string(),
        "set posY to (item 3 of argv) as integer".to_string(),
        "-e".to_string(),
        "tell application \"System Events\" to tell process targetApp to set position of window 1 to {posX, posY}".to_string(),
        "-e".to_string(),
        "end run".to_string(),
        "--".to_string(),
        app_name.to_string(),
        x.to_string(),
        y.to_string(),
    ]
}

#[cfg(any(target_os = "macos", test))]
pub(crate) fn build_macos_resize_args(app_name: &str, width: u32, height: u32) -> Vec<String> {
    vec![
        "-e".to_string(),
        "on run argv".to_string(),
        "-e".to_string(),
        "set targetApp to item 1 of argv".to_string(),
        "-e".to_string(),
        "set winW to (item 2 of argv) as integer".to_string(),
        "-e".to_string(),
        "set winH to (item 3 of argv) as integer".to_string(),
        "-e".to_string(),
        "tell application \"System Events\" to tell process targetApp to set size of window 1 to {winW, winH}".to_string(),
        "-e".to_string(),
        "end run".to_string(),
        "--".to_string(),
        app_name.to_string(),
        width.to_string(),
        height.to_string(),
    ]
}

#[cfg(any(target_os = "macos", test))]
pub(crate) fn build_macos_minimize_args(app_name: &str) -> Vec<String> {
    vec![
        "-e".to_string(),
        "on run argv".to_string(),
        "-e".to_string(),
        "set targetApp to item 1 of argv".to_string(),
        "-e".to_string(),
        "tell application \"System Events\" to tell process targetApp\n    try\n        set value of attribute \"AXMinimized\" of window 1 to true\n    on error\n        click (first button of window 1 whose subrole is \"AXMinimizeButton\")\n    end try\nend tell".to_string(),
        "-e".to_string(),
        "end run".to_string(),
        "--".to_string(),
        app_name.to_string(),
    ]
}

#[cfg(any(target_os = "macos", test))]
pub(crate) fn build_macos_close_args(app_name: &str) -> Vec<String> {
    vec![
        "-e".to_string(),
        "on run argv".to_string(),
        "-e".to_string(),
        "set targetApp to item 1 of argv".to_string(),
        "-e".to_string(),
        "tell application \"System Events\" to tell process targetApp\n    click (first button of window 1 whose subrole is \"AXCloseButton\")\nend tell".to_string(),
        "-e".to_string(),
        "end run".to_string(),
        "--".to_string(),
        app_name.to_string(),
    ]
}

#[cfg(all(target_os = "macos", not(test)))]
async fn run_macos_window_osascript(args: &[String], action: &str) -> Result<()> {
    let mut cmd = tokio::process::Command::new("osascript");
    sanitize_command_env_preserve(&mut cmd, SESSION_ENV_VARS);
    let output = cmd.args(args).output().await?;
    if !output.status.success() {
        let stderr = String::from_utf8_lossy(&output.stderr);
        if stderr.contains("not allowed") || stderr.contains("assistive") {
            anyhow::bail!(
                "Accessibility permissions required. \
                 Please enable System Settings > Privacy & Security > Accessibility for this application."
            );
        }
        anyhow::bail!("Failed to {action} window: {}", stderr.trim());
    }
    Ok(())
}

/// No-op osascript stub for tests (respects AGENTS.md Rule 6: never move/resize/close live windows).
#[cfg(all(target_os = "macos", test))]
async fn run_macos_window_osascript(_args: &[String], _action: &str) -> Result<()> {
    Ok(())
}

#[cfg(any(target_os = "macos", test))]
#[derive(Debug, Clone, PartialEq, Eq)]
pub(crate) struct MacosWindowIdentity {
    pub pid: i32,
    pub app_name: String,
    pub window_title: String,
    pub window_index: usize,
    pub x: i32,
    pub y: i32,
    pub width: u32,
    pub height: u32,
}

#[cfg(any(target_os = "macos", test))]
#[derive(Debug, Clone, PartialEq, Eq)]
pub(crate) struct ParsedMacosProcessWindow {
    pub window_index: usize,
    pub x: i32,
    pub y: i32,
    pub width: u32,
    pub height: u32,
    pub is_minimized: bool,
    pub window_title: String,
}

#[cfg(any(target_os = "macos", test))]
pub(crate) fn build_macos_list_process_windows_args(pid: i32, app_name: &str) -> Vec<String> {
    vec![
        "-e".to_string(),
        "on run argv".to_string(),
        "-e".to_string(),
        "set targetPid to (item 1 of argv) as integer".to_string(),
        "-e".to_string(),
        "set targetApp to item 2 of argv".to_string(),
        "-e".to_string(),
        "set outLines to {}\ntell application \"System Events\"\n    tell (first application process whose unix id is targetPid and name is targetApp)\n        set winCount to (count of windows)\n        repeat with winIdx from 1 to winCount\n            set w to window winIdx\n            set wTitle to \"\"\n            try\n                set rawName to name of w\n                if rawName is not missing value then set wTitle to rawName as text\n            end try\n            set posX to 0\n            set posY to 0\n            set szW to 0\n            set szH to 0\n            try\n                set {posX, posY} to position of w\n                set {szW, szH} to size of w\n            end try\n            set minFlag to \"false\"\n            try\n                if (value of attribute \"AXMinimized\" of w) is true then set minFlag to \"true\"\n            end try\n            set end of outLines to (winIdx as text) & \"\\t\" & (posX as text) & \"\\t\" & (posY as text) & \"\\t\" & (szW as text) & \"\\t\" & (szH as text) & \"\\t\" & minFlag & \"\\t\" & wTitle\n        end repeat\n    end tell\nend tell\nset AppleScript's text item delimiters to \"\\n\"\nreturn outLines as text".to_string(),
        "-e".to_string(),
        "end run".to_string(),
        "--".to_string(),
        pid.to_string(),
        app_name.to_string(),
    ]
}

#[cfg(any(target_os = "macos", test))]
pub(crate) fn parse_macos_process_windows(stdout: &str) -> Vec<ParsedMacosProcessWindow> {
    let mut out = Vec::new();
    for line in stdout.lines() {
        let line = line.strip_suffix('\r').unwrap_or(line);
        if line.trim().is_empty() {
            continue;
        }
        let mut parts = line.splitn(7, '\t');
        let Some(idx_s) = parts.next() else {
            continue;
        };
        let Some(x_s) = parts.next() else {
            continue;
        };
        let Some(y_s) = parts.next() else {
            continue;
        };
        let Some(w_s) = parts.next() else {
            continue;
        };
        let Some(h_s) = parts.next() else {
            continue;
        };
        let Some(min_s) = parts.next() else {
            continue;
        };
        let title_raw = parts.next().unwrap_or("");
        let Ok(win_idx) = idx_s.trim().parse::<usize>() else {
            continue;
        };
        if win_idx == 0 {
            continue;
        }
        let x = x_s.trim().parse::<i32>().unwrap_or(0);
        let y = y_s.trim().parse::<i32>().unwrap_or(0);
        let width = w_s.trim().parse::<i64>().unwrap_or(0).max(0) as u32;
        let height = h_s.trim().parse::<i64>().unwrap_or(0).max(0) as u32;
        let is_minimized = min_s.trim().eq_ignore_ascii_case("true");
        let window_title = if title_raw == "missing value" {
            String::new()
        } else {
            title_raw.to_string()
        };
        out.push(ParsedMacosProcessWindow {
            window_index: win_idx,
            x,
            y,
            width,
            height,
            is_minimized,
            window_title,
        });
    }
    out
}

#[cfg(any(target_os = "macos", test))]
pub(crate) fn parse_macos_geometry_tsv(stdout: &str) -> Option<(i32, i32, u32, u32)> {
    let line = stdout.lines().find(|l| !l.trim().is_empty())?;
    let mut parts = line.trim().split('\t');
    let x = parts.next()?.trim().parse::<i32>().ok()?;
    let y = parts.next()?.trim().parse::<i32>().ok()?;
    let w = u32::try_from(parts.next()?.trim().parse::<i64>().ok()?.max(0)).ok()?;
    let h = u32::try_from(parts.next()?.trim().parse::<i64>().ok()?.max(0)).ok()?;
    Some((x, y, w, h))
}

#[cfg(any(target_os = "macos", test))]
pub(crate) fn validate_macos_move_precheck(
    id: &WindowId,
    region: &VisibleRegion,
    x: i32,
    y: i32,
    cur_w: u32,
    cur_h: u32,
) -> Result<()> {
    if !placement_inside_region(region, x, y, cur_w, cur_h) {
        anyhow::bail!(
            "Refusing to move window {:?} ({}x{}) to ({x}, {y}): outside configured visible region \
             (x {}-{}, y {}-{}) (computer.window_policy.visible_region)",
            id,
            cur_w,
            cur_h,
            region.x_min,
            region.x_max,
            region.y_min,
            region.y_max
        );
    }
    Ok(())
}

#[cfg(any(target_os = "macos", test))]
pub(crate) fn validate_macos_resize_precheck(
    id: &WindowId,
    region: &VisibleRegion,
    cur_x: i32,
    cur_y: i32,
    width: u32,
    height: u32,
) -> Result<()> {
    if !placement_inside_region(region, cur_x, cur_y, width, height) {
        anyhow::bail!(
            "Refusing to resize window {:?} to {width}x{height} at ({cur_x}, {cur_y}): exceeds configured visible region \
             (x {}-{}, y {}-{}) (computer.window_policy.visible_region)",
            id,
            region.x_min,
            region.x_max,
            region.y_min,
            region.y_max
        );
    }
    Ok(())
}

#[cfg(any(target_os = "macos", test))]
pub(crate) fn validate_macos_landed_geometry(
    id: &WindowId,
    region: &VisibleRegion,
    landed: (i32, i32, u32, u32),
    action: &str,
) -> Result<()> {
    let (lx, ly, lw, lh) = landed;
    if !placement_inside_region(region, lx, ly, lw, lh) {
        anyhow::bail!(
            "macOS window {:?} landed at ({lx}, {ly}) {lw}x{lh} after {action} — outside configured \
             visible region (x {}-{}, y {}-{}) (computer.window_policy.visible_region)",
            id,
            region.x_min,
            region.x_max,
            region.y_min,
            region.y_max
        );
    }
    Ok(())
}

#[cfg(target_os = "macos")]
#[derive(Debug, Clone)]
enum MacosResolvedTarget {
    Identity(MacosWindowIdentity),
    LegacyAppName(String),
}

#[cfg(target_os = "macos")]
impl MacosResolvedTarget {
    fn app_name(&self) -> &str {
        match self {
            Self::Identity(ident) => &ident.app_name,
            Self::LegacyAppName(name) => name,
        }
    }

    fn ownership_title(&self) -> &str {
        match self {
            Self::Identity(ident) => &ident.window_title,
            Self::LegacyAppName(name) => name,
        }
    }
}

#[cfg(any(target_os = "macos", test))]
pub(crate) fn encode_macos_window_id(pid: i32, window_index: usize) -> WindowId {
    let pid_u64 = u64::try_from(pid).unwrap_or(0);
    let idx_u64 = (window_index.max(1) as u64) & 0xffff;
    WindowId((pid_u64 << 16) | idx_u64)
}

#[cfg(any(target_os = "macos", test))]
pub(crate) fn parse_macos_visible_processes(stdout: &str) -> Vec<(i32, String)> {
    let mut out = Vec::new();
    for line in stdout.lines() {
        let trimmed = line.trim();
        if trimmed.is_empty() {
            continue;
        }
        if let Some((pid_str, name)) = trimmed.split_once('\t') {
            if let Ok(pid) = pid_str.trim().parse::<i32>() {
                let app = name.trim();
                if pid > 0 && !app.is_empty() {
                    out.push((pid, app.to_string()));
                }
            }
        }
    }
    out
}

#[cfg(target_os = "macos")]
fn global_macos_window_registry() -> &'static Mutex<HashMap<WindowId, MacosWindowIdentity>> {
    static REGISTRY: std::sync::OnceLock<Mutex<HashMap<WindowId, MacosWindowIdentity>>> =
        std::sync::OnceLock::new();
    REGISTRY.get_or_init(|| Mutex::new(HashMap::new()))
}

#[cfg(all(target_os = "macos", test))]
pub(crate) fn register_macos_window_identity_for_test(ident: MacosWindowIdentity) -> WindowId {
    let wid = encode_macos_window_id(ident.pid, ident.window_index);
    if let Ok(mut reg) = global_macos_window_registry().lock() {
        reg.insert(wid.clone(), ident);
    }
    wid
}

#[cfg(all(target_os = "macos", test))]
#[derive(Debug, Clone, PartialEq, Eq)]
pub(crate) struct MockMacosLiveWindow {
    pub pid: i32,
    pub app_name: String,
    pub window_index: usize,
    pub window_title: String,
    pub x: i32,
    pub y: i32,
    pub width: u32,
    pub height: u32,
}

#[cfg(all(target_os = "macos", test))]
thread_local! {
    static MOCK_LIVE_MACOS_PROCESSES: std::cell::RefCell<Option<Vec<(i32, String)>>> =
        const { std::cell::RefCell::new(None) };
    static MOCK_LIVE_MACOS_WINDOWS: std::cell::RefCell<Option<Vec<MockMacosLiveWindow>>> =
        const { std::cell::RefCell::new(None) };
    static MOCK_MACOS_LANDED_GEOMETRIES: std::cell::RefCell<std::collections::VecDeque<(i32, i32, u32, u32)>> =
        const { std::cell::RefCell::new(std::collections::VecDeque::new()) };
}

#[cfg(all(target_os = "macos", test))]
pub(crate) fn set_mock_live_macos_processes(procs: Option<Vec<(i32, String)>>) {
    MOCK_LIVE_MACOS_PROCESSES.with(|cell| {
        *cell.borrow_mut() = procs;
    });
}

#[cfg(all(target_os = "macos", test))]
pub(crate) fn set_mock_live_macos_windows(windows: Option<Vec<MockMacosLiveWindow>>) {
    MOCK_LIVE_MACOS_WINDOWS.with(|cell| {
        *cell.borrow_mut() = windows;
    });
}

#[cfg(all(target_os = "macos", test))]
pub(crate) fn set_mock_macos_landed_geometries(geoms: Vec<(i32, i32, u32, u32)>) {
    MOCK_MACOS_LANDED_GEOMETRIES.with(|cell| {
        *cell.borrow_mut() = geoms.into();
    });
}

#[cfg(any(target_os = "macos", test))]
const MACOS_IDENTITY_WINDOW_GUARD_AS: &str = "set matchedProcs to (every application process whose unix id is targetPid and name is targetApp)\nif (count of matchedProcs) is 0 then error \"stale window identity: process not found\"\ntell (item 1 of matchedProcs)\n    set winCount to (count of windows)\n    if targetWinIdx < 1 or targetWinIdx > winCount then error \"stale window identity: window index out of range\"\n    set targetWin to window targetWinIdx\n    set actualTitle to \"\"\n    try\n        set rawName to name of targetWin\n        if rawName is not missing value then set actualTitle to rawName as text\n    end try\n    if actualTitle is not expectedTitle then error \"stale window identity: window title changed\"";

#[cfg(any(target_os = "macos", test))]
pub(crate) fn build_macos_verify_identity_args(ident: &MacosWindowIdentity) -> Vec<String> {
    vec![
        "-e".to_string(),
        "on run argv".to_string(),
        "-e".to_string(),
        "set targetPid to (item 1 of argv) as integer".to_string(),
        "-e".to_string(),
        "set targetApp to item 2 of argv".to_string(),
        "-e".to_string(),
        "set targetWinIdx to (item 3 of argv) as integer".to_string(),
        "-e".to_string(),
        "set expectedTitle to item 4 of argv".to_string(),
        "-e".to_string(),
        format!(
            "tell application \"System Events\"\n{MACOS_IDENTITY_WINDOW_GUARD_AS}\n    set {{posX, posY}} to position of targetWin\n    set {{szW, szH}} to size of targetWin\n    return (posX as text) & \"\\t\" & (posY as text) & \"\\t\" & (szW as text) & \"\\t\" & (szH as text)\nend tell\nend tell"
        ),
        "-e".to_string(),
        "end run".to_string(),
        "--".to_string(),
        ident.pid.to_string(),
        ident.app_name.clone(),
        ident.window_index.max(1).to_string(),
        ident.window_title.clone(),
    ]
}

#[cfg(all(target_os = "macos", not(test)))]
async fn probe_macos_legacy_app_geometry(app_name: &str) -> Result<(i32, i32, u32, u32)> {
    let mut cmd = tokio::process::Command::new("osascript");
    sanitize_command_env_preserve(&mut cmd, SESSION_ENV_VARS);
    let output = cmd
        .args([
            "-e",
            "on run argv",
            "-e",
            "set targetApp to item 1 of argv",
            "-e",
            "tell application \"System Events\" to tell process targetApp\n    set {posX, posY} to position of window 1\n    set {szW, szH} to size of window 1\n    return (posX as text) & \"\\t\" & (posY as text) & \"\\t\" & (szW as text) & \"\\t\" & (szH as text)\nend tell",
            "-e",
            "end run",
            "--",
            app_name,
        ])
        .output()
        .await?;
    if !output.status.success() {
        let stderr = String::from_utf8_lossy(&output.stderr);
        anyhow::bail!(
            "Failed to query macOS window geometry for '{}': {}",
            app_name,
            stderr.trim()
        );
    }
    let text = String::from_utf8_lossy(&output.stdout);
    parse_macos_geometry_tsv(&text).ok_or_else(|| {
        anyhow::anyhow!(
            "Failed to parse macOS window geometry for '{}': '{}'",
            app_name,
            text.trim()
        )
    })
}

#[cfg(all(target_os = "macos", not(test)))]
async fn verify_macos_target_live(
    id: &WindowId,
    target: &MacosResolvedTarget,
) -> Result<(i32, i32, u32, u32)> {
    match target {
        MacosResolvedTarget::Identity(ident) => {
            let mut cmd = tokio::process::Command::new("osascript");
            sanitize_command_env_preserve(&mut cmd, SESSION_ENV_VARS);
            let args = build_macos_verify_identity_args(ident);
            let output = cmd.args(&args).output().await?;
            if !output.status.success() {
                let stderr = String::from_utf8_lossy(&output.stderr);
                if stderr.contains("not allowed") || stderr.contains("assistive") {
                    anyhow::bail!(
                        "Accessibility permissions required. \
                         Please enable System Settings > Privacy & Security > Accessibility for this application."
                    );
                }
                anyhow::bail!(
                    "Refusing stale or mismatched macOS window {:?} (pid={}, app='{}', win_idx={}, title='{}'): {}",
                    id,
                    ident.pid,
                    ident.app_name,
                    ident.window_index,
                    ident.window_title,
                    stderr.trim()
                );
            }
            let text = String::from_utf8_lossy(&output.stdout);
            let geom = parse_macos_geometry_tsv(&text).ok_or_else(|| {
                anyhow::anyhow!(
                    "Failed to parse live macOS window geometry for {:?}: '{}'",
                    id,
                    text.trim()
                )
            })?;
            if let Ok(mut reg) = global_macos_window_registry().lock() {
                if let Some(entry) = reg.get_mut(id) {
                    entry.x = geom.0;
                    entry.y = geom.1;
                    entry.width = geom.2;
                    entry.height = geom.3;
                }
            }
            Ok(geom)
        }
        MacosResolvedTarget::LegacyAppName(app_name) => {
            probe_macos_legacy_app_geometry(app_name).await
        }
    }
}

#[cfg(all(target_os = "macos", test))]
async fn verify_macos_target_live(
    id: &WindowId,
    target: &MacosResolvedTarget,
) -> Result<(i32, i32, u32, u32)> {
    match target {
        MacosResolvedTarget::Identity(ident) => {
            let _ = build_macos_verify_identity_args(ident);
            if let Some(win_res) = MOCK_LIVE_MACOS_WINDOWS.with(|cell| {
                cell.borrow().as_ref().map(|wins| {
                    wins.iter()
                        .find(|w| {
                            w.pid == ident.pid
                                && w.app_name == ident.app_name
                                && w.window_index == ident.window_index
                                && w.window_title == ident.window_title
                        })
                        .map(|w| (w.x, w.y, w.width, w.height))
                })
            }) {
                return win_res.ok_or_else(|| {
                    anyhow::anyhow!(
                        "Refusing stale or mismatched macOS window {:?} (pid={}, app='{}', win_idx={}, title='{}')",
                        id,
                        ident.pid,
                        ident.app_name,
                        ident.window_index,
                        ident.window_title
                    )
                });
            }
            let matched = MOCK_LIVE_MACOS_PROCESSES.with(|cell| {
                cell.borrow().as_ref().map(|procs| {
                    procs
                        .iter()
                        .any(|(pid, name)| *pid == ident.pid && name == &ident.app_name)
                })
            });
            if matched == Some(false) {
                anyhow::bail!(
                    "Refusing stale or mismatched macOS window {:?} (pid={}, app='{}')",
                    id,
                    ident.pid,
                    ident.app_name
                );
            }
            Ok((ident.x, ident.y, ident.width, ident.height))
        }
        MacosResolvedTarget::LegacyAppName(_) => Ok((1920, 800, 800, 600)),
    }
}

#[cfg(all(target_os = "macos", not(test)))]
async fn probe_macos_landed_geometry(
    id: &WindowId,
    target: &MacosResolvedTarget,
    _expected: (i32, i32, u32, u32),
) -> Result<(i32, i32, u32, u32)> {
    verify_macos_target_live(id, target).await
}

#[cfg(all(target_os = "macos", test))]
async fn probe_macos_landed_geometry(
    _id: &WindowId,
    _target: &MacosResolvedTarget,
    expected: (i32, i32, u32, u32),
) -> Result<(i32, i32, u32, u32)> {
    let queued = MOCK_MACOS_LANDED_GEOMETRIES.with(|cell| cell.borrow_mut().pop_front());
    Ok(queued.unwrap_or(expected))
}

#[cfg(any(target_os = "macos", test))]
pub(crate) fn build_macos_focus_identity_args(ident: &MacosWindowIdentity) -> Vec<String> {
    vec![
        "-e".to_string(),
        "on run argv".to_string(),
        "-e".to_string(),
        "set targetPid to (item 1 of argv) as integer".to_string(),
        "-e".to_string(),
        "set targetApp to item 2 of argv".to_string(),
        "-e".to_string(),
        "set targetWinIdx to (item 3 of argv) as integer".to_string(),
        "-e".to_string(),
        "set expectedTitle to item 4 of argv".to_string(),
        "-e".to_string(),
        format!(
            "tell application \"System Events\"\n{MACOS_IDENTITY_WINDOW_GUARD_AS}\n    set frontmost to true\n    try\n        perform action \"AXRaise\" of targetWin\n    end try\nend tell\nend tell"
        ),
        "-e".to_string(),
        "end run".to_string(),
        "--".to_string(),
        ident.pid.to_string(),
        ident.app_name.clone(),
        ident.window_index.max(1).to_string(),
        ident.window_title.clone(),
    ]
}

#[cfg(any(target_os = "macos", test))]
pub(crate) fn build_macos_move_identity_args(
    ident: &MacosWindowIdentity,
    x: i32,
    y: i32,
) -> Vec<String> {
    vec![
        "-e".to_string(),
        "on run argv".to_string(),
        "-e".to_string(),
        "set targetPid to (item 1 of argv) as integer".to_string(),
        "-e".to_string(),
        "set targetApp to item 2 of argv".to_string(),
        "-e".to_string(),
        "set targetWinIdx to (item 3 of argv) as integer".to_string(),
        "-e".to_string(),
        "set expectedTitle to item 4 of argv".to_string(),
        "-e".to_string(),
        "set posX to (item 5 of argv) as integer".to_string(),
        "-e".to_string(),
        "set posY to (item 6 of argv) as integer".to_string(),
        "-e".to_string(),
        format!(
            "tell application \"System Events\"\n{MACOS_IDENTITY_WINDOW_GUARD_AS}\n    set position of targetWin to {{posX, posY}}\nend tell\nend tell"
        ),
        "-e".to_string(),
        "end run".to_string(),
        "--".to_string(),
        ident.pid.to_string(),
        ident.app_name.clone(),
        ident.window_index.max(1).to_string(),
        ident.window_title.clone(),
        x.to_string(),
        y.to_string(),
    ]
}

#[cfg(any(target_os = "macos", test))]
pub(crate) fn build_macos_resize_identity_args(
    ident: &MacosWindowIdentity,
    width: u32,
    height: u32,
) -> Vec<String> {
    vec![
        "-e".to_string(),
        "on run argv".to_string(),
        "-e".to_string(),
        "set targetPid to (item 1 of argv) as integer".to_string(),
        "-e".to_string(),
        "set targetApp to item 2 of argv".to_string(),
        "-e".to_string(),
        "set targetWinIdx to (item 3 of argv) as integer".to_string(),
        "-e".to_string(),
        "set expectedTitle to item 4 of argv".to_string(),
        "-e".to_string(),
        "set winW to (item 5 of argv) as integer".to_string(),
        "-e".to_string(),
        "set winH to (item 6 of argv) as integer".to_string(),
        "-e".to_string(),
        format!(
            "tell application \"System Events\"\n{MACOS_IDENTITY_WINDOW_GUARD_AS}\n    set size of targetWin to {{winW, winH}}\nend tell\nend tell"
        ),
        "-e".to_string(),
        "end run".to_string(),
        "--".to_string(),
        ident.pid.to_string(),
        ident.app_name.clone(),
        ident.window_index.max(1).to_string(),
        ident.window_title.clone(),
        width.to_string(),
        height.to_string(),
    ]
}

#[cfg(any(target_os = "macos", test))]
pub(crate) fn build_macos_minimize_identity_args(ident: &MacosWindowIdentity) -> Vec<String> {
    vec![
        "-e".to_string(),
        "on run argv".to_string(),
        "-e".to_string(),
        "set targetPid to (item 1 of argv) as integer".to_string(),
        "-e".to_string(),
        "set targetApp to item 2 of argv".to_string(),
        "-e".to_string(),
        "set targetWinIdx to (item 3 of argv) as integer".to_string(),
        "-e".to_string(),
        "set expectedTitle to item 4 of argv".to_string(),
        "-e".to_string(),
        format!(
            "tell application \"System Events\"\n{MACOS_IDENTITY_WINDOW_GUARD_AS}\n    try\n        set value of attribute \"AXMinimized\" of targetWin to true\n    on error\n        click (first button of targetWin whose subrole is \"AXMinimizeButton\")\n    end try\nend tell\nend tell"
        ),
        "-e".to_string(),
        "end run".to_string(),
        "--".to_string(),
        ident.pid.to_string(),
        ident.app_name.clone(),
        ident.window_index.max(1).to_string(),
        ident.window_title.clone(),
    ]
}

#[cfg(any(target_os = "macos", test))]
pub(crate) fn build_macos_close_identity_args(ident: &MacosWindowIdentity) -> Vec<String> {
    vec![
        "-e".to_string(),
        "on run argv".to_string(),
        "-e".to_string(),
        "set targetPid to (item 1 of argv) as integer".to_string(),
        "-e".to_string(),
        "set targetApp to item 2 of argv".to_string(),
        "-e".to_string(),
        "set targetWinIdx to (item 3 of argv) as integer".to_string(),
        "-e".to_string(),
        "set expectedTitle to item 4 of argv".to_string(),
        "-e".to_string(),
        format!(
            "tell application \"System Events\"\n{MACOS_IDENTITY_WINDOW_GUARD_AS}\n    click (first button of targetWin whose subrole is \"AXCloseButton\")\nend tell\nend tell"
        ),
        "-e".to_string(),
        "end run".to_string(),
        "--".to_string(),
        ident.pid.to_string(),
        ident.app_name.clone(),
        ident.window_index.max(1).to_string(),
        ident.window_title.clone(),
    ]
}

impl Default for WindowManager {
    fn default() -> Self {
        Self::new()
    }
}

// ==========================================================================
// Testable Linux X11 / GNOME Mutter 200% Policy, Settlement & Rollback Engine
// ==========================================================================

#[cfg(any(target_os = "linux", test))]
#[async_trait::async_trait]
pub(crate) trait LinuxWindowOps: Send + Sync {
    async fn list_windows(&self) -> Result<Vec<WindowInfo>>;
    async fn is_window_maximized(&self, id: u64) -> bool;
    async fn clear_maximized(&self, id: u64);
    async fn restore_maximized(&self, id: u64);
    async fn wmctrl_move_resize(&self, id: u64, e_arg: &str) -> bool;
    async fn xdotool_move(&self, id: u64, x: i32, y: i32) -> Result<()>;
    async fn xdotool_resize(&self, id: u64, width: u32, height: u32) -> Result<()>;
    async fn verify_placement(&self, id: u64) -> Result<Option<(i32, i32, u32, u32)>>;
    async fn focus_raw(&self, id: u64) -> Result<()>;
    async fn minimize_raw(&self, id: u64) -> Result<()>;
    async fn close_raw(&self, id: u64) -> Result<()>;
    async fn sleep_poll(&self);
}

#[cfg(target_os = "linux")]
#[async_trait::async_trait]
impl LinuxWindowOps for WindowManager {
    async fn list_windows(&self) -> Result<Vec<WindowInfo>> {
        self.list_windows_linux().await
    }

    async fn is_window_maximized(&self, id: u64) -> bool {
        self.is_window_maximized_xprop(id).await
    }

    async fn clear_maximized(&self, id: u64) {
        self.clear_wmctrl_maximized_state(&WindowId(id)).await;
    }

    async fn restore_maximized(&self, id: u64) {
        self.add_wmctrl_maximized_state(&WindowId(id)).await;
    }

    async fn wmctrl_move_resize(&self, id: u64, e_arg: &str) -> bool {
        self.wmctrl_move_resize_raw(&WindowId(id), e_arg).await
    }

    async fn xdotool_move(&self, id: u64, x: i32, y: i32) -> Result<()> {
        self.xdotool_move_raw(&WindowId(id), x, y).await
    }

    async fn xdotool_resize(&self, id: u64, width: u32, height: u32) -> Result<()> {
        self.xdotool_resize_raw(&WindowId(id), width, height).await
    }

    async fn verify_placement(&self, id: u64) -> Result<Option<(i32, i32, u32, u32)>> {
        self.verify_wmctrl_placement(&WindowId(id)).await
    }

    async fn focus_raw(&self, id: u64) -> Result<()> {
        self.focus_window_raw_linux(&WindowId(id)).await
    }

    async fn minimize_raw(&self, id: u64) -> Result<()> {
        self.minimize_window_raw_linux(&WindowId(id)).await
    }

    async fn close_raw(&self, id: u64) -> Result<()> {
        self.close_window_raw_linux(&WindowId(id)).await
    }

    async fn sleep_poll(&self) {
        tokio::time::sleep(std::time::Duration::from_millis(25)).await;
    }
}

#[cfg(any(target_os = "linux", test))]
pub(crate) async fn linux_enforce_ownership_with_ops(
    policy: Option<&WindowPolicy>,
    ops: &dyn LinuxWindowOps,
    id: &WindowId,
    action: &str,
) -> Result<Option<WindowInfo>> {
    let Some(prefix) = policy.and_then(|p| p.owned_title_prefix.as_deref()) else {
        return Ok(None);
    };
    let windows = ops.list_windows().await?;
    let Some(target) = windows.into_iter().find(|w| w.id == *id) else {
        anyhow::bail!(
            "Refusing to {action} window 0x{:x}: not in the current window list \
             (computer.window_policy: only windows titled '{prefix}*' may be changed)",
            id.0
        );
    };
    if !window_title_owned(Some(prefix), &target.title) {
        anyhow::bail!(
            "Refusing to {action} window 0x{:x} ('{}'): title does not start with \
             '{prefix}' (computer.window_policy.owned_title_prefix)",
            id.0,
            target.title
        );
    }
    Ok(Some(target))
}

#[cfg(any(target_os = "linux", test))]
async fn linux_current_window_info_with_ops(
    ops: &dyn LinuxWindowOps,
    id: &WindowId,
    known: Option<WindowInfo>,
    action: &str,
) -> Result<WindowInfo> {
    if let Some(info) = known {
        return Ok(info);
    }
    let windows = ops.list_windows().await?;
    windows.into_iter().find(|w| w.id == *id).ok_or_else(|| {
        anyhow::anyhow!(
            "Refusing to {action} window 0x{:x}: not in the current window list, so the \
             computer.window_policy.visible_region check cannot be applied",
            id.0
        )
    })
}

#[cfg(any(target_os = "linux", test))]
pub(crate) fn placement_matches_expectations(
    geom: (i32, i32, u32, u32),
    expected_pos: Option<(i32, i32)>,
    expected_size: Option<(u32, u32)>,
    region: Option<VisibleRegion>,
) -> bool {
    let (lx, ly, lw, lh) = geom;
    let inside = region.is_none_or(|r| placement_inside_region(&r, lx, ly, lw, lh));
    let pos_ok = expected_pos.is_none_or(|(tx, ty)| lx.abs_diff(tx) <= 64 && ly.abs_diff(ty) <= 64);
    let size_ok =
        expected_size.is_none_or(|(tw, th)| lw.abs_diff(tw) <= 64 && lh.abs_diff(th) <= 64);
    inside && pos_ok && size_ok
}

/// Resolve Linux window listing outcomes without turning failed display servers
/// or failed `wmctrl`/`xdotool` invocations into fake empty window lists.
#[cfg(any(target_os = "linux", test))]
pub(crate) fn resolve_linux_window_listing(
    display_server: DisplayServer,
    wmctrl_res: Option<Result<Vec<WindowInfo>>>,
    xdotool_res: Option<Result<Vec<WindowInfo>>>,
) -> Result<Vec<WindowInfo>> {
    match display_server {
        DisplayServer::X11 => match (wmctrl_res, xdotool_res) {
            (Some(Ok(windows)), _) => Ok(windows),
            (_, Some(Ok(windows))) => Ok(windows),
            (Some(Err(w_err)), Some(Err(x_err))) => anyhow::bail!(
                "Failed to list X11 windows: wmctrl ({w_err}) and xdotool ({x_err}) both failed"
            ),
            (Some(Err(w_err)), None) => {
                anyhow::bail!("Failed to list X11 windows via wmctrl: {w_err}")
            }
            _ => anyhow::bail!("Failed to list X11 windows: no window-listing backend succeeded"),
        },
        DisplayServer::Wayland => match wmctrl_res {
            Some(Ok(windows)) => Ok(windows),
            Some(Err(w_err)) => {
                anyhow::bail!("Failed to list Wayland windows via wmctrl (XWayland): {w_err}")
            }
            None => anyhow::bail!("Failed to list Wayland windows: no backend available"),
        },
        DisplayServer::Unknown => anyhow::bail!(
            "Cannot list windows on Linux: unknown display server (neither DISPLAY nor WAYLAND_DISPLAY is active)"
        ),
    }
}

/// Poll `wmctrl -l -G -p` briefly so async X11/Mutter `ConfigureNotify`
/// geometry updates settle before post-move/resize verification evaluates bounds.
/// Never treats unchanged geometry as settled unless it satisfies `region` AND
/// is within acceptance tolerance of a requested `(x, y)` or `(width, height)`.
#[cfg(any(target_os = "linux", test))]
pub(crate) async fn linux_verify_placement_settled_with_ops(
    ops: &dyn LinuxWindowOps,
    id: &WindowId,
    expected_pos: Option<(i32, i32)>,
    expected_size: Option<(u32, u32)>,
    region: Option<VisibleRegion>,
) -> Result<Option<(i32, i32, u32, u32)>> {
    let mut prev: Option<(i32, i32, u32, u32)> = None;
    for poll_idx in 0..6 {
        if poll_idx > 0 {
            ops.sleep_poll().await;
        }
        let current = ops.verify_placement(id.0).await?;
        if let Some(geom) = current {
            if (expected_pos.is_some() || expected_size.is_some())
                && placement_matches_expectations(geom, expected_pos, expected_size, region)
            {
                return Ok(Some(geom));
            }
        }
        prev = current;
    }
    Ok(prev)
}

/// Poll geometry after `clear_maximized` until the reported `(width, height)` differs
/// from `maximized_size` and settles across two consecutive post-change polls (or
/// the poll budget is exhausted). Never treats two identical pre-unmaximize frames
/// as a restored unmaximized window.
#[cfg(any(target_os = "linux", test))]
pub(crate) async fn linux_wait_unmaximized_geometry_with_ops(
    ops: &dyn LinuxWindowOps,
    id: &WindowId,
    maximized_size: (u32, u32),
) -> Result<Option<(i32, i32, u32, u32)>> {
    let mut prev_restored: Option<(i32, i32, u32, u32)> = None;
    let mut last_seen: Option<(i32, i32, u32, u32)> = None;
    for poll_idx in 0..8 {
        if poll_idx > 0 {
            ops.sleep_poll().await;
        }
        let current = ops.verify_placement(id.0).await?;
        if let Some(geom @ (_, _, uw, uh)) = current {
            last_seen = Some(geom);
            if (uw, uh) == maximized_size {
                prev_restored = None;
            } else {
                if prev_restored == Some(geom) {
                    return Ok(Some(geom));
                }
                prev_restored = Some(geom);
            }
        } else {
            prev_restored = None;
        }
    }
    Ok(prev_restored.or(last_seen))
}

#[cfg(any(target_os = "linux", test))]
async fn linux_rollback_window_placement_with_ops(
    ops: &dyn LinuxWindowOps,
    id: &WindowId,
    orig: Option<(i32, i32, u32, u32)>,
    orig_was_maximized: bool,
    scale: u32,
    region: Option<VisibleRegion>,
) {
    let Some((ox, oy, ow, oh)) = orig else {
        return;
    };
    if region.is_some_and(|r| !placement_inside_region(&r, ox, oy, ow, oh)) {
        return;
    }
    ops.clear_maximized(id.0).await;
    let e_arg = rollback_wmctrl_e_arg((ox, oy, ow, oh), scale);
    if !ops.wmctrl_move_resize(id.0, &e_arg).await {
        let _ = ops.xdotool_move(id.0, ox, oy).await;
        let _ = ops.xdotool_resize(id.0, ow, oh).await;
    }
    if orig_was_maximized {
        ops.restore_maximized(id.0).await;
    }
}

#[cfg(any(target_os = "linux", test))]
pub(crate) async fn linux_focus_window_with_ops(
    policy: Option<&WindowPolicy>,
    ops: &dyn LinuxWindowOps,
    id: &WindowId,
) -> Result<()> {
    linux_enforce_ownership_with_ops(policy, ops, id, "focus").await?;
    ops.focus_raw(id.0).await
}

#[cfg(any(target_os = "linux", test))]
pub(crate) async fn linux_minimize_window_with_ops(
    policy: Option<&WindowPolicy>,
    ops: &dyn LinuxWindowOps,
    id: &WindowId,
) -> Result<()> {
    linux_enforce_ownership_with_ops(policy, ops, id, "minimize").await?;
    ops.minimize_raw(id.0).await
}

#[cfg(any(target_os = "linux", test))]
pub(crate) async fn linux_close_window_with_ops(
    policy: Option<&WindowPolicy>,
    ops: &dyn LinuxWindowOps,
    id: &WindowId,
) -> Result<()> {
    linux_enforce_ownership_with_ops(policy, ops, id, "close").await?;
    ops.close_raw(id.0).await
}

#[cfg(any(target_os = "linux", test))]
pub(crate) async fn linux_resize_window_with_ops(
    policy: Option<&WindowPolicy>,
    ops: &dyn LinuxWindowOps,
    id: &WindowId,
    width: u32,
    height: u32,
) -> Result<()> {
    let owned = linux_enforce_ownership_with_ops(policy, ops, id, "resize").await?;
    let region = policy.and_then(|p| p.visible_region);
    let scale = policy.map(|p| p.request_scale).unwrap_or(1);
    let orig_was_maximized = ops.is_window_maximized(id.0).await;

    let orig_geom = if let Some(region) = region {
        let info = linux_current_window_info_with_ops(ops, id, owned, "resize").await?;
        if !placement_inside_region(&region, info.x, info.y, width, height) {
            anyhow::bail!(
                "Refusing to resize window 0x{:x} to {width}x{height} at ({}, {}): it would \
                 extend outside the configured visible region (x {}-{}, y {}-{}) \
                 (computer.window_policy.visible_region)",
                id.0,
                info.x,
                info.y,
                region.x_min,
                region.x_max,
                region.y_min,
                region.y_max
            );
        }
        Some((info.x, info.y, info.width, info.height))
    } else {
        linux_current_window_info_with_ops(ops, id, owned, "resize")
            .await
            .ok()
            .map(|info| (info.x, info.y, info.width, info.height))
    };

    ops.clear_maximized(id.0).await;
    let e_arg = format!("0,-1,-1,{width},{height}");
    if !ops.wmctrl_move_resize(id.0, &e_arg).await {
        ops.xdotool_resize(id.0, width, height).await?;
    }

    let expected_size = Some((width, height));
    let geometry =
        linux_verify_placement_settled_with_ops(ops, id, None, expected_size, region).await?;
    match geometry {
        Some(geom) if placement_matches_expectations(geom, None, expected_size, region) => {}
        Some((lx, ly, lw, lh)) => {
            linux_rollback_window_placement_with_ops(
                ops,
                id,
                orig_geom,
                orig_was_maximized,
                scale,
                region,
            )
            .await;
            anyhow::bail!(
                "window 0x{:x} is at device ({lx}, {ly}) {lw}x{lh} after requesting resize \
                 to {width}x{height} — did not reach requested size or visible region \
                 (computer.window_policy)",
                id.0
            );
        }
        None => anyhow::bail!(
            "window 0x{:x} not found in `wmctrl -lG` after the resize — cannot verify \
             it (computer.window_policy.verify_after_move)",
            id.0
        ),
    }
    Ok(())
}

#[cfg(any(target_os = "linux", test))]
#[allow(clippy::too_many_arguments)]
async fn linux_move_window_xdotool_with_ops(
    policy: Option<&WindowPolicy>,
    ops: &dyn LinuxWindowOps,
    id: &WindowId,
    x: i32,
    y: i32,
    orig_geom: Option<(i32, i32, u32, u32)>,
    orig_was_maximized: bool,
    scale: u32,
) -> Result<()> {
    ops.xdotool_move(id.0, x, y).await?;
    let region = policy.and_then(|p| p.visible_region);
    let expected_pos = Some((x, y));
    let geometry =
        linux_verify_placement_settled_with_ops(ops, id, expected_pos, None, region).await?;
    match geometry {
        Some(geom @ (lx, ly, _, _))
            if placement_matches_expectations(geom, expected_pos, None, region) =>
        {
            debug!("Moved window {} to {}, {} via xdotool", id.0, lx, ly);
            Ok(())
        }
        Some((lx, ly, lw, lh)) => {
            linux_rollback_window_placement_with_ops(
                ops,
                id,
                orig_geom,
                orig_was_maximized,
                scale,
                region,
            )
            .await;
            anyhow::bail!(
                "window 0x{:x} landed at device ({lx}, {ly}) {lw}x{lh} instead of ({x}, {y}) — \
                 outside tolerance or visible region (computer.window_policy); restored prior \
                 position rather than leave it misplaced",
                id.0
            )
        }
        None => anyhow::bail!(
            "window 0x{:x} not found in `wmctrl -lG` after the xdotool move — cannot \
             verify the placement (computer.window_policy.verify_after_move)",
            id.0
        ),
    }
}

#[cfg(any(target_os = "linux", test))]
pub(crate) async fn linux_move_window_with_ops(
    policy: Option<&WindowPolicy>,
    ops: &dyn LinuxWindowOps,
    id: &WindowId,
    x: i32,
    y: i32,
) -> Result<()> {
    let owned = linux_enforce_ownership_with_ops(policy, ops, id, "move").await?;
    let region = policy.and_then(|p| p.visible_region);
    let allow_auto_correct = policy.map(|p| p.verify_after_move).unwrap_or(true);
    let scale = policy.map(|p| p.request_scale).unwrap_or(1);
    let orig_was_maximized = ops.is_window_maximized(id.0).await;

    let mut unmaximized_early = false;
    let (orig_geom, known_w, known_h) = if let Some(region) = region {
        let mut info = linux_current_window_info_with_ops(ops, id, owned, "move").await?;
        let saved_orig = (info.x, info.y, info.width, info.height);
        let origin_in_bounds =
            x >= region.x_min && x < region.x_max && y >= region.y_min && y < region.y_max;
        if origin_in_bounds
            && !placement_inside_region(&region, x, y, info.width, info.height)
            && orig_was_maximized
        {
            // A maximized GNOME window reports full-screen width/height (e.g. 7680x2160),
            // which would fail pre-flight at any `x > 0` until unmaximized. Clear maximized
            // state first so we check against its restored unmaximized dimensions.
            ops.clear_maximized(id.0).await;
            unmaximized_early = true;
            if let Ok(Some((ux, uy, uw, uh))) =
                linux_wait_unmaximized_geometry_with_ops(ops, id, (saved_orig.2, saved_orig.3))
                    .await
            {
                info.x = ux;
                info.y = uy;
                info.width = uw;
                info.height = uh;
            }
        }
        if !placement_inside_region(&region, x, y, info.width, info.height) {
            if unmaximized_early && orig_was_maximized {
                ops.restore_maximized(id.0).await;
            }
            anyhow::bail!(
                "Refusing to move window 0x{:x} ({}x{}) to ({x}, {y}): outside the \
                 configured visible region (x {}-{}, y {}-{}) \
                 (computer.window_policy.visible_region)",
                id.0,
                info.width,
                info.height,
                region.x_min,
                region.x_max,
                region.y_min,
                region.y_max
            );
        }
        (Some(saved_orig), info.width, info.height)
    } else {
        let orig = linux_current_window_info_with_ops(ops, id, owned, "move")
            .await
            .ok()
            .map(|info| (info.x, info.y, info.width, info.height));
        let (w, h) = orig.map(|(_, _, w, h)| (w, h)).unwrap_or((0, 0));
        (orig, w, h)
    };

    if !unmaximized_early {
        ops.clear_maximized(id.0).await;
    }

    let mut attempt: u32 = 0;
    let mut target_x = x;
    let mut target_y = y;
    loop {
        attempt += 1;
        let (req_x, req_y) = wmctrl_request_position(target_x, target_y, scale);
        let e_arg = format!("0,{req_x},{req_y},-1,-1");
        if !ops.wmctrl_move_resize(id.0, &e_arg).await {
            warn!("Failed to move window {} via wmctrl", id.0);
            return linux_move_window_xdotool_with_ops(
                policy,
                ops,
                id,
                x,
                y,
                orig_geom,
                orig_was_maximized,
                scale,
            )
            .await;
        }

        let expected_pos = Some((target_x, target_y));
        match linux_verify_placement_settled_with_ops(ops, id, expected_pos, None, region).await {
            Ok(Some(geom @ (lx, ly, _, _)))
                if placement_matches_expectations(geom, expected_pos, None, region) =>
            {
                debug!("Moved window {} to {}, {}", id.0, lx, ly);
                return Ok(());
            }
            Ok(geometry) => {
                let Some(region) = region.filter(|_| allow_auto_correct && attempt < 2) else {
                    linux_rollback_window_placement_with_ops(
                        ops,
                        id,
                        orig_geom,
                        orig_was_maximized,
                        scale,
                        region,
                    )
                    .await;
                    let where_at = geometry
                        .map(|(gx, gy, gw, gh)| format!("landed at device ({gx}, {gy}) {gw}x{gh}"))
                        .unwrap_or_else(|| "no geometry in wmctrl -lG".to_string());
                    anyhow::bail!(
                        "window 0x{:x} could not be verified inside the configured visible \
                         region — {where_at}; restored prior position rather than leave it \
                         misplaced (computer.window_policy)",
                        id.0
                    );
                };
                let (gw, gh) = geometry
                    .map(|(_, _, gw, gh)| (gw, gh))
                    .unwrap_or((known_w, known_h));
                let (clamped_x, clamped_y) = clamp_to_region(&region, target_x, target_y, gw, gh);
                warn!(
                    "window 0x{:x} landed outside the visible region; correcting to \
                     ({}, {})",
                    id.0, clamped_x, clamped_y
                );
                target_x = clamped_x;
                target_y = clamped_y;
                continue;
            }
            Err(_) => {
                warn!(
                    "wmctrl -lG verification failed after moving window {}",
                    id.0
                );
                return linux_move_window_xdotool_with_ops(
                    policy,
                    ops,
                    id,
                    x,
                    y,
                    orig_geom,
                    orig_was_maximized,
                    scale,
                )
                .await;
            }
        }
    }
}

#[cfg_attr(not(target_os = "windows"), allow(dead_code))]
pub(crate) const WINDOWS_LIST_WINDOWS_SCRIPT: &str = r#"$ErrorActionPreference = 'Stop'
Add-Type @"
using System;
using System.Runtime.InteropServices;
public class SelfwareWin32 {
    [StructLayout(LayoutKind.Sequential)]
    public struct RECT { public int Left; public int Top; public int Right; public int Bottom; }
    [DllImport("user32.dll")] public static extern IntPtr GetForegroundWindow();
    [DllImport("user32.dll")] public static extern bool IsIconic(IntPtr hWnd);
    [DllImport("user32.dll")] public static extern bool GetWindowRect(IntPtr hWnd, out RECT lpRect);
}
"@
$fg = [SelfwareWin32]::GetForegroundWindow()
$items = @()
Get-Process | Where-Object { $_.MainWindowHandle -ne [IntPtr]::Zero -and $_.MainWindowTitle -ne '' } | ForEach-Object {
    $h = $_.MainWindowHandle
    $r = New-Object SelfwareWin32+RECT
    $null = [SelfwareWin32]::GetWindowRect($h, [ref]$r)
    $items += @{
        id = [uint64]$h.ToInt64()
        title = [string]$_.MainWindowTitle
        app_name = [string]$_.ProcessName
        x = [int]$r.Left
        y = [int]$r.Top
        width = [Math]::Max(0, [int]($r.Right - $r.Left))
        height = [Math]::Max(0, [int]($r.Bottom - $r.Top))
        is_focused = [bool]($h -eq $fg)
        is_minimized = [bool]([SelfwareWin32]::IsIconic($h))
    }
}
ConvertTo-Json -InputObject @($items) -Compress"#;

#[cfg_attr(not(any(target_os = "windows", test)), allow(dead_code))]
pub(crate) const WINDOWS_MUTATE_WINDOW_SCRIPT: &str = r#"$ErrorActionPreference = 'Stop'
Add-Type @"
using System;
using System.Runtime.InteropServices;
public class SelfwareWinMut {
    [StructLayout(LayoutKind.Sequential)]
    public struct RECT { public int Left; public int Top; public int Right; public int Bottom; }
    [DllImport("user32.dll")] public static extern bool GetWindowRect(IntPtr hWnd, out RECT lpRect);
    [DllImport("user32.dll")] public static extern bool MoveWindow(IntPtr hWnd, int X, int Y, int nWidth, int nHeight, bool bRepaint);
    [DllImport("user32.dll")] public static extern bool SetForegroundWindow(IntPtr hWnd);
    [DllImport("user32.dll")] public static extern bool ShowWindow(IntPtr hWnd, int nCmdShow);
    [DllImport("user32.dll")] public static extern bool PostMessage(IntPtr hWnd, uint Msg, IntPtr wParam, IntPtr lParam);
}
"@
$hwnd = [IntPtr]::new([int64]$env:SELFWARE_WIN_HWND)
$act = [string]$env:SELFWARE_WIN_ACTION
$r = New-Object SelfwareWinMut+RECT
if (-not [SelfwareWinMut]::GetWindowRect($hwnd, [ref]$r)) { throw "Window handle not found" }
$curW = [Math]::Max(1, $r.Right - $r.Left)
$curH = [Math]::Max(1, $r.Bottom - $r.Top)
switch ($act) {
    'focus'    { $null = [SelfwareWinMut]::ShowWindow($hwnd, 9); $null = [SelfwareWinMut]::SetForegroundWindow($hwnd) }
    'move'     { $null = [SelfwareWinMut]::MoveWindow($hwnd, [int]$env:SELFWARE_WIN_X, [int]$env:SELFWARE_WIN_Y, $curW, $curH, $true) }
    'resize'   { $null = [SelfwareWinMut]::MoveWindow($hwnd, $r.Left, $r.Top, [int]$env:SELFWARE_WIN_W, [int]$env:SELFWARE_WIN_H, $true) }
    'minimize' { $null = [SelfwareWinMut]::ShowWindow($hwnd, 6) }
    'close'    { $null = [SelfwareWinMut]::PostMessage($hwnd, 0x0010, [IntPtr]::Zero, [IntPtr]::Zero) }
    default    { throw "Unknown window action: $act" }
}"#;

#[cfg_attr(not(any(target_os = "windows", test)), allow(dead_code))]
pub(crate) fn parse_windows_window_list_json(raw: &str) -> Result<Vec<WindowInfo>> {
    let trimmed = raw.trim();
    if trimmed.is_empty() || trimmed == "null" {
        return Ok(Vec::new());
    }
    let val: serde_json::Value = serde_json::from_str(trimmed)
        .map_err(|e| anyhow::anyhow!("Failed to parse Windows window list JSON: {e}"))?;
    match val {
        serde_json::Value::Array(_) => Ok(serde_json::from_value(val)?),
        serde_json::Value::Object(_) => Ok(vec![serde_json::from_value(val)?]),
        _ => anyhow::bail!("Unexpected Windows window list JSON shape"),
    }
}

#[cfg_attr(not(any(target_os = "windows", test)), allow(dead_code))]
pub(crate) fn build_windows_window_action_spec(
    id: &WindowId,
    action: &str,
    pos: Option<(i32, i32)>,
    size: Option<(u32, u32)>,
) -> (&'static str, Vec<String>, Vec<(&'static str, String)>) {
    let mut envs = vec![
        ("SELFWARE_WIN_HWND", id.0.to_string()),
        ("SELFWARE_WIN_ACTION", action.to_string()),
    ];
    if let Some((x, y)) = pos {
        envs.push(("SELFWARE_WIN_X", x.to_string()));
        envs.push(("SELFWARE_WIN_Y", y.to_string()));
    }
    if let Some((w, h)) = size {
        envs.push(("SELFWARE_WIN_W", w.to_string()));
        envs.push(("SELFWARE_WIN_H", h.to_string()));
    }
    (
        "powershell.exe",
        vec![
            "-NoProfile".to_string(),
            "-NonInteractive".to_string(),
            "-Command".to_string(),
            WINDOWS_MUTATE_WINDOW_SCRIPT.to_string(),
        ],
        envs,
    )
}

#[cfg(all(target_os = "windows", not(test)))]
async fn run_windows_window_action(
    id: &WindowId,
    action: &str,
    pos: Option<(i32, i32)>,
    size: Option<(u32, u32)>,
) -> Result<()> {
    let (prog, args, envs) = build_windows_window_action_spec(id, action, pos, size);
    let mut cmd = tokio::process::Command::new(prog);
    sanitize_command_env_preserve(&mut cmd, SESSION_ENV_VARS);
    let output = cmd.args(args).envs(envs).output().await?;
    if !output.status.success() {
        let stderr = String::from_utf8_lossy(&output.stderr);
        anyhow::bail!("Windows window {action} failed: {}", stderr.trim());
    }
    Ok(())
}

#[cfg(all(target_os = "windows", test))]
async fn run_windows_window_action(
    id: &WindowId,
    action: &str,
    pos: Option<(i32, i32)>,
    size: Option<(u32, u32)>,
) -> Result<()> {
    let _ = build_windows_window_action_spec(id, action, pos, size);
    Ok(())
}

#[cfg(target_os = "windows")]
impl WindowManager {
    async fn list_windows_windows(&self) -> Result<Vec<WindowInfo>> {
        let mut cmd = tokio::process::Command::new("powershell.exe");
        sanitize_command_env_preserve(&mut cmd, SESSION_ENV_VARS);
        let output = cmd
            .args([
                "-NoProfile",
                "-NonInteractive",
                "-Command",
                WINDOWS_LIST_WINDOWS_SCRIPT,
            ])
            .output()
            .await
            .map_err(|e| anyhow::anyhow!("powershell.exe not available: {e}"))?;
        if !output.status.success() {
            let stderr = String::from_utf8_lossy(&output.stderr);
            anyhow::bail!("PowerShell window listing failed: {}", stderr.trim());
        }
        parse_windows_window_list_json(&String::from_utf8_lossy(&output.stdout))
    }

    async fn enforce_windows_policy(
        &self,
        id: &WindowId,
        action: &str,
    ) -> Result<Option<WindowInfo>> {
        let Some(ref policy) = self.policy else {
            return Ok(None);
        };
        if policy.owned_title_prefix.is_none() && policy.visible_region.is_none() {
            return Ok(None);
        }
        let windows = self.list_windows_windows().await?;
        let Some(target) = windows.into_iter().find(|w| w.id == *id) else {
            anyhow::bail!(
                "Refusing to {action} window {:?}: not in the current Windows window list",
                id
            );
        };
        if let Some(ref prefix) = policy.owned_title_prefix {
            if !window_title_owned(Some(prefix), &target.title) {
                anyhow::bail!(
                    "Refusing to {action} window {:?} ('{}'): title does not start with '{prefix}'",
                    id,
                    target.title
                );
            }
        }
        Ok(Some(target))
    }

    async fn focus_window_windows(&self, id: &WindowId) -> Result<()> {
        self.enforce_windows_policy(id, "focus").await?;
        run_windows_window_action(id, "focus", None, None).await
    }

    async fn move_window_windows(&self, id: &WindowId, x: i32, y: i32) -> Result<()> {
        let info = self.enforce_windows_policy(id, "move").await?;
        if let Some(region) = self.policy.as_ref().and_then(|p| p.visible_region) {
            let (w, h) = info
                .map(|i| (i.width.max(1), i.height.max(1)))
                .unwrap_or((1, 1));
            if !placement_inside_region(&region, x, y, w, h) {
                anyhow::bail!(
                    "Refusing to move window {:?} to ({x}, {y}): outside visible_region",
                    id
                );
            }
        }
        run_windows_window_action(id, "move", Some((x, y)), None).await
    }

    async fn resize_window_windows(&self, id: &WindowId, width: u32, height: u32) -> Result<()> {
        if width == 0 || height == 0 {
            anyhow::bail!("Window dimensions must be non-zero");
        }
        let info = self.enforce_windows_policy(id, "resize").await?;
        if let Some(region) = self.policy.as_ref().and_then(|p| p.visible_region) {
            let (x, y) = info
                .map(|i| (i.x, i.y))
                .unwrap_or((region.x_min, region.y_min));
            if !placement_inside_region(&region, x, y, width, height) {
                anyhow::bail!(
                    "Refusing to resize window {:?} to {width}x{height}: outside visible_region",
                    id
                );
            }
        }
        run_windows_window_action(id, "resize", None, Some((width, height))).await
    }

    async fn minimize_window_windows(&self, id: &WindowId) -> Result<()> {
        self.enforce_windows_policy(id, "minimize").await?;
        run_windows_window_action(id, "minimize", None, None).await
    }

    async fn close_window_windows(&self, id: &WindowId) -> Result<()> {
        self.enforce_windows_policy(id, "close").await?;
        run_windows_window_action(id, "close", None, None).await
    }
}

#[cfg(test)]
#[path = "../../tests/unit/computer/window/window_test.rs"]
mod tests;
