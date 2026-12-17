//! Computer control tools: mouse, keyboard, screen capture, window management.
//!
//! These tools wrap the `src/computer/` module and register as executable tools
//! in the ToolRegistry, allowing the agent to control desktop applications.

use anyhow::Result;
use async_trait::async_trait;
use serde_json::{json, Value};

use super::Tool;

use std::collections::HashMap;
use std::sync::{Arc, Mutex, OnceLock};

fn shared_mouse_controller() -> Arc<crate::computer::MouseController> {
    static CONTROLLERS: OnceLock<Mutex<HashMap<String, Arc<crate::computer::MouseController>>>> =
        OnceLock::new();
    let key = std::thread::current()
        .name()
        .unwrap_or("default")
        .to_string();
    let mut map = CONTROLLERS
        .get_or_init(|| Mutex::new(HashMap::new()))
        .lock()
        .unwrap_or_else(|e| e.into_inner());
    Arc::clone(
        map.entry(key)
            .or_insert_with(|| Arc::new(crate::computer::MouseController::new())),
    )
}

fn shared_keyboard_controller() -> Arc<crate::computer::KeyboardController> {
    static CONTROLLERS: OnceLock<Mutex<HashMap<String, Arc<crate::computer::KeyboardController>>>> =
        OnceLock::new();
    let key = std::thread::current()
        .name()
        .unwrap_or("default")
        .to_string();
    let mut map = CONTROLLERS
        .get_or_init(|| Mutex::new(HashMap::new()))
        .lock()
        .unwrap_or_else(|e| e.into_inner());
    Arc::clone(
        map.entry(key)
            .or_insert_with(|| Arc::new(crate::computer::KeyboardController::new())),
    )
}

/// Mouse control tool — move, click, scroll, drag.
#[derive(Default, Clone, Copy)]
pub struct ComputerMouseTool;

impl ComputerMouseTool {
    pub fn new() -> Self {
        Self
    }
}

#[async_trait]
impl Tool for ComputerMouseTool {
    fn name(&self) -> &str {
        "computer_mouse"
    }

    fn description(&self) -> &str {
        "Control the mouse: move, click, scroll, drag. Actions: move_to, click, double_click, right_click, scroll, drag."
    }

    fn schema(&self) -> Value {
        json!({
            "type": "object",
            "properties": {
                "action": {
                    "type": "string",
                    "enum": ["move_to", "click", "double_click", "right_click", "scroll", "drag"],
                    "description": "Mouse action to perform"
                },
                "x": { "type": "integer", "description": "X coordinate" },
                "y": { "type": "integer", "description": "Y coordinate" },
                "end_x": { "type": "integer", "description": "End X for drag" },
                "end_y": { "type": "integer", "description": "End Y for drag" },
                "delta_x": {
                    "type": "integer",
                    "minimum": -100,
                    "maximum": 100,
                    "description": "Scroll X delta (-100..=100)"
                },
                "delta_y": {
                    "type": "integer",
                    "minimum": -100,
                    "maximum": 100,
                    "description": "Scroll Y delta (-100..=100; positive=up, negative=down)"
                },
                "expected_visual": {
                    "type": "string",
                    "description": "Optional expected on-screen result after the action. Used for post-action visual verification."
                }
            },
            "required": ["action"]
        })
    }

