//! Screen capture and analysis for desktop automation.
//!
//! Provides full-screen and region-based screen capture with optional
//! VLM (Vision Language Model) analysis.

use anyhow::{bail, Context, Result};
use serde::{Deserialize, Serialize};
use std::path::Path;
use std::process::Command;
use tracing::{info, warn};

/// A captured screen region.
#[derive(Debug, Clone, Serialize, Deserialize)]
pub struct CapturedScreen {
    /// Width in pixels.
    pub width: u32,
    /// Height in pixels.
    pub height: u32,
    /// PNG image data (base64-encoded).
    pub base64_png: String,
    /// Optional analysis result from VLM.
    #[serde(skip_serializing_if = "Option::is_none")]
    pub analysis: Option<String>,
}

/// Screen region for partial captures.
#[derive(Debug, Clone, Copy, Serialize, Deserialize)]
pub struct ScreenRegion {
    pub x: i32,
    pub y: i32,
    pub width: u32,
    pub height: u32,
}

impl ScreenRegion {
    pub fn new(x: i32, y: i32, width: u32, height: u32) -> Self {
        Self {
            x,
            y,
            width,
            height,
        }
    }
}

/// Screen capture controller.
pub struct ScreenCapture;

#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub(crate) enum ScreenCaptureBackend {
    #[cfg(feature = "screen-capture")]
    Xcap,
    WindowsWsl,
    OsCli,
}

impl ScreenCaptureBackend {
    pub(crate) fn doctor_name(self) -> &'static str {
        match self {
            #[cfg(feature = "screen-capture")]
            Self::Xcap => "xcap",
            Self::WindowsWsl => "windows_wsl",
            Self::OsCli => "os_cli",
        }
    }

    pub(crate) fn doctor_message(self) -> &'static str {
        match self {
            #[cfg(feature = "screen-capture")]
            Self::Xcap => "Screen capture available",
            Self::WindowsWsl => "Screen capture available via Windows fallback (WSL)",
            Self::OsCli => "Screen capture available via native OS CLI",
        }
    }
}

#[derive(Debug, Deserialize)]
struct WindowsCapturePayload {
    width: u32,
    height: u32,
    base64_png: String,
}

impl ScreenCapture {
    /// Capture the full primary screen.
    pub async fn capture_full() -> Result<CapturedScreen> {
        info!("Capturing full screen");

        #[cfg(feature = "screen-capture")]
        {
            match Self::capture_full_xcap() {
                Ok(captured) => Ok(captured),
                Err(xcap_error) if Self::can_use_wsl_windows_capture() => {
                    warn!(
                        error = %xcap_error,
                        "xcap screen capture failed in WSL; falling back to Windows capture"
                    );
                    Self::capture_full_windows_wsl().map_err(|fallback_error| {
                        anyhow::anyhow!(
                            "Screen capture failed via xcap ({}) and WSL fallback ({})",
                            xcap_error,
                            fallback_error
                        )
                    })
                }
                Err(xcap_error) => Self::capture_full_os_cli().map_err(|cli_err| {
                    anyhow::anyhow!(
                        "Screen capture failed via xcap ({}) and OS CLI fallback ({})",
                        xcap_error,
                        cli_err
                    )
                }),
            }
        }

        #[cfg(not(feature = "screen-capture"))]
        {
            if Self::can_use_wsl_windows_capture() {
                Self::capture_full_windows_wsl()
            } else {
                Self::capture_full_os_cli()
            }
        }
    }

    fn capture_full_os_cli() -> Result<CapturedScreen> {
        let img = crate::tools::screen_capture::run_blocking(
            crate::tools::screen_capture::capture_screen_cli_fallback,
        )?;
        let width = img.width();
        let height = img.height();
        let mut buf = std::io::Cursor::new(Vec::new());
        image::DynamicImage::ImageRgba8(img)
            .write_to(&mut buf, image::ImageFormat::Png)
            .map_err(|e| anyhow::anyhow!("PNG encoding failed: {}", e))?;
        Self::finalize_encoded_capture(width, height, &buf.into_inner())
    }

