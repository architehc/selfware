//! Screen capture tool for general-purpose screenshot functionality.
//!
//! Uses the `xcap` crate to capture the screen, specific windows, or regions.
//!
//! Output (shared with `computer_screen`, see `shape_capture_output`): by
//! default the PNG is written to a per-session directory OUTSIDE the
//! workspace and the result is `{path, width, height, bytes}`. A 4–6 MB
//! base64 string is only returned when explicitly requested with
//! `inline: true`, and is capped at `MAX_INLINE_PNG_BYTES` — above that the
//! call fails honestly (with the capture saved to disk) instead of flooding
//! the conversation.

use std::path::{Path, PathBuf};
use std::sync::atomic::{AtomicU64, Ordering};
use std::sync::OnceLock;

use anyhow::{Context, Result};
use async_trait::async_trait;
use serde_json::{json, Value};

use super::Tool;

/// Largest PNG (raw bytes) returned inline as `base64_png`. Base64 inflates
/// by 4/3, so this keeps the encoded image at <= 5,000,000 bytes — the
/// per-image ceiling of the strictest common vision API — while a
/// full-resolution desktop capture (typically 4–6 MB of base64) must be
/// narrowed to a region or read from its saved `path`.
pub(crate) const MAX_INLINE_PNG_BYTES: usize = 3_750_000;

/// Output options shared by `screen_capture` and `computer_screen`.
#[derive(Debug, Clone, Default, PartialEq, Eq)]
pub(crate) struct CaptureOutputOptions {
    /// Return `base64_png` inline (opt-in; capped at [`MAX_INLINE_PNG_BYTES`]).
    pub inline: bool,
    /// Caller-chosen destination (workspace-relative paths are anchored and
    /// safety-validated). When absent the per-session directory is used.
    pub output_path: Option<String>,
}

impl CaptureOutputOptions {
    /// Read `inline` / `output_path` from tool arguments.
    pub(crate) fn from_args(args: &Value) -> Self {
        Self {
            inline: args.get("inline").and_then(Value::as_bool).unwrap_or(false),
            output_path: args
                .get("output_path")
                .and_then(Value::as_str)
                .filter(|s| !s.trim().is_empty())
                .map(str::to_string),
        }
    }
}

/// JSON-schema properties shared by both capture tools, so a model that
/// learned one tool's output arguments can use the other's.
pub(crate) fn shared_output_schema_properties() -> serde_json::Map<String, Value> {
    let mut props = serde_json::Map::new();
    props.insert(
        "region".to_string(),
        json!({
            "type": "object",
            "properties": {
                "x": {"type": "integer", "description": "Left edge X coordinate"},
                "y": {"type": "integer", "description": "Top edge Y coordinate"},
                "width": {"type": "integer", "description": "Width in pixels"},
                "height": {"type": "integer", "description": "Height in pixels"}
            },
            "description": "Screen region to capture (for region mode). Top-level x/y/width/height are also accepted."
        }),
    );
    props.insert(
        "output_path".to_string(),
        json!({
            "type": "string",
            "description": "Optional workspace path to save the PNG to. Default: a per-session directory outside the workspace. The result's `path` says where it went."
        }),
    );
    props.insert(
        "inline".to_string(),
        json!({
            "type": "boolean",
            "description": "Also return the PNG as `base64_png` (attached as an image for vision-capable models). Default false. Fails above ~3.75 MB PNG — capture a smaller region instead."
        }),
    );
    props
}

/// Parse a capture region from either a `region` object or top-level
/// `x`/`y`/`width`/`height` (both tools accept both shapes). `x`/`y` default
/// to 0; `width`/`height` are required.
pub(crate) fn parse_region(args: &Value) -> Result<(i32, i32, u32, u32)> {
    const MAX_COORD: i64 = 100_000;
    const MAX_DIMENSION: u64 = 100_000;

    let source = match args.get("region") {
        Some(region) if region.is_object() => region,
        _ if args.get("width").is_some() || args.get("height").is_some() => args,
        _ => anyhow::bail!(
            "region is required for region capture: pass region {{x, y, width, height}}"
        ),
    };

    let x_val = source.get("x").and_then(Value::as_i64).unwrap_or(0);
    let y_val = source.get("y").and_then(Value::as_i64).unwrap_or(0);
    if x_val.abs() > MAX_COORD || y_val.abs() > MAX_COORD {
        anyhow::bail!("Region coordinates out of range (max {})", MAX_COORD);
    }
    let w_val = source
        .get("width")
        .and_then(Value::as_u64)
        .context("region.width is required")?;
    let h_val = source
        .get("height")
        .and_then(Value::as_u64)
        .context("region.height is required")?;
    if w_val > MAX_DIMENSION || h_val > MAX_DIMENSION {
        anyhow::bail!("Region dimensions out of range (max {})", MAX_DIMENSION);
    }
    if w_val == 0 || h_val == 0 {
        anyhow::bail!("Region width and height must be greater than 0");
    }
    Ok((x_val as i32, y_val as i32, w_val as u32, h_val as u32))
}