    async fn execute(&self, args: Value) -> Result<Value> {
        let action = args["action"]
            .as_str()
            .ok_or_else(|| anyhow::anyhow!("Missing 'action' field"))?;
        let x = args["x"].as_i64().unwrap_or(0) as i32;
        let y = args["y"].as_i64().unwrap_or(0) as i32;

        let controller = shared_mouse_controller();

        match action {
            "move_to" => {
                controller.move_to(x, y).await?;
                Ok(json!({"status": "ok", "action": "move_to", "x": x, "y": y}))
            }
            "click" => {
                controller
                    .click_at(x, y, crate::computer::mouse::MouseButton::Left)
                    .await?;
                Ok(json!({"status": "ok", "action": "click", "x": x, "y": y}))
            }
            "double_click" => {
                controller.move_to(x, y).await?;
                controller.double_click().await?;
                Ok(json!({"status": "ok", "action": "double_click", "x": x, "y": y}))
            }
            "right_click" => {
                controller
                    .click_at(x, y, crate::computer::mouse::MouseButton::Right)
                    .await?;
                Ok(json!({"status": "ok", "action": "right_click", "x": x, "y": y}))
            }
            "scroll" => {
                let parse_scroll_delta = |field: &str| -> Result<i32> {
                    match args.get(field) {
                        None | Some(Value::Null) => Ok(0),
                        Some(v) => {
                            let Some(raw) = v.as_i64() else {
                                anyhow::bail!(
                                    "Invalid '{field}' for scroll action: expected integer in [-100, 100]"
                                );
                            };
                            if !(-100..=100).contains(&raw) {
                                anyhow::bail!("Scroll '{field}' ({raw}) out of range [-100, 100]");
                            }
                            Ok(raw as i32)
                        }
                    }
                };
                let delta_x = parse_scroll_delta("delta_x")?;
                let delta_y = parse_scroll_delta("delta_y")?;
                controller.scroll(delta_x, delta_y).await?;
                Ok(
                    json!({"status": "ok", "action": "scroll", "delta_x": delta_x, "delta_y": delta_y}),
                )
            }
            "drag" => {
                let end_x = args["end_x"].as_i64().unwrap_or(0) as i32;
                let end_y = args["end_y"].as_i64().unwrap_or(0) as i32;
                let from = crate::computer::mouse::Point::new(x, y);
                let to = crate::computer::mouse::Point::new(end_x, end_y);
                controller
                    .drag(from, to, crate::computer::mouse::MouseButton::Left)
                    .await?;
                Ok(json!({"status": "ok", "action": "drag", "from": [x, y], "to": [end_x, end_y]}))
            }
            other => anyhow::bail!("Unknown mouse action: {}", other),
        }
    }

    fn metadata(&self) -> crate::safety::ToolMetadata {
        crate::safety::ToolMetadata::custom(
            false,
            true,
            crate::safety::RiskLevel::High,
            false,
            false,
        )
    }
}

/// Keyboard control tool — type text, press keys, key combos.
#[derive(Default, Clone, Copy)]
pub struct ComputerKeyboardTool;

impl ComputerKeyboardTool {
    pub fn new() -> Self {
        Self
    }
}

#[async_trait]
impl Tool for ComputerKeyboardTool {
    fn name(&self) -> &str {
        "computer_keyboard"
    }

    fn description(&self) -> &str {
        "Control the keyboard: type text, press keys, key combinations. Actions: type, press, combo."
    }

    fn schema(&self) -> Value {
        json!({
            "type": "object",
            "properties": {
                "action": {
                    "type": "string",
                    "enum": ["type", "press", "combo"],
                    "description": "Keyboard action to perform"
                },
                "text": { "type": "string", "description": "Text to type (for 'type' action)" },
                "key": { "type": "string", "description": "Key name (for 'press' action)" },
                "keys": { "type": "string", "description": "Key combo like 'ctrl+c' (for 'combo' action)" },
                "expected_visual": {
                    "type": "string",
                    "description": "Optional expected on-screen result after the action. Used for post-action visual verification."
                }
            },
            "required": ["action"]
        })
    }

    async fn execute(&self, args: Value) -> Result<Value> {
        let action = args["action"]
            .as_str()
            .ok_or_else(|| anyhow::anyhow!("Missing 'action' field"))?;

        let controller = shared_keyboard_controller();

        match action {
            "type" => {
                let text = args["text"]
                    .as_str()
                    .ok_or_else(|| anyhow::anyhow!("Missing 'text' for type action"))?;
                controller.type_text(text).await?;
                Ok(json!({"status": "ok", "action": "type", "chars": text.len()}))
            }
            "press" => {
                let key = args["key"]
                    .as_str()
                    .ok_or_else(|| anyhow::anyhow!("Missing 'key' for press action"))?;
                controller.press_key(key).await?;
                Ok(json!({"status": "ok", "action": "press", "key": key}))
            }
            "combo" => {
                let keys = args["keys"]
                    .as_str()
                    .ok_or_else(|| anyhow::anyhow!("Missing 'keys' for combo action"))?;
                controller.key_combo(keys).await?;
                Ok(json!({"status": "ok", "action": "combo", "keys": keys}))
            }
            other => anyhow::bail!("Unknown keyboard action: {}", other),
        }
    }

    fn metadata(&self) -> crate::safety::ToolMetadata {
        crate::safety::ToolMetadata::custom(
            false,
            true,
            crate::safety::RiskLevel::High,
            false,
            false,
        )
    }
}

/// Screen capture tool — full screen or region capture.
pub struct ComputerScreenTool;

#[async_trait]
impl Tool for ComputerScreenTool {
    fn name(&self) -> &str {
        "computer_screen"
    }

