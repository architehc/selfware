use super::*;
use serde_json::json;

// ── Mouse tool tests ──────────────────────────────────────────────

#[test]
fn test_mouse_tool_name() {
    let tool = ComputerMouseTool;
    assert_eq!(tool.name(), "computer_mouse");
}

#[test]
fn test_mouse_tool_description() {
    let tool = ComputerMouseTool;
    assert!(tool.description().contains("mouse"));
    assert!(tool.description().contains("click"));
}

#[test]
fn test_mouse_tool_schema() {
    let tool = ComputerMouseTool;
    let schema = tool.schema();
    assert_eq!(schema["type"], "object");
    assert!(schema["properties"]["action"].is_object());
    let actions = schema["properties"]["action"]["enum"].as_array().unwrap();
    assert!(actions.contains(&json!("move_to")));
    assert!(actions.contains(&json!("click")));
    assert!(actions.contains(&json!("double_click")));
    assert!(actions.contains(&json!("right_click")));
    assert!(actions.contains(&json!("scroll")));
    assert!(actions.contains(&json!("drag")));
    assert!(schema["properties"]["expected_visual"].is_object());
    assert_eq!(schema["properties"]["delta_x"]["minimum"], json!(-100));
    assert_eq!(schema["properties"]["delta_x"]["maximum"], json!(100));
    assert_eq!(schema["properties"]["delta_y"]["minimum"], json!(-100));
    assert_eq!(schema["properties"]["delta_y"]["maximum"], json!(100));
    let required = schema["required"].as_array().unwrap();
    assert!(required.contains(&json!("action")));
}

#[tokio::test]
async fn test_mouse_tool_missing_action() {
    let tool = ComputerMouseTool;
    let result = tool.execute(json!({})).await;
    assert!(result.is_err());
    assert!(result.unwrap_err().to_string().contains("action"));
}

#[tokio::test]
async fn test_mouse_tool_unknown_action() {
    let tool = ComputerMouseTool;
    let result = tool.execute(json!({"action": "teleport"})).await;
    assert!(result.is_err());
    assert!(result
        .unwrap_err()
        .to_string()
        .contains("Unknown mouse action"));
}

#[tokio::test]
async fn test_mouse_tool_move_to() {
    let tool = ComputerMouseTool;
    let result = tool
        .execute(json!({"action": "move_to", "x": 100, "y": 200}))
        .await;
    #[cfg(any(target_os = "linux", target_os = "windows"))]
    {
        let result = result.unwrap();
        assert_eq!(result["status"], "ok");
        assert_eq!(result["action"], "move_to");
        assert_eq!(result["x"], 100);
        assert_eq!(result["y"], 200);
    }
    #[cfg(not(any(target_os = "linux", target_os = "windows")))]
    assert!(result.unwrap_err().to_string().contains("not supported"));
}

#[tokio::test]
async fn test_mouse_tool_click() {
    let tool = ComputerMouseTool;
    let result = tool
        .execute(json!({"action": "click", "x": 50, "y": 50}))
        .await;
    #[cfg(any(target_os = "linux", target_os = "windows"))]
    {
        let result = result.unwrap();
        assert_eq!(result["status"], "ok");
        assert_eq!(result["action"], "click");
    }
    #[cfg(not(any(target_os = "linux", target_os = "windows")))]
    assert!(result.unwrap_err().to_string().contains("not supported"));
}

#[tokio::test]
async fn test_mouse_tool_double_click() {
    let tool = ComputerMouseTool;
    let result = tool
        .execute(json!({"action": "double_click", "x": 50, "y": 50}))
        .await;
    #[cfg(any(target_os = "linux", target_os = "windows"))]
    {
        let result = result.unwrap();
        assert_eq!(result["status"], "ok");
        assert_eq!(result["action"], "double_click");
    }
    #[cfg(not(any(target_os = "linux", target_os = "windows")))]
    assert!(result.unwrap_err().to_string().contains("not supported"));
}