/// Per-session screenshot directory, outside any workspace:
/// `<data_local_dir>/selfware/tool_results/screenshots/session-<pid>-<start>`
/// (falls back to the OS temp dir when no data dir exists).
///
/// Unit-test builds root it in the OS temp dir instead, so display-dependent
/// tests never drop real desktop captures into the user's data directory.
pub(crate) fn screenshot_session_dir() -> PathBuf {
    #[cfg(not(test))]
    let base = dirs::data_local_dir();
    #[cfg(test)]
    let base = Some(std::env::temp_dir().join("selfware-unit-tests"));
    screenshot_session_dir_in(base)
}

/// [`screenshot_session_dir`] rooted at `base` (`None` = OS temp dir).
pub(crate) fn screenshot_session_dir_in(base: Option<PathBuf>) -> PathBuf {
    static SESSION: OnceLock<String> = OnceLock::new();
    let session = SESSION.get_or_init(|| {
        let started = std::time::SystemTime::now()
            .duration_since(std::time::UNIX_EPOCH)
            .map(|d| d.as_secs())
            .unwrap_or(0);
        format!("session-{}-{}", std::process::id(), started)
    });
    base.unwrap_or_else(std::env::temp_dir)
        .join("selfware")
        .join("tool_results")
        .join("screenshots")
        .join(session)
}

/// True when `path` is a regular PNG file directly inside this process's
/// [`screenshot_session_dir`], with no parent-dir (`..`) traversal or symlink
/// indirection. Allows `vision_analyze` and `vision_compare` to read default
/// `screen_capture` / `computer_screen` outputs without requiring the user or
/// agent to copy them into the workspace first.
pub(crate) fn is_session_screenshot_path(path: &str) -> bool {
    let candidate = Path::new(path);
    if !candidate.is_absolute() {
        return false;
    }
    if candidate
        .components()
        .any(|c| matches!(c, std::path::Component::ParentDir))
    {
        return false;
    }
    let session_dir = screenshot_session_dir();
    if candidate.parent() != Some(session_dir.as_path()) {
        return false;
    }
    let Some(name) = candidate.file_name().and_then(|n| n.to_str()) else {
        return false;
    };
    if !name.ends_with(".png") {
        return false;
    }
    match std::fs::symlink_metadata(candidate) {
        Ok(meta) => meta.file_type().is_file() && !meta.file_type().is_symlink(),
        Err(_) => false,
    }
}

/// Write `png` to a fresh file in `dir` (created 0700 on Unix; screenshots
/// can contain anything on screen) and return its path.
fn write_to_session_dir(dir: &Path, tool: &str, png: &[u8]) -> Result<PathBuf> {
    static COUNTER: AtomicU64 = AtomicU64::new(0);
    std::fs::create_dir_all(dir)
        .with_context(|| format!("Failed to create screenshot directory {}", dir.display()))?;
    #[cfg(unix)]
    {
        use std::os::unix::fs::PermissionsExt;
        let _ = std::fs::set_permissions(dir, std::fs::Permissions::from_mode(0o700));
    }
    let stamp = chrono::Utc::now().format("%Y%m%dT%H%M%S%3f");
    let n = COUNTER.fetch_add(1, Ordering::Relaxed);
    let path = dir.join(format!("{tool}-{stamp}-{n}.png"));
    crate::session::checkpoint::write_bytes_atomically(&path, png, 0o600)
        .with_context(|| format!("Failed to write screenshot to {}", path.display()))?;
    Ok(path)
}