    #[cfg(feature = "screen-capture")]
    fn capture_full_xcap() -> Result<CapturedScreen> {
        // Use xcap for cross-platform screen capture
        let monitors = xcap::Monitor::all()
            .map_err(|e| anyhow::anyhow!("Failed to enumerate monitors: {}", e))?;

        let monitor = monitors
            .into_iter()
            .find(|m| m.is_primary())
            .or_else(|| xcap::Monitor::all().ok().and_then(|m| m.into_iter().next()))
            .ok_or_else(|| anyhow::anyhow!("No monitors found"))?;

        let image = monitor
            .capture_image()
            .map_err(|e| anyhow::anyhow!("Screen capture failed: {}", e))?;

        let width = image.width();
        let height = image.height();

        // Encode to PNG via a temp file (xcap images support save())
        let tmp = tempfile::NamedTempFile::new()?;
        let tmp_path = tmp.path().to_path_buf();
        image
            .save(&tmp_path)
            .map_err(|e| anyhow::anyhow!("PNG encoding failed: {}", e))?;

        // Use run_blocking so current-thread Tokio runtimes do not panic on block_in_place
        Self::read_and_finalize_temp_capture(width, height, &tmp_path)
    }

    #[cfg_attr(not(feature = "screen-capture"), allow(dead_code))]
    fn read_and_finalize_temp_capture(
        width: u32,
        height: u32,
        tmp_path: &Path,
    ) -> Result<CapturedScreen> {
        let png_data = crate::tools::screen_capture::run_blocking(|| {
            crate::tools::screen_capture::read_captured_temp_png(tmp_path)
        })?;
        Self::finalize_encoded_capture(width, height, &png_data)
    }

    pub(crate) fn finalize_encoded_capture(
        width: u32,
        height: u32,
        png_data: &[u8],
    ) -> Result<CapturedScreen> {
        Self::validate_capture_dimensions(0, 0, width, height)?;
        if png_data.is_empty() {
            bail!("Screen capture returned an empty image");
        }
        use base64::Engine as _;
        let base64_png = base64::engine::general_purpose::STANDARD.encode(png_data);
        if base64_png.is_empty() {
            bail!("Screen capture returned an empty image");
        }

        Ok(CapturedScreen {
            width,
            height,
            base64_png,
            analysis: None,
        })
    }

    fn capture_full_windows_wsl() -> Result<CapturedScreen> {
        let script = tempfile::Builder::new()
            .prefix("selfware-screen-")
            .suffix(".ps1")
            .tempfile()
            .context("Failed to create temporary PowerShell script")?;
        std::fs::write(script.path(), Self::windows_capture_script())
            .context("Failed to write temporary PowerShell script")?;

        let windows_script_path = if cfg!(target_os = "windows") {
            script.path().to_string_lossy().to_string()
        } else {
            Self::wsl_to_windows_path(script.path())?
        };
        let mut cmd = Command::new("powershell.exe");
        crate::safety::process_env::sanitize_std_command_env_preserve(
            &mut cmd,
            super::SESSION_ENV_VARS,
        );
        let output = cmd
            .args([
                "-NoProfile",
                "-ExecutionPolicy",
                "Bypass",
                "-File",
                &windows_script_path,
            ])
            .output()
            .context("Failed to run powershell.exe for WSL screen capture")?;

        if !output.status.success() {
            let stderr = String::from_utf8_lossy(&output.stderr).trim().to_string();
            bail!(
                "Windows screen capture command failed: {}",
                if stderr.is_empty() {
                    "powershell.exe exited unsuccessfully"
                } else {
                    &stderr
                }
            );
        }

        Self::parse_windows_capture_payload(&output.stdout)
    }

    fn parse_windows_capture_payload(output: &[u8]) -> Result<CapturedScreen> {
        let stdout = String::from_utf8(output.to_vec())
            .context("Windows screen capture output was not valid UTF-8")?;
        let payload: WindowsCapturePayload = serde_json::from_str(stdout.trim())
            .context("Failed to parse Windows screen capture JSON")?;
        Self::validate_capture_dimensions(0, 0, payload.width, payload.height)?;

        if payload.base64_png.is_empty() {
            bail!("Windows screen capture returned an empty image");
        }

        Ok(CapturedScreen {
            width: payload.width,
            height: payload.height,
            base64_png: payload.base64_png,
            analysis: None,
        })
    }