#[tokio::test]
async fn test_mouse_tool_right_click() {
    let tool = ComputerMouseTool;
    let result = tool
        .execute(json!({"action": "right_click", "x": 10, "y": 20}))
        .await;
    #[cfg(any(target_os = "linux", target_os = "windows"))]
    {
        let result = result.unwrap();
        assert_eq!(result["status"], "ok");
        assert_eq!(result["action"], "right_click");
    }
    #[cfg(not(any(target_os = "linux", target_os = "windows")))]
    assert!(result.unwrap_err().to_string().contains("not supported"));
}

#[tokio::test]
async fn test_mouse_tool_scroll() {
    let tool = ComputerMouseTool;
    let result = tool
        .execute(json!({"action": "scroll", "delta_x": 0, "delta_y": -3}))
        .await;
    #[cfg(any(target_os = "linux", target_os = "windows"))]
    {
        let result = result.unwrap();
        assert_eq!(result["status"], "ok");
        assert_eq!(result["action"], "scroll");
        assert_eq!(result["delta_y"], -3);
    }
    #[cfg(not(any(target_os = "linux", target_os = "windows")))]
    assert!(result.unwrap_err().to_string().contains("not supported"));
}

#[tokio::test]
async fn test_mouse_tool_scroll_defaults() {
    let tool = ComputerMouseTool;
    let result = tool.execute(json!({"action": "scroll"})).await;
    #[cfg(any(target_os = "linux", target_os = "windows"))]
    {
        let result = result.unwrap();
        assert_eq!(result["delta_x"], 0);
        assert_eq!(result["delta_y"], 0);
    }
    #[cfg(not(any(target_os = "linux", target_os = "windows")))]
    assert!(result.unwrap_err().to_string().contains("not supported"));
}

#[tokio::test]
async fn test_mouse_tool_scroll_rejects_out_of_range_deltas() {
    let tool = ComputerMouseTool;
    for bad_args in [
        json!({"action": "scroll", "delta_y": 10000}),
        json!({"action": "scroll", "delta_y": 101}),
        json!({"action": "scroll", "delta_y": -101}),
        json!({"action": "scroll", "delta_x": 101, "delta_y": 0}),
        json!({"action": "scroll", "delta_x": -101, "delta_y": 0}),
        json!({"action": "scroll", "delta_y": 4_294_967_296_i64}),
    ] {
        let err = tool
            .execute(bad_args.clone())
            .await
            .expect_err(&format!("out-of-range scroll must fail: {bad_args}"))
            .to_string();
        assert!(
            err.contains("out of range [-100, 100]"),
            "expected explicit range error for {bad_args}, got: {err}"
        );
    }
}

#[tokio::test]
async fn test_mouse_tool_drag() {
    let tool = ComputerMouseTool;
    let result = tool
        .execute(json!({
            "action": "drag", "x": 10, "y": 20, "end_x": 100, "end_y": 200
        }))
        .await;
    #[cfg(any(target_os = "linux", target_os = "windows"))]
    {
        let result = result.unwrap();
        assert_eq!(result["status"], "ok");
        assert_eq!(result["action"], "drag");
    }
    #[cfg(not(any(target_os = "linux", target_os = "windows")))]
    assert!(result.unwrap_err().to_string().contains("not supported"));
}

#[tokio::test]
async fn test_mouse_tool_defaults_to_zero_coords() {
    let tool = ComputerMouseTool;
    let result = tool.execute(json!({"action": "move_to"})).await;
    #[cfg(any(target_os = "linux", target_os = "windows"))]
    {
        let result = result.unwrap();
        assert_eq!(result["x"], 0);
        assert_eq!(result["y"], 0);
    }
    #[cfg(not(any(target_os = "linux", target_os = "windows")))]
    assert!(result.unwrap_err().to_string().contains("not supported"));
}

// ── Keyboard tool tests ───────────────────────────────────────────