/// Write to a caller-chosen path after the same safety validation file tools use.
fn write_to_output_path(tool: &str, path: &str, png: &[u8]) -> Result<String> {
    let anchored = crate::tools::workspace_root::anchor(path);
    let safety = crate::tools::file::resolve_safety_config(None);
    crate::tools::file::validate_tool_path(&anchored, &safety)
        .map_err(|e| anyhow::anyhow!("{} output_path validation failed: {}", tool, e))?;

    let target = Path::new(&anchored);
    if let Ok(meta) = std::fs::symlink_metadata(target) {
        if meta.file_type().is_symlink() {
            anyhow::bail!(
                "{} output_path validation failed: refusing to write through symlink '{}'",
                tool,
                anchored
            );
        }
    }
    if let Some(parent) = target.parent().filter(|p| !p.as_os_str().is_empty()) {
        std::fs::create_dir_all(parent).with_context(|| {
            format!(
                "Failed to create parent directory for screenshot {}",
                parent.display()
            )
        })?;
    }

    crate::session::checkpoint::write_bytes_atomically(target, png, 0o644)
        .with_context(|| format!("Failed to write screenshot to {}", anchored))?;
    Ok(anchored)
}

/// Shape a capture into the tool result shared by `screen_capture` and
/// `computer_screen`. Performs blocking file I/O (callers on a multi-thread
/// runtime go through [`run_blocking`]).
///
/// - default: PNG saved to `session_dir`; result `{path, width, height, bytes}`.
/// - `output_path`: PNG saved there instead (safety-validated).
/// - `inline: true`: additionally `base64_png` (which the agent loop attaches
///   as an image); above [`MAX_INLINE_PNG_BYTES`] the call errors, naming
///   where the capture was saved.
fn validate_captured_image_dimensions(width: u32, height: u32) -> Result<()> {
    if width == 0 || height == 0 {
        anyhow::bail!("Screen capture dimensions must be non-zero");
    }
    if width > 32768 || height > 32768 {
        anyhow::bail!(
            "Screen capture dimensions too large: {}x{} (max 32768x32768)",
            width,
            height
        );
    }
    Ok(())
}

pub(crate) fn shape_capture_output(
    tool: &str,
    target: &str,
    png: &[u8],
    width: u32,
    height: u32,
    opts: &CaptureOutputOptions,
    session_dir: &Path,
) -> Result<Value> {
    validate_captured_image_dimensions(width, height)?;
    if png.is_empty() {
        anyhow::bail!("{tool}: screen capture returned an empty PNG image");
    }
    let saved: String = match &opts.output_path {
        Some(path) => write_to_output_path(tool, path, png)?,
        None => write_to_session_dir(session_dir, tool, png)?
            .display()
            .to_string(),
    };

    let mut result = json!({
        "success": true,
        "status": "ok",
        "tool": tool,
        "target": target,
        "width": width,
        "height": height,
        "bytes": png.len(),
        "path": saved,
        "inline": false,
    });

    if opts.inline {
        if png.len() > MAX_INLINE_PNG_BYTES {
            anyhow::bail!(
                "{tool}: inline PNG is {} bytes, above the {} byte inline limit; \
                 not returned inline. The capture was saved to {} ({}x{}). \
                 Capture a smaller region for inline use, or omit `inline`.",
                png.len(),
                MAX_INLINE_PNG_BYTES,
                saved,
                width,
                height
            );
        }
        let base64_png = base64::Engine::encode(&base64::engine::general_purpose::STANDARD, png);
        result["inline"] = json!(true);
        result["base64_png"] = json!(base64_png);
    }
    Ok(result)
}

/// Run blocking I/O without stalling a multi-thread runtime worker; on a
/// current-thread runtime (or none) `block_in_place` would panic, so run inline.
pub(crate) fn run_blocking<T>(f: impl FnOnce() -> T) -> T {
    match tokio::runtime::Handle::try_current().map(|h| h.runtime_flavor()) {
        Ok(tokio::runtime::RuntimeFlavor::MultiThread) => tokio::task::block_in_place(f),
        _ => f(),
    }
}

/// Capture a screenshot of the screen, a window, or a region.
pub struct ScreenCapture;

#[async_trait]
impl Tool for ScreenCapture {
    fn name(&self) -> &str {
        "screen_capture"
    }

    fn description(&self) -> &str {
        "Capture a screenshot of the primary screen, a window (by title), or a region. \
         Saves the PNG to a per-session directory outside the workspace (or `output_path`) \
         and returns {path, width, height, bytes}; set inline=true to also get base64_png \
         (attached as an image for vision models; capped ~3.75 MB, use a region for more). \
         Same arguments and output as `computer_screen`, which spells the mode `action` \
         (full|region) and has a WSL fallback but cannot capture windows."
    }