    fn description(&self) -> &str {
        "Capture the full screen or a region (with a Windows fallback under WSL). \
         Saves the PNG to a per-session directory outside the workspace (or `output_path`) \
         and returns {path, width, height, bytes}; set inline=true to also get base64_png \
         (attached as an image for vision models; capped ~3.75 MB, use a region for more). \
         Same arguments and output as `screen_capture`, which spells the mode `target` \
         (screen|window|region) and can also capture a single window by title."
    }

    fn schema(&self) -> Value {
        let mut props = serde_json::Map::new();
        props.insert(
            "action".to_string(),
            json!({
                "type": "string",
                "enum": ["full", "region"],
                "description": "Capture mode ('screen' is accepted as 'full'). For a single window use `screen_capture` with target=window."
            }),
        );
        props.insert(
            "x".to_string(),
            json!({ "type": "integer", "description": "Region X (alternative to region.x)" }),
        );
        props.insert(
            "y".to_string(),
            json!({ "type": "integer", "description": "Region Y (alternative to region.y)" }),
        );
        props.insert(
            "width".to_string(),
            json!({ "type": "integer", "description": "Region width (alternative to region.width)" }),
        );
        props.insert(
            "height".to_string(),
            json!({ "type": "integer", "description": "Region height (alternative to region.height)" }),
        );
        props.extend(super::screen_capture::shared_output_schema_properties());
        json!({
            "type": "object",
            "properties": props,
            "required": ["action"]
        })
    }

    async fn execute(&self, args: Value) -> Result<Value> {
        use super::screen_capture::{
            parse_region, run_blocking, screenshot_session_dir, shape_capture_output,
            CaptureOutputOptions,
        };

        // Relative paths resolve against the agent's workspace root.
        let args = crate::tools::workspace_root::anchor_json(args, &["output_path"]);
        let action = args["action"]
            .as_str()
            .ok_or_else(|| anyhow::anyhow!("Missing 'action' field"))?;
        let opts = CaptureOutputOptions::from_args(&args);

        let (target, captured) = match action {
            "full" | "screen" => (
                "screen",
                crate::computer::ScreenCapture::capture_full().await?,
            ),
            "region" => {
                let (x, y, width, height) = parse_region(&args)?;
                let region = crate::computer::screen::ScreenRegion::new(x, y, width, height);
                (
                    "region",
                    crate::computer::ScreenCapture::capture_region(region).await?,
                )
            }
            "window" => anyhow::bail!(
                "computer_screen cannot capture a single window; use `screen_capture` with \
                 target=window and window_name=<title substring>"
            ),
            other => anyhow::bail!("Unknown screen action: {}", other),
        };

        // The capture backend hands back base64; decode once so the shared
        // shaping writes real PNG bytes and measures their true size.
        let png = base64::Engine::decode(
            &base64::engine::general_purpose::STANDARD,
            captured.base64_png.as_bytes(),
        )
        .map_err(|e| anyhow::anyhow!("Screen capture returned invalid base64 PNG: {}", e))?;
        let dir = screenshot_session_dir();
        run_blocking(|| {
            shape_capture_output(
                self.name(),
                target,
                &png,
                captured.width,
                captured.height,
                &opts,
                &dir,
            )
        })
    }
}

/// Window management tool — list, focus, launch, get active window.
///
/// Carries the `[computer]` config so every `WindowManager` it builds applies
/// the configured `[computer.window_policy]` (ownership gate, visible region,
/// request scale). `ComputerWindowTool::default()` means "no policy"
/// (unrestricted), matching an absent `[computer.window_policy]` block.
#[derive(Debug, Clone, Default)]
pub struct ComputerWindowTool {
    config: crate::config::ComputerConfig,
}

impl ComputerWindowTool {
    /// A window tool enforcing the `[computer]` config (its window policy).
    pub fn from_config(config: &crate::config::ComputerConfig) -> Self {
        Self {
            config: config.clone(),
        }
    }

    /// The window manager this tool drives, built from its config.
    fn window_manager(&self) -> crate::computer::WindowManager {
        crate::computer::WindowManager::from_config(&self.config)
    }
}

#[async_trait]
impl Tool for ComputerWindowTool {
    fn name(&self) -> &str {
        "computer_window"
    }

    fn description(&self) -> &str {
        "Manage desktop windows: list visible windows, focus/move/resize/minimize/close a window, get active window, launch applications."
    }