#[test]
fn test_keyboard_tool_name() {
    let tool = ComputerKeyboardTool;
    assert_eq!(tool.name(), "computer_keyboard");
}

#[test]
fn test_keyboard_tool_description() {
    let tool = ComputerKeyboardTool;
    assert!(tool.description().contains("keyboard"));
}

#[test]
fn test_keyboard_tool_schema() {
    let tool = ComputerKeyboardTool;
    let schema = tool.schema();
    assert_eq!(schema["type"], "object");
    let actions = schema["properties"]["action"]["enum"].as_array().unwrap();
    assert!(actions.contains(&json!("type")));
    assert!(actions.contains(&json!("press")));
    assert!(actions.contains(&json!("combo")));
    assert!(schema["properties"]["expected_visual"].is_object());
}

#[tokio::test]
async fn test_keyboard_tool_missing_action() {
    let tool = ComputerKeyboardTool;
    let result = tool.execute(json!({})).await;
    assert!(result.is_err());
}

#[tokio::test]
async fn test_keyboard_tool_unknown_action() {
    let tool = ComputerKeyboardTool;
    let result = tool.execute(json!({"action": "smash"})).await;
    assert!(result.is_err());
    assert!(result
        .unwrap_err()
        .to_string()
        .contains("Unknown keyboard action"));
}

#[tokio::test]
async fn test_keyboard_tool_type() {
    let tool = ComputerKeyboardTool;
    let result = tool
        .execute(json!({"action": "type", "text": "hello"}))
        .await
        .unwrap();
    assert_eq!(result["status"], "ok");
    assert_eq!(result["chars"], 5);
}

#[tokio::test]
async fn test_keyboard_tool_type_missing_text() {
    let tool = ComputerKeyboardTool;
    let result = tool.execute(json!({"action": "type"})).await;
    assert!(result.is_err());
    assert!(result.unwrap_err().to_string().contains("text"));
}

#[tokio::test]
async fn test_keyboard_tool_press() {
    let tool = ComputerKeyboardTool;
    let result = tool
        .execute(json!({"action": "press", "key": "Enter"}))
        .await;
    #[cfg(any(target_os = "linux", target_os = "macos", target_os = "windows"))]
    {
        let result = result.unwrap();
        assert_eq!(result["status"], "ok");
        assert_eq!(result["key"], "Enter");
    }
    #[cfg(not(any(target_os = "linux", target_os = "macos", target_os = "windows")))]
    assert!(result.unwrap_err().to_string().contains("not supported"));
}

#[tokio::test]
async fn test_keyboard_tool_press_missing_key() {
    let tool = ComputerKeyboardTool;
    let result = tool.execute(json!({"action": "press"})).await;
    assert!(result.is_err());
}

#[tokio::test]
async fn test_keyboard_tool_combo() {
    let tool = ComputerKeyboardTool;
    let result = tool
        .execute(json!({"action": "combo", "keys": "ctrl+s"}))
        .await;
    #[cfg(any(target_os = "linux", target_os = "macos", target_os = "windows"))]
    {
        let result = result.unwrap();
        assert_eq!(result["status"], "ok");
        assert_eq!(result["keys"], "ctrl+s");
    }
    #[cfg(not(any(target_os = "linux", target_os = "macos", target_os = "windows")))]
    assert!(result.unwrap_err().to_string().contains("not supported"));
}

#[tokio::test]
async fn test_keyboard_tool_combo_missing_keys() {
    let tool = ComputerKeyboardTool;
    let result = tool.execute(json!({"action": "combo"})).await;
    assert!(result.is_err());
}