    fn schema(&self) -> Value {
        let mut props = serde_json::Map::new();
        props.insert(
            "target".to_string(),
            json!({
                "type": "string",
                "enum": ["screen", "window", "region"],
                "description": "What to capture. 'screen' captures the primary monitor ('full' is accepted too), \
                                'window' captures a specific window by title, \
                                'region' captures a screen region. Default: screen, or region when `region` is given"
            }),
        );
        props.insert(
            "window_name".to_string(),
            json!({
                "type": "string",
                "description": "Window title substring to match (required for target=window)"
            }),
        );
        props.extend(shared_output_schema_properties());
        json!({ "type": "object", "properties": props })
    }

    async fn execute(&self, args: Value) -> Result<Value> {
        // Relative paths resolve against the agent's workspace root.
        let args = crate::tools::workspace_root::anchor_json(args, &["output_path"]);
        let default_target = if args.get("region").is_some_and(Value::is_object) {
            "region"
        } else {
            "screen"
        };
        let target = args
            .get("target")
            .and_then(|v| v.as_str())
            .unwrap_or(default_target);
        let opts = CaptureOutputOptions::from_args(&args);

        let (target, image) = match target {
            "screen" | "full" => ("screen", capture_screen()?),
            "window" => {
                let window_name = args
                    .get("window_name")
                    .and_then(|v| v.as_str())
                    .context("window_name is required when target=window")?;
                ("window", capture_window(window_name)?)
            }
            "region" => {
                let (x, y, width, height) = parse_region(&args)?;
                ("region", capture_region(x, y, width, height)?)
            }
            other => anyhow::bail!(
                "Unknown target: '{}'. Use 'screen', 'window', or 'region'.",
                other
            ),
        };

        let (img_width, img_height) = (image.width(), image.height());
        validate_captured_image_dimensions(img_width, img_height)?;

        // Encode to PNG bytes
        let mut png_bytes = Vec::new();
        let mut cursor = std::io::Cursor::new(&mut png_bytes);
        image
            .write_to(&mut cursor, image::ImageFormat::Png)
            .context("Failed to encode screenshot as PNG")?;
        if png_bytes.is_empty() {
            anyhow::bail!("Screen capture produced an empty PNG image");
        }

        let dir = screenshot_session_dir();
        run_blocking(|| {
            shape_capture_output(
                self.name(),
                target,
                &png_bytes,
                img_width,
                img_height,
                &opts,
                &dir,
            )
        })
    }
}

/// Capture the primary monitor, with OS CLI fallbacks if `xcap` fails or is disabled.
fn capture_screen() -> Result<image::RgbaImage> {
    #[cfg(feature = "screen-capture")]
    {
        let xcap_attempt = (|| -> Result<image::RgbaImage> {
            let monitors = xcap::Monitor::all().context("Failed to enumerate monitors")?;
            let monitor = monitors
                .into_iter()
                .find(|m| m.is_primary())
                .or_else(|| xcap::Monitor::all().ok().and_then(|m| m.into_iter().next()))
                .context("No monitors found")?;
            let img = monitor
                .capture_image()
                .context("Failed to capture screen image")?;
            validate_captured_image_dimensions(img.width(), img.height())?;
            Ok(img)
        })();
        match xcap_attempt {
            Ok(img) => Ok(img),
            Err(xcap_err) => capture_screen_cli_fallback().map_err(|fallback_err| {
                anyhow::anyhow!(
                    "Failed to capture screen via xcap ({xcap_err}) and OS CLI fallback ({fallback_err})"
                )
            }),
        }
    }
    #[cfg(not(feature = "screen-capture"))]
    {
        capture_screen_cli_fallback()
    }
}