    fn windows_capture_script() -> &'static str {
        r#"
Add-Type -AssemblyName System.Windows.Forms
Add-Type -AssemblyName System.Drawing
$bounds = [System.Windows.Forms.Screen]::PrimaryScreen.Bounds
$bmp = New-Object System.Drawing.Bitmap $bounds.Width, $bounds.Height
$graphics = [System.Drawing.Graphics]::FromImage($bmp)
$graphics.CopyFromScreen($bounds.Location, [System.Drawing.Point]::Empty, $bounds.Size)
$stream = New-Object System.IO.MemoryStream
$bmp.Save($stream, [System.Drawing.Imaging.ImageFormat]::Png)
$obj = @{
    width = $bounds.Width
    height = $bounds.Height
    base64_png = [Convert]::ToBase64String($stream.ToArray())
}
$obj | ConvertTo-Json -Compress
$graphics.Dispose()
$bmp.Dispose()
$stream.Dispose()
"#
    }

    fn wsl_to_windows_path(path: &Path) -> Result<String> {
        let mut cmd = Command::new("wslpath");
        crate::safety::process_env::sanitize_std_command_env_preserve(
            &mut cmd,
            super::SESSION_ENV_VARS,
        );
        let output = cmd
            .args(["-w"])
            .arg(path)
            .output()
            .context("Failed to run wslpath for PowerShell script conversion")?;

        if !output.status.success() {
            let stderr = String::from_utf8_lossy(&output.stderr).trim().to_string();
            bail!(
                "wslpath failed while preparing PowerShell capture: {}",
                if stderr.is_empty() {
                    "wslpath exited unsuccessfully"
                } else {
                    &stderr
                }
            );
        }

        Ok(String::from_utf8_lossy(&output.stdout).trim().to_string())
    }

    pub(crate) fn available_backend() -> Option<ScreenCaptureBackend> {
        #[cfg(feature = "screen-capture")]
        if Self::xcap_available() {
            return Some(ScreenCaptureBackend::Xcap);
        }
        if Self::can_use_wsl_windows_capture() {
            Some(ScreenCaptureBackend::WindowsWsl)
        } else if Self::os_cli_capture_available() {
            Some(ScreenCaptureBackend::OsCli)
        } else {
            None
        }
    }

    #[cfg(feature = "screen-capture")]
    fn xcap_available() -> bool {
        xcap::Monitor::all()
            .map(|monitors| !monitors.is_empty())
            .unwrap_or(false)
    }

    fn os_cli_capture_available() -> bool {
        #[cfg(target_os = "macos")]
        {
            std::path::Path::new("/usr/sbin/screencapture").is_file()
        }
        #[cfg(target_os = "linux")]
        {
            let has_display = std::env::var_os("WAYLAND_DISPLAY").is_some()
                || std::env::var_os("DISPLAY").is_some();
            has_display
                && ["grim", "gnome-screenshot", "scrot", "import"]
                    .iter()
                    .any(|bin| Self::command_succeeds("which", &[bin]))
        }
        #[cfg(not(any(target_os = "macos", target_os = "linux")))]
        {
            false
        }
    }

    fn can_use_wsl_windows_capture() -> bool {
        (cfg!(target_os = "windows")
            || (Self::is_wsl_environment() && Self::command_succeeds("wslpath", &["-w", "/tmp"])))
            && Self::command_succeeds(
                "powershell.exe",
                &["-NoProfile", "-Command", "Write-Output ok"],
            )
    }

    fn command_succeeds(command: &str, args: &[&str]) -> bool {
        let mut cmd = Command::new(command);
        crate::safety::process_env::sanitize_std_command_env_preserve(
            &mut cmd,
            super::SESSION_ENV_VARS,
        );
        cmd.args(args)
            .output()
            .map(|output| output.status.success())
            .unwrap_or(false)
    }

    fn is_wsl_environment() -> bool {
        super::xdotool::is_wsl_environment()
    }

    #[cfg_attr(not(test), allow(dead_code))]
    fn osrelease_looks_like_wsl(release: &str) -> bool {
        release.to_ascii_lowercase().contains("microsoft")
    }

    /// Capture a specific screen region.
    pub async fn capture_region(region: ScreenRegion) -> Result<CapturedScreen> {
        Self::validate_capture_dimensions(region.x, region.y, region.width, region.height)?;
        if region.x < 0 || region.y < 0 {
            bail!(
                "Screen region coordinates ({}, {}) must be non-negative",
                region.x,
                region.y
            );
        }

        info!(
            "Capturing screen region: ({}, {}) {}x{}",
            region.x, region.y, region.width, region.height
        );

        let full = Self::capture_full().await?;
        Self::crop_captured_screen(&full, region)
    }

    /// Crop a full-screen capture to `region`, validating bounds and re-encoding PNG.
    pub(crate) fn crop_captured_screen(
        full: &CapturedScreen,
        region: ScreenRegion,
    ) -> Result<CapturedScreen> {
        Self::validate_capture_dimensions(region.x, region.y, region.width, region.height)?;
        if region.x < 0 || region.y < 0 {
            bail!(
                "Screen region coordinates ({}, {}) must be non-negative",
                region.x,
                region.y
            );
        }

        use base64::Engine as _;
        let png_bytes = base64::engine::general_purpose::STANDARD
            .decode(&full.base64_png)
            .map_err(|e| anyhow::anyhow!("Failed to decode captured screen base64: {}", e))?;
        let img = image::load_from_memory(&png_bytes)
            .map_err(|e| anyhow::anyhow!("Failed to decode captured screen PNG: {}", e))?;

        let rx = region.x as u32;
        let ry = region.y as u32;
        if rx.saturating_add(region.width) > img.width()
            || ry.saturating_add(region.height) > img.height()
        {
            bail!(
                "Screen region ({}, {}) {}x{} exceeds screen bounds {}x{}",
                region.x,
                region.y,
                region.width,
                region.height,
                img.width(),
                img.height()
            );
        }

        let cropped = img.crop_imm(rx, ry, region.width, region.height);
        let mut buf = std::io::Cursor::new(Vec::new());
        cropped
            .write_to(&mut buf, image::ImageFormat::Png)
            .map_err(|e| anyhow::anyhow!("PNG encoding failed: {}", e))?;
        let mut captured =
            Self::finalize_encoded_capture(cropped.width(), cropped.height(), &buf.into_inner())?;
        captured.analysis = full.analysis.clone();
        Ok(captured)
    }

    /// Validate capture dimensions to prevent unreasonable values.
    fn validate_capture_dimensions(_x: i32, _y: i32, width: u32, height: u32) -> Result<()> {
        if width == 0 || height == 0 {
            bail!("Screen capture dimensions must be non-zero");
        }
        if width > 32768 || height > 32768 {
            bail!(
                "Screen capture dimensions too large: {}x{} (max 32768x32768)",
                width,
                height
            );
        }
        Ok(())
    }
}