#[tokio::test]
async fn test_keyboard_tool_sendkeys_rejects_super_and_cmd_modifiers() {
    // Direct check on the Windows/WSL PowerShell SendKeys builder across all host OSes:
    assert!(crate::computer::keyboard::build_sendkeys_combo("super+t").is_err());
    assert!(crate::computer::keyboard::build_sendkeys_combo("cmd+c").is_err());
    assert!(crate::computer::keyboard::build_sendkeys_combo("win+e").is_err());

    // On Windows (where `ComputerKeyboardTool` dispatches through PowerShell SendKeys),
    // `computer_keyboard` must propagate the error rather than reporting `"status": "ok"`.
    #[cfg(target_os = "windows")]
    {
        let tool = ComputerKeyboardTool;
        assert!(tool
            .execute(json!({"action": "combo", "keys": "super+t"}))
            .await
            .is_err());
        assert!(tool
            .execute(json!({"action": "combo", "keys": "cmd+c"}))
            .await
            .is_err());
    }
}

// ── Screen tool tests ─────────────────────────────────────────────

#[test]
fn test_screen_tool_name() {
    let tool = ComputerScreenTool;
    assert_eq!(tool.name(), "computer_screen");
}

#[test]
fn test_screen_tool_description() {
    let tool = ComputerScreenTool;
    assert!(tool.description().contains("screen"));
    assert!(tool.description().contains("base64"));
}

#[test]
fn test_screen_tool_schema() {
    let tool = ComputerScreenTool;
    let schema = tool.schema();
    assert_eq!(schema["type"], "object");
    let actions = schema["properties"]["action"]["enum"].as_array().unwrap();
    assert!(actions.contains(&json!("full")));
    assert!(actions.contains(&json!("region")));
}

#[tokio::test]
async fn test_screen_tool_missing_action() {
    let tool = ComputerScreenTool;
    let result = tool.execute(json!({})).await;
    assert!(result.is_err());
}

#[tokio::test]
async fn test_screen_tool_unknown_action() {
    let tool = ComputerScreenTool;
    let result = tool.execute(json!({"action": "3d_scan"})).await;
    assert!(result.is_err());
    assert!(result
        .unwrap_err()
        .to_string()
        .contains("Unknown screen action"));
}

// ── Window tool tests ─────────────────────────────────────────────

#[test]
fn test_window_tool_name() {
    let tool = ComputerWindowTool::default();
    assert_eq!(tool.name(), "computer_window");
}

#[test]
fn test_window_tool_description() {
    let tool = ComputerWindowTool::default();
    assert!(tool.description().contains("window"));
}

#[test]
fn test_window_tool_schema() {
    let tool = ComputerWindowTool::default();
    let schema = tool.schema();
    assert_eq!(schema["type"], "object");
    let actions = schema["properties"]["action"]["enum"].as_array().unwrap();
    assert!(actions.contains(&json!("list")));
    assert!(actions.contains(&json!("focus")));
    assert!(actions.contains(&json!("move")));
    assert!(actions.contains(&json!("resize")));
    assert!(actions.contains(&json!("minimize")));
    assert!(actions.contains(&json!("close")));
    assert!(actions.contains(&json!("active")));
    assert!(actions.contains(&json!("launch")));
    assert!(schema["properties"]["x"].is_object());
    assert!(schema["properties"]["y"].is_object());
    assert!(schema["properties"]["width"].is_object());
    assert!(schema["properties"]["height"].is_object());
    assert!(schema["properties"]["expected_visual"].is_object());
}

#[tokio::test]
async fn test_window_tool_move_resize_minimize_close_missing_id() {
    let tool = ComputerWindowTool::default();
    for action in ["move", "resize", "minimize", "close"] {
        let result = tool.execute(json!({"action": action})).await;
        assert!(
            result.is_err(),
            "expected error for missing window_id on {action}"
        );
        assert!(result.unwrap_err().to_string().contains("window_id"));
    }
}

#[tokio::test]
async fn test_window_tool_missing_action() {
    let tool = ComputerWindowTool::default();
    let result = tool.execute(json!({})).await;
    assert!(result.is_err());
}

#[tokio::test]
async fn test_window_tool_unknown_action() {
    let tool = ComputerWindowTool::default();
    let result = tool.execute(json!({"action": "explode"})).await;
    assert!(result.is_err());
    assert!(result
        .unwrap_err()
        .to_string()
        .contains("Unknown window action"));
}