    fn schema(&self) -> Value {
        json!({
            "type": "object",
            "properties": {
                "action": {
                    "type": "string",
                    "enum": ["list", "focus", "active", "launch", "move", "resize", "minimize", "close"],
                    "description": "Window action to perform"
                },
                "window_id": { "type": "integer", "description": "Window ID (for focus, move, resize, minimize, close)" },
                "x": { "type": "integer", "description": "Target X coordinate (for move)" },
                "y": { "type": "integer", "description": "Target Y coordinate (for move)" },
                "width": { "type": "integer", "description": "Target width in pixels (for resize)" },
                "height": { "type": "integer", "description": "Target height in pixels (for resize)" },
                "app_name": { "type": "string", "description": "Application name (for launch)" },
                "expected_visual": {
                    "type": "string",
                    "description": "Optional expected on-screen result after the action. Used for post-action visual verification."
                }
            },
            "required": ["action"]
        })
    }

    async fn execute(&self, args: Value) -> Result<Value> {
        let action = args["action"]
            .as_str()
            .ok_or_else(|| anyhow::anyhow!("Missing 'action' field"))?;

        let wm = self.window_manager();

        match action {
            "list" => {
                let windows = wm.list_windows().await?;
                Ok(json!({"status": "ok", "windows": windows}))
            }
            "active" => {
                let window = wm.get_active_window().await?;
                Ok(json!({"status": "ok", "window": window}))
            }
            "focus" => {
                let id = args["window_id"]
                    .as_u64()
                    .ok_or_else(|| anyhow::anyhow!("Missing 'window_id'"))?;
                wm.focus_window(&crate::computer::window::WindowId(id))
                    .await?;
                Ok(json!({"status": "ok", "action": "focus", "window_id": id}))
            }
            "move" => {
                let id = args["window_id"]
                    .as_u64()
                    .ok_or_else(|| anyhow::anyhow!("Missing 'window_id'"))?;
                let x = args["x"]
                    .as_i64()
                    .ok_or_else(|| anyhow::anyhow!("Missing 'x'"))? as i32;
                let y = args["y"]
                    .as_i64()
                    .ok_or_else(|| anyhow::anyhow!("Missing 'y'"))? as i32;
                wm.move_window(&crate::computer::window::WindowId(id), x, y)
                    .await?;
                Ok(json!({"status": "ok", "action": "move", "window_id": id, "x": x, "y": y}))
            }
            "resize" => {
                let id = args["window_id"]
                    .as_u64()
                    .ok_or_else(|| anyhow::anyhow!("Missing 'window_id'"))?;
                let width = args["width"]
                    .as_u64()
                    .ok_or_else(|| anyhow::anyhow!("Missing 'width'"))?
                    as u32;
                let height = args["height"]
                    .as_u64()
                    .ok_or_else(|| anyhow::anyhow!("Missing 'height'"))?
                    as u32;
                wm.resize_window(&crate::computer::window::WindowId(id), width, height)
                    .await?;
                Ok(
                    json!({"status": "ok", "action": "resize", "window_id": id, "width": width, "height": height}),
                )
            }
            "minimize" => {
                let id = args["window_id"]
                    .as_u64()
                    .ok_or_else(|| anyhow::anyhow!("Missing 'window_id'"))?;
                wm.minimize_window(&crate::computer::window::WindowId(id))
                    .await?;
                Ok(json!({"status": "ok", "action": "minimize", "window_id": id}))
            }
            "close" => {
                let id = args["window_id"]
                    .as_u64()
                    .ok_or_else(|| anyhow::anyhow!("Missing 'window_id'"))?;
                wm.close_window(&crate::computer::window::WindowId(id))
                    .await?;
                Ok(json!({"status": "ok", "action": "close", "window_id": id}))
            }
            "launch" => {
                let app_name = args["app_name"]
                    .as_str()
                    .ok_or_else(|| anyhow::anyhow!("Missing 'app_name'"))?;
                wm.launch_app(app_name).await?;
                Ok(json!({"status": "ok", "action": "launch", "app_name": app_name}))
            }
            other => anyhow::bail!("Unknown window action: {}", other),
        }
    }

    fn metadata(&self) -> crate::safety::ToolMetadata {
        crate::safety::ToolMetadata::custom(
            false,
            true,
            crate::safety::RiskLevel::High,
            false,
            false,
        )
    }
}

/// Validate explicit GUI display/session environment prerequisites (`ML-01`).
pub fn preflight_gui_automation_with_env(
    os: &str,
    display: Option<&str>,
    wayland_display: Option<&str>,
) -> std::result::Result<(), String> {
    if os.eq_ignore_ascii_case("linux") {
        let has_x11 = display.is_some_and(|v| !v.trim().is_empty());
        let has_wayland = wayland_display.is_some_and(|v| !v.trim().is_empty());
        if !has_x11 && !has_wayland {
            return Err(
                "GUI automation preflight failed on headless Linux: neither DISPLAY nor \
                 WAYLAND_DISPLAY is set (unknown display server). Start an X11/Xvfb display \
                 (e.g. `Xvfb :99 -screen 0 1280x800x24 & export DISPLAY=:99`) or attach to an \
                 active desktop session before running `computer_*` GUI tools."
                    .to_string(),
            );
        }
    }
    Ok(())
}