/// OS CLI fallback when `xcap` is disabled or cannot access the display server directly
/// (e.g. macOS `screencapture`, Linux `grim`/`scrot`/`import`, Windows PowerShell).
pub(crate) fn capture_screen_cli_fallback() -> Result<image::RgbaImage> {
    let tmp = tempfile::Builder::new()
        .prefix("selfware-cap-")
        .suffix(".png")
        .tempfile()
        .context("Failed to create temporary file for CLI screen capture")?;
    let tmp_path = tmp.path().to_path_buf();

    #[cfg(target_os = "macos")]
    {
        let mut cmd = std::process::Command::new("/usr/sbin/screencapture");
        crate::safety::process_env::sanitize_std_command_env_preserve(
            &mut cmd,
            crate::computer::SESSION_ENV_VARS,
        );
        let status = cmd
            .arg("-x")
            .arg(&tmp_path)
            .status()
            .context("Failed to execute /usr/sbin/screencapture")?;
        if !status.success() {
            anyhow::bail!("/usr/sbin/screencapture exited with {}", status);
        }
    }

    #[cfg(target_os = "linux")]
    {
        let path_str = tmp_path.to_string_lossy().to_string();
        let candidates: [(&str, &[&str]); 3] = [
            ("grim", &[&path_str]),
            ("scrot", &["-o", &path_str]),
            ("import", &["-window", "root", &path_str]),
        ];
        let mut captured = false;
        for (bin, args) in candidates {
            let mut cmd = std::process::Command::new(bin);
            crate::safety::process_env::sanitize_std_command_env_preserve(
                &mut cmd,
                crate::computer::SESSION_ENV_VARS,
            );
            if let Ok(status) = cmd.args(args).status() {
                if status.success() && tmp_path.exists() {
                    captured = true;
                    break;
                }
            }
        }
        if !captured {
            anyhow::bail!("No Linux CLI screenshot tool (grim, scrot, import) succeeded");
        }
    }

    #[cfg(target_os = "windows")]
    {
        let escaped = tmp_path.to_string_lossy().replace('\'', "''");
        let ps_script = format!(
            "Add-Type -AssemblyName System.Windows.Forms; \
             Add-Type -AssemblyName System.Drawing; \
             $b = [System.Windows.Forms.Screen]::PrimaryScreen.Bounds; \
             $bmp = New-Object System.Drawing.Bitmap $b.Width, $b.Height; \
             $g = [System.Drawing.Graphics]::FromImage($bmp); \
             $g.CopyFromScreen($b.Location, [System.Drawing.Point]::Empty, $b.Size); \
             $bmp.Save('{escaped}', [System.Drawing.Imaging.ImageFormat]::Png); \
             $g.Dispose(); $bmp.Dispose();"
        );
        let mut cmd = std::process::Command::new("powershell.exe");
        crate::safety::process_env::sanitize_std_command_env_preserve(
            &mut cmd,
            crate::computer::SESSION_ENV_VARS,
        );
        let status = cmd
            .args(["-NoProfile", "-NonInteractive", "-Command", &ps_script])
            .status()
            .context("Failed to execute powershell.exe screen capture")?;
        if !status.success() {
            anyhow::bail!("powershell.exe screen capture exited with {}", status);
        }
    }

    let bytes = read_captured_temp_png(&tmp_path)?;
    decode_captured_png_bytes(&bytes)
}

/// Read a temporary screenshot capture file without following symlinks/reparse
/// points and refusing multiply-linked files (`nlink != 1`) or empty outputs.
pub(crate) fn read_captured_temp_png(path: &Path) -> Result<Vec<u8>> {
    let bytes = crate::tools::file::read_regular_single_link_bytes_capped(
        path,
        crate::tools::file::MAX_READ_SIZE,
    )
    .with_context(|| format!("Failed to read CLI screenshot output: {}", path.display()))?;
    if bytes.is_empty() {
        anyhow::bail!("CLI screenshot output was empty");
    }
    Ok(bytes)
}

fn decode_captured_png_bytes(bytes: &[u8]) -> Result<image::RgbaImage> {
    if bytes.is_empty() {
        anyhow::bail!("CLI screenshot output was empty");
    }
    let decoded = image::load_from_memory(bytes)
        .context("Failed to decode CLI screenshot PNG")?
        .to_rgba8();
    validate_captured_image_dimensions(decoded.width(), decoded.height())?;
    Ok(decoded)
}

/// Capture a window whose title contains `name_substr`.
fn capture_window(name_substr: &str) -> Result<image::RgbaImage> {
    #[cfg(feature = "screen-capture")]
    {
        let windows = xcap::Window::all().context("Failed to enumerate windows")?;
        let needle = name_substr.to_lowercase();
        let window = windows
            .into_iter()
            .find(|w| w.title().to_lowercase().contains(&needle))
            .with_context(|| format!("No window found matching '{}'", name_substr))?;
        let img = window
            .capture_image()
            .context("Failed to capture window image")?;
        validate_captured_image_dimensions(img.width(), img.height())?;
        Ok(img)
    }
    #[cfg(not(feature = "screen-capture"))]
    {
        let _ = name_substr;
        anyhow::bail!(
            "Window-title capture requires selfware built with `--features screen-capture`; use `target: \"screen\"` or `target: \"region\"`"
        )
    }
}