#[tokio::test]
async fn test_window_tool_list() {
    let tool = ComputerWindowTool::default();
    let result = tool.execute(json!({"action": "list"})).await;
    if cfg!(target_os = "linux")
        && std::env::var_os("DISPLAY").is_none()
        && std::env::var_os("WAYLAND_DISPLAY").is_none()
    {
        let err = result
            .expect_err("headless Linux without DISPLAY/WAYLAND_DISPLAY must fail honestly")
            .to_string();
        assert!(
            err.contains("unknown display server"),
            "unexpected error on headless Linux: {err}"
        );
    } else {
        let out = result.unwrap();
        assert_eq!(out["status"], "ok");
        assert!(out["windows"].is_array());
    }
}

#[tokio::test]
async fn test_window_tool_focus_missing_id() {
    let tool = ComputerWindowTool::default();
    let result = tool.execute(json!({"action": "focus"})).await;
    assert!(result.is_err());
    assert!(result.unwrap_err().to_string().contains("window_id"));
}

#[tokio::test]
async fn test_window_tool_focus_with_id() {
    // Skip test if no working X11 display / window manager is available
    if std::env::var("DISPLAY").is_err()
        || std::process::Command::new("xdotool")
            .arg("getactivewindow")
            .output()
            .map(|o| !o.status.success())
            .unwrap_or(true)
    {
        eprintln!("Skipping test: no working X11 display");
        return;
    }
    // Skip test if window management tools aren't available
    if std::process::Command::new("wmctrl")
        .arg("-l")
        .output()
        .is_err()
        && std::process::Command::new("xdotool")
            .args(["search", "--class", "."])
            .output()
            .is_err()
    {
        eprintln!("Skipping test: neither wmctrl nor xdotool available");
        return;
    }
    let tool = ComputerWindowTool::default();
    let active_window = std::process::Command::new("xdotool")
        .arg("getactivewindow")
        .output()
        .ok()
        .filter(|o| o.status.success())
        .and_then(|o| String::from_utf8(o.stdout).ok())
        .and_then(|s| s.trim().parse::<u64>().ok());
    let Some(window_id) = active_window else {
        eprintln!("Skipping test: no active window");
        return;
    };
    let result = tool
        .execute(json!({"action": "focus", "window_id": window_id}))
        .await
        .unwrap();
    assert_eq!(result["status"], "ok");
}

#[tokio::test]
async fn test_window_tool_launch_missing_name() {
    let tool = ComputerWindowTool::default();
    let result = tool.execute(json!({"action": "launch"})).await;
    assert!(result.is_err());
    assert!(result.unwrap_err().to_string().contains("app_name"));
}

// ── Window policy wiring ([computer.window_policy]) ──────────────

#[test]
fn test_window_tool_applies_configured_window_policy() {
    let policy = crate::config::WindowPolicy {
        owned_title_prefix: Some("sw-".to_string()),
        visible_region: Some(crate::config::VisibleRegion {
            x_min: 0,
            x_max: 7680,
            y_min: 768,
            y_max: 2928,
        }),
        request_scale: 2,
        verify_after_move: true,
    };
    let config = crate::config::ComputerConfig {
        window_policy: Some(policy.clone()),
    };

    let tool = ComputerWindowTool::from_config(&config);
    assert_eq!(
        tool.window_manager().policy(),
        Some(&policy),
        "computer_window must build its WindowManager from [computer.window_policy]"
    );
}

#[test]
fn test_window_tool_default_has_no_policy() {
    // No [computer.window_policy] block -> unrestricted, same as
    // WindowManager::from_config(&ComputerConfig::default()).
    assert!(ComputerWindowTool::default()
        .window_manager()
        .policy()
        .is_none());
    assert!(
        ComputerWindowTool::from_config(&crate::config::ComputerConfig::default())
            .window_manager()
            .policy()
            .is_none()
    );
}