/// Preflight host GUI automation availability before `computer_*` desktop operations (`ML-01`).
///
/// Under `#[cfg(test)]`, returns `Ok(())` so deterministic mock/dry-run computer tool unit
/// tests execute cleanly in headless CI runners without `DISPLAY`.
pub fn preflight_gui_automation() -> std::result::Result<(), String> {
    #[cfg(test)]
    {
        Ok(())
    }
    #[cfg(not(test))]
    {
        let display = std::env::var("DISPLAY").ok();
        let wayland = std::env::var("WAYLAND_DISPLAY").ok();
        preflight_gui_automation_with_env(
            std::env::consts::OS,
            display.as_deref(),
            wayland.as_deref(),
        )
    }
}

/// Cross-platform UI accessibility tree inspection tool (`computer_ui_tree`, `ML-07`).
#[derive(Debug, Default, Clone, Copy)]
pub struct ComputerUiTreeTool;

impl ComputerUiTreeTool {
    pub fn new() -> Self {
        Self
    }
}

#[async_trait]
impl Tool for ComputerUiTreeTool {
    fn name(&self) -> &str {
        "computer_ui_tree"
    }

    fn description(&self) -> &str {
        "Inspect the native desktop UI accessibility tree (roles, names, redacted values, \
         screen bounds, focus/enabled state) for the active window or a matching window_title, \
         bounded to 250 nodes and depth 1..=8."
    }

    fn schema(&self) -> Value {
        json!({
            "type": "object",
            "properties": {
                "window_title": {
                    "type": "string",
                    "description": "Optional case-insensitive window or application title substring filter (omit for active/frontmost window)."
                },
                "max_depth": {
                    "type": "integer",
                    "minimum": crate::computer::ui_tree::MIN_UI_TREE_DEPTH,
                    "maximum": crate::computer::ui_tree::MAX_UI_TREE_DEPTH,
                    "description": "Maximum accessibility tree traversal depth (clamped to 1..=8, default 4)."
                }
            }
        })
    }

    async fn execute(&self, args: Value) -> Result<Value> {
        preflight_gui_automation().map_err(|e| anyhow::anyhow!(e))?;

        let window_title = match args.get("window_title") {
            None | Some(Value::Null) => None,
            Some(Value::String(s)) => Some(s.as_str()),
            Some(_) => anyhow::bail!("'window_title' must be a string"),
        };
        let max_depth = match args.get("max_depth") {
            None | Some(Value::Null) => crate::computer::ui_tree::DEFAULT_UI_TREE_DEPTH,
            Some(v) => {
                let raw = v
                    .as_u64()
                    .ok_or_else(|| anyhow::anyhow!("'max_depth' must be a positive integer"))?;
                (raw as usize).clamp(
                    crate::computer::ui_tree::MIN_UI_TREE_DEPTH,
                    crate::computer::ui_tree::MAX_UI_TREE_DEPTH,
                )
            }
        };

        let snapshot = crate::computer::ui_tree::inspect_ui_tree(window_title, max_depth).await?;
        let mut value = serde_json::to_value(snapshot)?;
        if let Some(obj) = value.as_object_mut() {
            obj.insert("status".to_string(), json!("ok"));
        }
        Ok(value)
    }
}

#[cfg(test)]
mod ui_tree_and_preflight_tests {
    use super::*;

    #[test]
    fn computer_ui_tree_tool_contract_and_linux_headless_preflight() {
        let tool = ComputerUiTreeTool::new();
        assert_eq!(tool.name(), "computer_ui_tree");
        assert!(tool.is_readonly());
        let schema = tool.schema();
        assert_eq!(schema["type"], "object");
        assert!(schema["properties"]["window_title"].is_object());
        assert!(schema["properties"]["max_depth"].is_object());

        assert!(preflight_gui_automation().is_ok());
        assert!(preflight_gui_automation_with_env("linux", None, None).is_err());
        assert!(preflight_gui_automation_with_env("linux", Some("   "), Some("")).is_err());
        assert!(preflight_gui_automation_with_env("linux", Some(":0"), None).is_ok());
        assert!(preflight_gui_automation_with_env("linux", None, Some("wayland-0")).is_ok());
        assert!(preflight_gui_automation_with_env("macos", None, None).is_ok());
    }
}

#[cfg(test)]
#[path = "../../tests/unit/tools/computer/computer_test.rs"]
mod tests;