#[cfg(test)]
#[path = "../../tests/unit/computer/screen/screen_test.rs"]
mod tests;

#[cfg(test)]
mod s10_screen_validation_tests {
    use super::*;

    #[test]
    fn finalize_encoded_capture_rejects_zero_oversized_and_empty_png() {
        assert!(ScreenCapture::finalize_encoded_capture(0, 1080, b"png")
            .unwrap_err()
            .to_string()
            .contains("non-zero"));
        assert!(ScreenCapture::finalize_encoded_capture(1920, 0, b"png")
            .unwrap_err()
            .to_string()
            .contains("non-zero"));
        assert!(
            ScreenCapture::finalize_encoded_capture(40_000, 1080, b"png")
                .unwrap_err()
                .to_string()
                .contains("too large")
        );
        assert!(ScreenCapture::finalize_encoded_capture(1920, 1080, b"")
            .unwrap_err()
            .to_string()
            .contains("empty image"));
        let ok = ScreenCapture::finalize_encoded_capture(640, 480, b"\x89PNG\r\n\x1a\npayload")
            .expect("valid dimensions and non-empty PNG bytes succeed");
        assert_eq!((ok.width, ok.height), (640, 480));
        assert!(!ok.base64_png.is_empty());
    }

    #[test]
    fn read_and_finalize_temp_capture_refuses_hardlinks_symlinks_and_empty_files() {
        let dir = tempfile::tempdir().unwrap();
        let valid = dir.path().join("cap.png");
        std::fs::write(&valid, b"\x89PNG\r\n\x1a\nsingle-link-payload").unwrap();
        let ok = ScreenCapture::read_and_finalize_temp_capture(320, 240, &valid)
            .expect("single-link temp capture file should succeed");
        assert_eq!((ok.width, ok.height), (320, 240));

        let empty = dir.path().join("empty.png");
        std::fs::write(&empty, b"").unwrap();
        assert!(ScreenCapture::read_and_finalize_temp_capture(320, 240, &empty).is_err());

        let hard = dir.path().join("hard.png");
        std::fs::hard_link(&valid, &hard).unwrap();
        assert!(
            ScreenCapture::read_and_finalize_temp_capture(320, 240, &hard).is_err(),
            "hard-linked temp capture (nlink != 1) must be refused"
        );
        std::fs::remove_file(&hard).unwrap();

        #[cfg(unix)]
        {
            let sym = dir.path().join("sym.png");
            std::os::unix::fs::symlink(&valid, &sym).unwrap();
            assert!(
                ScreenCapture::read_and_finalize_temp_capture(320, 240, &sym).is_err(),
                "symlinked temp capture must be refused"
            );
        }
    }
}