fn crop_region_from_image(
    full: &image::RgbaImage,
    x: i32,
    y: i32,
    width: u32,
    height: u32,
) -> Result<image::RgbaImage> {
    validate_captured_image_dimensions(width, height)?;
    if x < 0 || y < 0 {
        anyhow::bail!("Screen region coordinates ({x}, {y}) must be non-negative");
    }
    let rx = x as u32;
    let ry = y as u32;
    if rx >= full.width() || ry >= full.height() {
        anyhow::bail!(
            "Screen region origin ({x}, {y}) is outside screen bounds {}x{}",
            full.width(),
            full.height()
        );
    }
    let crop_w = width.min(full.width() - rx);
    let crop_h = height.min(full.height() - ry);
    let cropped = image::imageops::crop_imm(full, rx, ry, crop_w, crop_h).to_image();
    validate_captured_image_dimensions(cropped.width(), cropped.height())?;
    Ok(cropped)
}

/// Capture a region of the primary monitor.
fn capture_region(x: i32, y: i32, width: u32, height: u32) -> Result<image::RgbaImage> {
    let full = capture_screen()?;
    crop_region_from_image(&full, x, y, width, height)
}

#[cfg(test)]
#[path = "../../tests/unit/tools/screen_capture/screen_capture_test.rs"]
mod tests;

#[cfg(test)]
mod s10_screen_capture_validation_tests {
    use super::*;

    #[test]
    fn shape_capture_and_crop_reject_zero_or_empty_outputs() {
        let dir = tempfile::tempdir().unwrap();
        let opts = CaptureOutputOptions::default();
        assert!(
            shape_capture_output("screen_capture", "screen", b"", 640, 480, &opts, dir.path())
                .unwrap_err()
                .to_string()
                .contains("empty PNG")
        );
        assert!(shape_capture_output(
            "screen_capture",
            "screen",
            b"png",
            0,
            480,
            &opts,
            dir.path()
        )
        .unwrap_err()
        .to_string()
        .contains("non-zero"));

        let full = image::RgbaImage::new(100, 80);
        assert!(crop_region_from_image(&full, -1, 0, 10, 10).is_err());
        assert!(crop_region_from_image(&full, 100, 0, 10, 10).is_err());
        let ok = crop_region_from_image(&full, 90, 70, 20, 20).unwrap();
        assert_eq!((ok.width(), ok.height()), (10, 10));
    }

    #[test]
    fn read_captured_temp_png_refuses_hardlinks_symlinks_and_empty_files() {
        let dir = tempfile::tempdir().unwrap();
        let img = image::RgbaImage::from_pixel(2, 2, image::Rgba([10, 20, 30, 255]));
        let mut png_bytes = Vec::new();
        img.write_to(
            &mut std::io::Cursor::new(&mut png_bytes),
            image::ImageFormat::Png,
        )
        .unwrap();

        let empty_path = dir.path().join("empty.png");
        std::fs::write(&empty_path, b"").unwrap();
        assert!(read_captured_temp_png(&empty_path).is_err());

        let valid_path = dir.path().join("valid.png");
        std::fs::write(&valid_path, &png_bytes).unwrap();
        let read_ok = read_captured_temp_png(&valid_path).unwrap();
        let decoded = decode_captured_png_bytes(&read_ok).unwrap();
        assert_eq!((decoded.width(), decoded.height()), (2, 2));

        let hard_link = dir.path().join("hard.png");
        std::fs::hard_link(&valid_path, &hard_link).unwrap();
        assert!(
            read_captured_temp_png(&hard_link).is_err(),
            "hard-linked capture temp file (nlink != 1) must be refused"
        );
        assert!(
            read_captured_temp_png(&valid_path).is_err(),
            "original inode with nlink == 2 must also be refused"
        );
        std::fs::remove_file(&hard_link).unwrap();
        assert!(read_captured_temp_png(&valid_path).is_ok());

        #[cfg(unix)]
        {
            let sym = dir.path().join("sym.png");
            std::os::unix::fs::symlink(&valid_path, &sym).unwrap();
            assert!(
                read_captured_temp_png(&sym).is_err(),
                "symlinked capture temp file must be refused"
            );
        }
    }
}
