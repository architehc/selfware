use super::*;

#[test]
fn test_window_id() {
    let id = WindowId(42);
    assert_eq!(id.0, 42);
}

// Window-policy pure helpers: request scaling, region bounds, clamping,
// ownership, and the wmctrl -lG geometry parser. All platform-free so they
// are exercised without touching a real desktop.

/// The maintainer's desktop from AGENTS.md Rule 6, as a config policy.
fn rule6_policy() -> WindowPolicy {
    WindowPolicy {
        owned_title_prefix: Some("sw-".to_string()),
        visible_region: Some(rule6_region()),
        request_scale: 2,
        verify_after_move: true,
    }
}

fn rule6_region() -> VisibleRegion {
    VisibleRegion {
        x_min: 0,
        x_max: 7680,
        y_min: 768,
        y_max: 2928,
    }
}

#[test]
fn wmctrl_request_position_default_scale_passes_through() {
    // No policy / default request_scale = 1: normal machines get exactly the
    // coordinates they asked for.
    assert_eq!(wmctrl_request_position(1920, 800, 1), (1920, 800));
    assert_eq!(wmctrl_request_position(0, 0, 1), (0, 0));
    // A misconfigured 0 is treated as 1, never a division by zero.
    assert_eq!(wmctrl_request_position(1921, 799, 0), (1921, 799));
}

#[test]
fn wmctrl_request_position_halves_for_mutter_scale_2() {
    // mutter at 200% doubles wmctrl -e position requests: request = target / 2.
    assert_eq!(wmctrl_request_position(1920, 800, 2), (960, 400));
    assert_eq!(wmctrl_request_position(0, 768, 2), (0, 384));
    assert_eq!(wmctrl_request_position(7680, 2928, 2), (3840, 1464));
    // Odd targets floor — at most one device pixel short, never past target.
    assert_eq!(wmctrl_request_position(1921, 799, 2), (960, 399));
}

#[test]
fn placement_bounds_use_the_configured_region() {
    // Rule 6 region: x 0-7680, y 768-2928 device coords. The small VGA
    // monitor sits ABOVE at y < 768 (x 3840-4864) and must never receive a
    // placement.
    let r = rule6_region();
    assert!(placement_inside_region(&r, 0, 768, 1920, 1080));
    assert!(
        !placement_inside_region(&r, 0, 767, 1920, 1080),
        "above the visible top edge"
    );
    assert!(
        !placement_inside_region(&r, 3844, 100, 800, 600),
        "on the small VGA monitor"
    );
    assert!(
        !placement_inside_region(&r, 6000, 768, 1800, 400),
        "x + width beyond 7680"
    );
    assert!(
        !placement_inside_region(&r, 0, 768, 100, 3000),
        "y + height beyond 2928"
    );
    assert!(
        !placement_inside_region(&r, -10, 768, 100, 100),
        "negative x"
    );

    // A different region is honoured, not the hardcoded Rule 6 one.
    let small = VisibleRegion {
        x_min: 100,
        x_max: 1100,
        y_min: 0,
        y_max: 800,
    };
    assert!(placement_inside_region(&small, 100, 0, 1000, 800));
    assert!(!placement_inside_region(&small, 99, 0, 10, 10));
    assert!(!placement_inside_region(&small, 100, 0, 1001, 10));
    // Oversized dimensions saturate instead of wrapping.
    assert!(!placement_inside_region(&small, 100, 0, u32::MAX, 10));
}

#[test]
fn clamp_to_region_pulls_wayward_placements_back() {
    // A target above the visible top edge is exactly the failure the halving
    // fix (and its missing sanity check) used to produce: y=0 device requests
    // landed above the visible region.
    let r = rule6_region();
    let (cx, cy) = clamp_to_region(&r, 1920, 200, 1200, 800);
    assert_eq!(cy, 768, "clamped onto the visible top edge");
    assert_eq!(cx, 1920, "in-bounds x is untouched");
    let (cx, cy) = clamp_to_region(&r, 9000, 4000, 1200, 800);
    assert!(cx + 1200 <= 7680 && cy >= 768 && cy + 800 <= 2928);
    // A window wider than the display still clamps x without panicking.
    let (cx, _) = clamp_to_region(&r, 100, 768, 9000, 400);
    assert_eq!(cx, 0);

    let offset = VisibleRegion {
        x_min: 50,
        x_max: 650,
        y_min: 10,
        y_max: 410,
    };
    assert_eq!(clamp_to_region(&offset, 0, 0, 100, 100), (50, 10));
    assert_eq!(clamp_to_region(&offset, 900, 900, 100, 100), (550, 310));
    assert_eq!(clamp_to_region(&offset, 0, 0, 5000, 5000), (50, 10));
}

#[test]
fn window_title_owned_honours_the_configured_prefix() {
    let prefix = rule6_policy().owned_title_prefix;
    let prefix = prefix.as_deref();
    assert!(window_title_owned(prefix, "sw-1: study terminal"));
    assert!(window_title_owned(prefix, " sw-arena-7 "));
    assert!(!window_title_owned(prefix, "Firefox"));
    assert!(!window_title_owned(prefix, "Terminal — sw-2")); // prefix, not contains
    assert!(!window_title_owned(prefix, ""));
    // No prefix configured: every window is owned (unrestricted default).
    assert!(window_title_owned(None, "Firefox"));
    assert!(window_title_owned(None, ""));
    // A different prefix is honoured, not the hardcoded "sw-".
    assert!(window_title_owned(Some("bench:"), "bench: run 3"));
    assert!(!window_title_owned(Some("bench:"), "sw-1"));
}

#[test]
fn window_policy_defaults_to_unrestricted() {
    // No [computer] section at all: no policy.
    let cfg: crate::config::ComputerConfig = toml::from_str("").unwrap();
    assert!(cfg.window_policy.is_none());
    let wm = WindowManager::from_config(&cfg);
    assert!(wm.policy().is_none());
    assert!(WindowManager::new().policy().is_none());

    // An empty [computer.window_policy] block restricts nothing, scales
    // nothing, and verifies post-move/resize geometry by default.
    let cfg: crate::config::ComputerConfig = toml::from_str("[window_policy]\n").unwrap();
    let p = cfg.window_policy.unwrap();
    assert_eq!(p, WindowPolicy::default());
    assert_eq!(p.request_scale, 1);
    assert!(p.owned_title_prefix.is_none());
    assert!(p.visible_region.is_none());
    assert!(p.verify_after_move);

    let opt_out: crate::config::ComputerConfig =
        toml::from_str("[window_policy]\nverify_after_move = false\n").unwrap();
    assert!(!opt_out.window_policy.unwrap().verify_after_move);
}

#[test]
fn documented_rule6_block_parses_to_the_rule6_policy() {
    // The exact block docs/configuration.md gives for the maintainer's
    // desktop (AGENTS.md Rule 6), parsed through the full Config.
    let toml_src = r#"
[computer.window_policy]
owned_title_prefix = "sw-"
visible_region = { x_min = 0, x_max = 7680, y_min = 768, y_max = 2928 }
request_scale = 2
verify_after_move = true
"#;
    let cfg: crate::config::Config = toml::from_str(toml_src).unwrap();
    assert_eq!(cfg.computer.window_policy, Some(rule6_policy()));
    let wm = WindowManager::from_config(&cfg.computer);
    assert_eq!(wm.policy(), Some(&rule6_policy()));

    // Typos are rejected rather than silently ignored.
    assert!(toml::from_str::<crate::config::ComputerConfig>(
        "[window_policy]\nowned_prefix = \"sw-\"\n"
    )
    .is_err());
}

#[test]
fn wmctrl_lg_geometry_is_extracted_for_the_target_id() {
    let listing = b"0x04600003  0 12345 1920 800 1200 800 hostname sw-1: study\n0x03200001  1 54321 3844 100 800 600 hostname Firefox\n";
    assert_eq!(
        window_geometry_from_wmctrl_lg(listing, 0x04600003),
        Some((1920, 800, 1200, 800))
    );
    assert_eq!(
        window_geometry_from_wmctrl_lg(listing, 0x03200001),
        Some((3844, 100, 800, 600))
    );
    assert_eq!(window_geometry_from_wmctrl_lg(listing, 0xdeadbeef), None);
    // Also works on `wmctrl -l -G` output without `-p` (8 columns)
    let no_pid_listing = b"0x04600003  0 1920 800 1200 800 workstation sw-1: study\n";
    assert_eq!(
        window_geometry_from_wmctrl_lg(no_pid_listing, 0x04600003),
        Some((1920, 800, 1200, 800))
    );
    // Malformed lines must not poison the scan for the target.
    let garbled =
        b"garbage\n0x1  1 2 3 4 5 6 host title\n0x04600003  0 1 100 800 900 600 host sw-1\n";
    assert_eq!(
        window_geometry_from_wmctrl_lg(garbled, 0x04600003),
        Some((100, 800, 900, 600))
    );
    assert_eq!(window_geometry_from_wmctrl_lg(b"", 1), None);
}

#[test]
fn wmctrl_column_parser_preserves_title_when_hostname_matches_hex_or_coords() {
    // Previously `line.find(hostname)` matched `"0"` at byte 0 of `"0x04600003"`
    // or `"a"` inside `"0x0a00001"`, corrupting the parsed window title and breaking
    // `owned_title_prefix = "sw-"`.
    let line = "0x04600003  0 12345 1920 800 1200 900 0 sw-study-1: cargo test";
    let parsed = parse_wmctrl_line_with_geom(line).expect("valid wmctrl -lGp line");
    assert_eq!(parsed.0, 0x04600003);
    assert_eq!(parsed.1, 1920);
    assert_eq!(parsed.2, 800);
    assert_eq!(parsed.3, 1200);
    assert_eq!(parsed.4, 900);
    assert_eq!(parsed.5, "0");
    assert_eq!(parsed.6, "sw-study-1: cargo test");
    assert!(window_title_owned(Some("sw-"), parsed.6));

    let no_geom = "0x0a000001  0 999 a Firefox — Mozilla";
    let parsed_no_geom = parse_wmctrl_line_no_geom(no_geom).expect("valid wmctrl -lp line");
    assert_eq!(parsed_no_geom.0, 0x0a000001);
    assert_eq!(parsed_no_geom.1, "a");
    assert_eq!(parsed_no_geom.2, "Firefox — Mozilla");
    assert!(!window_title_owned(Some("sw-"), parsed_no_geom.2));
}

#[test]
fn rollback_wmctrl_e_arg_scales_position_and_preserves_size() {
    assert_eq!(
        rollback_wmctrl_e_arg((1920, 800, 1400, 900), 2),
        "0,960,400,1400,900"
    );
    assert_eq!(
        rollback_wmctrl_e_arg((1920, 800, 1400, 900), 1),
        "0,1920,800,1400,900"
    );
}

#[test]
fn test_window_id_equality() {
    assert_eq!(WindowId(1), WindowId(1));
    assert_ne!(WindowId(1), WindowId(2));
}

#[test]
fn test_window_id_serde_roundtrip() {
    let id = WindowId(99);
    let json = serde_json::to_string(&id).unwrap();
    let parsed: WindowId = serde_json::from_str(&json).unwrap();
    assert_eq!(parsed, id);
}

#[test]
fn test_window_info() {
    let info = WindowInfo {
        id: WindowId(1),
        title: "Test Window".to_string(),
        app_name: "test-app".to_string(),
        x: 100,
        y: 200,
        width: 800,
        height: 600,
        is_focused: true,
        is_minimized: false,
    };
    assert!(info.is_focused);
    assert!(!info.is_minimized);
    assert_eq!(info.title, "Test Window");
    assert_eq!(info.app_name, "test-app");
    assert_eq!(info.x, 100);
    assert_eq!(info.y, 200);
    assert_eq!(info.width, 800);
    assert_eq!(info.height, 600);
}

#[test]
fn test_window_info_serde_roundtrip() {
    let info = WindowInfo {
        id: WindowId(5),
        title: "Firefox".to_string(),
        app_name: "firefox".to_string(),
        x: 0,
        y: 0,
        width: 1920,
        height: 1080,
        is_focused: false,
        is_minimized: true,
    };
    let json = serde_json::to_string(&info).unwrap();
    let parsed: WindowInfo = serde_json::from_str(&json).unwrap();
    assert_eq!(parsed.id, WindowId(5));
    assert_eq!(parsed.title, "Firefox");
    assert!(!parsed.is_focused);
    assert!(parsed.is_minimized);
}

#[test]
fn test_window_manager_default() {
    let _wm = WindowManager::default();
    let _ = format!("{:?}", "WindowManager created");
}

#[test]
fn test_macos_focus_args_pass_app_name_via_argv_without_source_interpolation() {
    let malicious = "Evil\"; do shell script \"id";
    let args = build_macos_focus_args(malicious);
    let sep = args
        .iter()
        .position(|a| a == "--")
        .expect("argv separator '--' present");
    for script_arg in &args[..sep] {
        assert!(
            !script_arg.contains("do shell script"),
            "app name must never be interpolated into AppleScript source: {args:?}"
        );
    }
    assert_eq!(args[sep + 1], malicious);
}

#[test]
fn test_display_server_detection() {
    // Test that detection runs without panicking
    let _server = DisplayServer::detect();
}

#[test]
fn test_display_server_equality() {
    assert_eq!(DisplayServer::X11, DisplayServer::X11);
    assert_eq!(DisplayServer::Wayland, DisplayServer::Wayland);
    assert_ne!(DisplayServer::X11, DisplayServer::Wayland);
    assert_ne!(DisplayServer::X11, DisplayServer::Unknown);
}

#[tokio::test]
async fn test_list_windows_does_not_panic() {
    let wm = WindowManager::new();
    // Should not panic regardless of platform; unsupported/headless platforms return Err honestly.
    let result = wm.list_windows().await;
    #[cfg(target_os = "windows")]
    let _ = result;
    #[cfg(target_os = "macos")]
    if let Err(err) = result {
        let msg = err.to_string();
        assert!(
            msg.contains("Accessibility permissions required") || msg.contains("osascript failed"),
            "macOS window listing error must name Accessibility or osascript failure: {msg}"
        );
    }
    #[cfg(target_os = "linux")]
    {
        if wm.display_server() == DisplayServer::Unknown {
            assert!(
                result
                    .unwrap_err()
                    .to_string()
                    .contains("unknown display server"),
                "headless Linux without DISPLAY/WAYLAND_DISPLAY must fail closed"
            );
        } else if let Err(err) = result {
            let msg = err.to_string();
            assert!(
                msg.contains("wmctrl") || msg.contains("xdotool") || msg.contains("Wayland"),
                "Linux tool failure must name failed backend: {msg}"
            );
        }
    }
    #[cfg(not(any(target_os = "macos", target_os = "linux", target_os = "windows")))]
    assert!(result
        .unwrap_err()
        .to_string()
        .contains("not supported on this platform"));
}

#[tokio::test]
async fn test_focus_window_does_not_panic() {
    let wm = WindowManager::new();
    // In headless environments this may fail but should not panic
    let _result = wm.focus_window(&WindowId(1)).await;
}

#[tokio::test]
async fn test_get_active_window_does_not_panic() {
    let wm = WindowManager::new();
    // In headless environments this will likely error but should not panic
    let _result = wm.get_active_window().await;
}

#[tokio::test]
async fn test_resize_window_does_not_panic() {
    // Policy-gated so a real desktop is never touched.
    let wm = WindowManager::with_policy(Some(rule6_policy()));
    let _result = wm.resize_window(&WindowId(1), 800, 600).await;
}

#[tokio::test]
async fn test_move_window_does_not_panic() {
    // Policy-gated so a real desktop is never touched.
    let wm = WindowManager::with_policy(Some(rule6_policy()));
    let _result = wm.move_window(&WindowId(1), 100, 100).await;
}

#[tokio::test]
async fn test_minimize_window_does_not_panic() {
    // Policy-gated so a real desktop is never touched.
    let wm = WindowManager::with_policy(Some(rule6_policy()));
    let _result = wm.minimize_window(&WindowId(1)).await;
}

#[tokio::test]
async fn test_close_window_does_not_panic() {
    // Policy-gated so a real desktop is never touched.
    let wm = WindowManager::with_policy(Some(rule6_policy()));
    let _result = wm.close_window(&WindowId(1)).await;
}

#[tokio::test]
async fn test_is_available_does_not_panic() {
    let wm = WindowManager::new();
    let _ = wm.is_available().await;
}

#[cfg(target_os = "linux")]
#[tokio::test]
async fn test_linux_list_windows_graceful() {
    // Headless Unknown display server must fail closed with an honest error, never silent Ok(vec![]).
    let headless_wm = WindowManager {
        display_server: DisplayServer::Unknown,
        policy: None,
    };
    let headless_err = headless_wm
        .list_windows()
        .await
        .expect_err("unknown display server must fail closed")
        .to_string();
    assert!(
        headless_err.contains("unknown display server"),
        "{headless_err}"
    );

    // Host detection must not panic; if headless or missing tools, errors honestly.
    let wm = WindowManager::new();
    let result = wm.list_windows().await;
    if wm.display_server() == DisplayServer::Unknown {
        assert!(result.is_err());
    }
}

#[cfg(target_os = "linux")]
#[tokio::test]
async fn test_linux_focus_window_graceful() {
    let wm = WindowManager::new();
    // Focus on a fake window ID - should fail gracefully, not panic
    let _result = wm.focus_window(&WindowId(999999)).await;
}

#[cfg(target_os = "linux")]
#[tokio::test]
async fn test_linux_get_active_window_graceful() {
    let wm = WindowManager::new();
    // In headless CI, this will error but should not panic
    let _result = wm.get_active_window().await;
}

#[cfg(target_os = "linux")]
#[tokio::test]
async fn test_linux_window_operations_graceful() {
    // Under the ownership policy: a fake id is never listed, so every
    // mutating op must be refused before any wmctrl/xdotool mutation runs.
    let wm = WindowManager::with_policy(Some(rule6_policy()));
    // These should all fail gracefully, not panic
    let _ = wm.resize_window(&WindowId(999999), 800, 600).await;
    let _ = wm.move_window(&WindowId(999999), 100, 100).await;
    let _ = wm.minimize_window(&WindowId(999999)).await;
    let _ = wm.close_window(&WindowId(999999)).await;
}

#[cfg(target_os = "linux")]
#[tokio::test]
async fn test_linux_policy_gates_every_mutating_op() {
    // One ownership gate for focus, move, resize, minimize and close alike
    // (AGENTS.md Rule 5 & Rule 6): an unlisted/unowned window is refused by each.
    let wm = WindowManager::with_policy(Some(rule6_policy()));
    let id = WindowId(0xdead_beef_u64);
    for result in [
        wm.focus_window(&id).await,
        wm.move_window(&id, 1920, 800).await,
        wm.resize_window(&id, 800, 600).await,
        wm.minimize_window(&id).await,
        wm.close_window(&id).await,
    ] {
        assert!(result.is_err(), "policy must refuse an unowned window");
    }
}

// macOS-specific tests for window ID mapping and script generation
#[cfg(target_os = "macos")]
mod macos {
    use super::*;

    #[test]
    fn test_window_id_to_app_mapping() {
        let wm = WindowManager::new();

        // Initially empty
        {
            let map = wm.window_id_to_app.lock().unwrap();
            assert!(map.is_empty());
        }

        // Insert some mappings
        {
            let mut map = wm.window_id_to_app.lock().unwrap();
            map.insert(WindowId(0), "Safari".to_string());
            map.insert(WindowId(1), "Terminal".to_string());
            map.insert(WindowId(2), "Code".to_string());
        }

        // Verify mappings
        {
            let map = wm.window_id_to_app.lock().unwrap();
            assert_eq!(map.get(&WindowId(0)), Some(&"Safari".to_string()));
            assert_eq!(map.get(&WindowId(1)), Some(&"Terminal".to_string()));
            assert_eq!(map.get(&WindowId(2)), Some(&"Code".to_string()));
            assert_eq!(map.get(&WindowId(999)), None);
        }
    }

    #[test]
    fn test_app_name_quoting_in_scripts() {
        let app_name = r#"My "App"; do shell script "id""#;
        let args = build_macos_focus_args(app_name);
        let sep = args.iter().position(|a| a == "--").unwrap();
        assert!(args[..sep].iter().all(|s| !s.contains("My \"App\"")));
        assert_eq!(args[sep + 1], app_name);
    }

    #[tokio::test]
    async fn test_focus_unknown_window_id_errors() {
        let wm = WindowManager::new();
        // Window ID not in map should return error
        let result = wm.focus_window(&WindowId(999)).await;
        assert!(result.is_err());
        let err = result.unwrap_err().to_string();
        assert!(err.contains("Unknown window ID"));
    }

    #[tokio::test]
    async fn test_focus_known_window_id_succeeds_in_test_mode() {
        let wm = WindowManager::new();
        {
            let mut map = wm.window_id_to_app.lock().unwrap();
            map.insert(WindowId(42), "Safari".to_string());
        }
        let result = wm.focus_window(&WindowId(42)).await;
        assert!(
            result.is_ok(),
            "focusing known window id must succeed via test stub without raising desktop windows"
        );
    }

    #[test]
    fn test_window_manager_creation_macos() {
        let wm = WindowManager::new();
        // Should create with empty mapping
        let map = wm.window_id_to_app.lock().unwrap();
        assert!(map.is_empty());
    }

    #[tokio::test]
    async fn test_macos_move_resize_minimize_close_honor_rule6_policy_and_test_stub() {
        let wm = WindowManager::with_policy(Some(rule6_policy()));
        {
            let mut map = wm.window_id_to_app.lock().unwrap();
            map.insert(WindowId(10), "Firefox".to_string());
            map.insert(WindowId(20), "sw-study-1".to_string());
        }

        // Unowned window refused across all mutating ops
        let unowned = WindowId(10);
        assert!(wm.focus_window(&unowned).await.is_err());
        assert!(wm.move_window(&unowned, 1920, 800).await.is_err());
        assert!(wm.resize_window(&unowned, 800, 600).await.is_err());
        assert!(wm.minimize_window(&unowned).await.is_err());
        assert!(wm.close_window(&unowned).await.is_err());

        // Out-of-region placement refused even for owned `sw-*` window
        let owned = WindowId(20);
        assert!(wm.move_window(&owned, 1920, 100).await.is_err());
        assert!(wm.resize_window(&owned, 9000, 600).await.is_err());
        assert!(wm.resize_window(&owned, 0, 600).await.is_err());

        // Owned, in-region ops succeed via #[cfg(test)] no-op stub without touching desktop
        assert!(wm.move_window(&owned, 1920, 800).await.is_ok());
        assert!(wm.resize_window(&owned, 1200, 800).await.is_ok());
        assert!(wm.minimize_window(&owned).await.is_ok());
        assert!(wm.close_window(&owned).await.is_ok());
    }

    #[tokio::test]
    async fn test_macos_mutating_ops_on_unknown_window_id_error_honestly() {
        let wm = WindowManager::new();
        let unknown = WindowId(999_999);
        for res in [
            wm.move_window(&unknown, 100, 100).await,
            wm.resize_window(&unknown, 800, 600).await,
            wm.minimize_window(&unknown).await,
            wm.close_window(&unknown).await,
        ] {
            let err = res.unwrap_err().to_string();
            assert!(err.contains("Unknown window ID"), "{err}");
        }
    }

    #[tokio::test]
    async fn test_macos_cross_instance_stable_window_id_and_stale_or_mismatched_pid_refusal() {
        struct ResetMockProcs;
        impl Drop for ResetMockProcs {
            fn drop(&mut self) {
                set_mock_live_macos_processes(None);
            }
        }
        let _guard = ResetMockProcs;

        // Tool call #1 publishes PID-encoded identity into the process-wide registry.
        let wid = register_macos_window_identity_for_test(MacosWindowIdentity {
            pid: 84_210,
            app_name: "Terminal".to_string(),
            window_title: "sw-study-term".to_string(),
            window_index: 1,
            x: 1920,
            y: 800,
            width: 1200,
            height: 800,
        });
        assert_eq!(wid, WindowId((84_210_u64 << 16) | 1));

        // Tool call #2 constructs a fresh WindowManager (empty per-instance cache)
        // after a new process appeared ahead of `Terminal` in enumeration order.
        let fresh_wm = WindowManager::with_policy(Some(rule6_policy()));
        assert!(fresh_wm.window_id_to_app.lock().unwrap().is_empty());
        set_mock_live_macos_processes(Some(vec![
            (11_000, "NewAppAheadInOrder".to_string()),
            (84_210, "Terminal".to_string()),
        ]));
        assert!(fresh_wm.focus_window(&wid).await.is_ok());
        assert!(fresh_wm.move_window(&wid, 1920, 800).await.is_ok());
        assert!(fresh_wm.resize_window(&wid, 1200, 800).await.is_ok());
        assert!(fresh_wm.minimize_window(&wid).await.is_ok());
        assert!(fresh_wm.close_window(&wid).await.is_ok());

        // If PID 84_210 exited or was recycled by a different app, every mutating op fails closed.
        for bad_live in [
            vec![(84_210, "DifferentApp".to_string())],
            vec![(11_000, "NewAppAheadInOrder".to_string())],
        ] {
            set_mock_live_macos_processes(Some(bad_live));
            for res in [
                fresh_wm.focus_window(&wid).await,
                fresh_wm.move_window(&wid, 1920, 800).await,
                fresh_wm.resize_window(&wid, 1200, 800).await,
                fresh_wm.minimize_window(&wid).await,
                fresh_wm.close_window(&wid).await,
            ] {
                let err = res
                    .expect_err("stale or mismatched PID must fail closed")
                    .to_string();
                assert!(
                    err.contains("stale or mismatched macOS window"),
                    "unexpected error: {err}"
                );
            }
        }
    }

    #[tokio::test]
    async fn test_macos_multi_window_per_pid_title_ownership_zorder_swap_and_geometry_bounds() {
        struct ResetMocks;
        impl Drop for ResetMocks {
            fn drop(&mut self) {
                set_mock_live_macos_processes(None);
                set_mock_live_macos_windows(None);
                set_mock_macos_landed_geometries(Vec::new());
            }
        }
        let _guard = ResetMocks;

        // Same PID (Terminal, pid=91_500) has two distinct windows (`win_idx = 1, 2`),
        // plus an app named `sw-fake-app` (pid=91_501) whose actual window title is unowned.
        let wid_owned = register_macos_window_identity_for_test(MacosWindowIdentity {
            pid: 91_500,
            app_name: "Terminal".to_string(),
            window_title: "sw-study-1".to_string(),
            window_index: 1,
            x: 6500,
            y: 2200,
            width: 1000,
            height: 600,
        });
        let wid_sibling_unowned = register_macos_window_identity_for_test(MacosWindowIdentity {
            pid: 91_500,
            app_name: "Terminal".to_string(),
            window_title: "Personal Chat".to_string(),
            window_index: 2,
            x: 100,
            y: 900,
            width: 900,
            height: 600,
        });
        let wid_fake_app_title = register_macos_window_identity_for_test(MacosWindowIdentity {
            pid: 91_501,
            app_name: "sw-fake-app".to_string(),
            window_title: "Untitled Document".to_string(),
            window_index: 1,
            x: 100,
            y: 900,
            width: 800,
            height: 600,
        });

        assert_ne!(wid_owned, wid_sibling_unowned);
        assert_eq!(wid_owned, WindowId((91_500_u64 << 16) | 1));
        assert_eq!(wid_sibling_unowned, WindowId((91_500_u64 << 16) | 2));

        set_mock_live_macos_windows(Some(vec![
            MockMacosLiveWindow {
                pid: 91_500,
                app_name: "Terminal".to_string(),
                window_index: 1,
                window_title: "sw-study-1".to_string(),
                x: 6500,
                y: 2200,
                width: 1000,
                height: 600,
            },
            MockMacosLiveWindow {
                pid: 91_500,
                app_name: "Terminal".to_string(),
                window_index: 2,
                window_title: "Personal Chat".to_string(),
                x: 100,
                y: 900,
                width: 900,
                height: 600,
            },
            MockMacosLiveWindow {
                pid: 91_501,
                app_name: "sw-fake-app".to_string(),
                window_index: 1,
                window_title: "Untitled Document".to_string(),
                x: 100,
                y: 900,
                width: 800,
                height: 600,
            },
        ]));

        let wm = WindowManager::with_policy(Some(rule6_policy()));

        // 1. Ownership enforces actual window_title, NOT app_name:
        //    sibling window 2 ("Personal Chat") and `sw-fake-app` ("Untitled Document") are refused.
        for unowned_id in [&wid_sibling_unowned, &wid_fake_app_title] {
            assert!(wm.focus_window(unowned_id).await.is_err());
            assert!(wm.move_window(unowned_id, 1000, 900).await.is_err());
            assert!(wm.resize_window(unowned_id, 800, 600).await.is_err());
            assert!(wm.minimize_window(unowned_id).await.is_err());
            assert!(wm.close_window(unowned_id).await.is_err());
        }

        // 2. Move visible-region check uses live `(cur_w=1000, cur_h=600)`, NOT `1x1`:
        //    top-left `(7000, 800)` is inside `0..7680`, but `7000 + 1000 = 8000 > 7680` -> refused!
        //    top-left `(1000, 2500)` is inside `768..2928`, but `2500 + 600 = 3100 > 2928` -> refused!
        assert!(wm.move_window(&wid_owned, 7000, 800).await.is_err());
        assert!(wm.move_window(&wid_owned, 1000, 2500).await.is_err());
        assert!(wm.move_window(&wid_owned, 6680, 2328).await.is_ok());

        // 3. Resize visible-region check uses live `(cur_x=6500, cur_y=2200)`, NOT `(x_min, y_min)`:
        //    `1500x600` fits at `(0, 768)`, but at `cur_x=6500`, `6500 + 1500 = 8000 > 7680` -> refused!
        //    `1000x900` fits at `(0, 768)`, but at `cur_y=2200`, `2200 + 900 = 3100 > 2928` -> refused!
        assert!(wm.resize_window(&wid_owned, 1500, 600).await.is_err());
        assert!(wm.resize_window(&wid_owned, 1000, 900).await.is_err());
        assert!(wm.resize_window(&wid_owned, 1100, 700).await.is_ok());

        // 4. Post-move and post-resize landed-frame verification refuses wayward landings.
        set_mock_macos_landed_geometries(vec![(7100, 800, 1000, 600)]);
        let bad_land_move = wm
            .move_window(&wid_owned, 2000, 900)
            .await
            .expect_err("wayward post-move landing outside visible_region must fail");
        assert!(bad_land_move.to_string().contains("landed at"));

        set_mock_macos_landed_geometries(vec![(6500, 2200, 1400, 600)]);
        let bad_land_resize = wm
            .resize_window(&wid_owned, 900, 500)
            .await
            .expect_err("wayward post-resize landing outside visible_region must fail");
        assert!(bad_land_resize.to_string().contains("landed at"));

        // 5. Z-order swap or window close: if `Personal Chat` becomes `window 1` (z-order swap),
        //    every action on `wid_owned` (`win_idx=1, expected="sw-study-1"`) fails closed!
        set_mock_live_macos_windows(Some(vec![
            MockMacosLiveWindow {
                pid: 91_500,
                app_name: "Terminal".to_string(),
                window_index: 1,
                window_title: "Personal Chat".to_string(),
                x: 100,
                y: 900,
                width: 900,
                height: 600,
            },
            MockMacosLiveWindow {
                pid: 91_500,
                app_name: "Terminal".to_string(),
                window_index: 2,
                window_title: "sw-study-1".to_string(),
                x: 6500,
                y: 2200,
                width: 1000,
                height: 600,
            },
        ]));
        for swapped_res in [
            wm.focus_window(&wid_owned).await,
            wm.move_window(&wid_owned, 1920, 800).await,
            wm.resize_window(&wid_owned, 800, 500).await,
            wm.minimize_window(&wid_owned).await,
            wm.close_window(&wid_owned).await,
        ] {
            let err = swapped_res
                .expect_err("z-order-swapped macOS window must fail closed")
                .to_string();
            assert!(
                err.contains("stale or mismatched macOS window"),
                "unexpected error: {err}"
            );
        }
    }
}

#[test]
fn test_validate_app_name_rejects_traversal_and_separators() {
    assert!(WindowManager::validate_app_name("").is_err());
    assert!(WindowManager::validate_app_name("   ").is_err());
    assert!(WindowManager::validate_app_name("../etc/passwd").is_err());
    assert!(WindowManager::validate_app_name("foo/bar").is_err());
    assert!(WindowManager::validate_app_name("foo\\bar").is_err());
    assert!(WindowManager::validate_app_name("foo\0bar").is_err());
    assert_eq!(
        WindowManager::validate_app_name("Safari").unwrap(),
        "Safari"
    );
}

#[tokio::test]
async fn test_launch_app_rejects_invalid_and_nonexistent_app() {
    let wm = WindowManager::new();
    let traversal_err = wm
        .launch_app("../../etc/passwd")
        .await
        .unwrap_err()
        .to_string();
    assert!(
        traversal_err.contains("Invalid application name"),
        "{traversal_err}"
    );

    let missing_err = wm
        .launch_app("SelfwareNonExistentTestApp_998877")
        .await
        .unwrap_err()
        .to_string();
    assert!(
        missing_err.contains("Failed to launch") || missing_err.contains("not found"),
        "{missing_err}"
    );
}

#[test]
fn wmctrl_lg_numeric_hostname_does_not_shift_geometry_columns() {
    // 8-column `wmctrl -l -G` output (no `-p`) with a numeric container/host ID `"12345"`:
    // previously `parts.len() >= 8` misinterpreted `(y, w, h, hostname)` as `(x, y, w, h)`.
    let lg_numeric_host = b"0x04600003  0 1920 800 1200 900 12345 sw-1\n";
    assert_eq!(
        window_geometry_from_wmctrl_lg(lg_numeric_host, 0x04600003),
        Some((1920, 800, 1200, 900))
    );

    // 9-column `wmctrl -l -G -p` output with numeric hostname `"0"`:
    let lgp_numeric_host = b"0x04600003  0 99999 1920 800 1200 900 0 sw-1\n";
    assert_eq!(
        window_geometry_from_wmctrl_lgp(lgp_numeric_host, 0x04600003),
        Some((1920, 800, 1200, 900))
    );
    assert_eq!(
        window_geometry_from_wmctrl_lg(lgp_numeric_host, 0x04600003),
        Some((1920, 800, 1200, 900))
    );
}

struct MockLinuxOps {
    windows: std::sync::Mutex<Vec<WindowInfo>>,
    maximized: std::sync::atomic::AtomicBool,
    unmaximized_geom: (i32, i32, u32, u32),
    verify_queue: std::sync::Mutex<std::collections::VecDeque<(i32, i32, u32, u32)>>,
    wmctrl_e_calls: std::sync::Mutex<Vec<String>>,
    restore_maximized_count: std::sync::atomic::AtomicUsize,
}

#[async_trait::async_trait]
impl LinuxWindowOps for MockLinuxOps {
    async fn list_windows(&self) -> Result<Vec<WindowInfo>> {
        Ok(self.windows.lock().unwrap().clone())
    }

    async fn is_window_maximized(&self, _id: u64) -> bool {
        self.maximized.load(std::sync::atomic::Ordering::SeqCst)
    }

    async fn clear_maximized(&self, _id: u64) {
        self.maximized
            .store(false, std::sync::atomic::Ordering::SeqCst);
    }

    async fn restore_maximized(&self, _id: u64) {
        self.maximized
            .store(true, std::sync::atomic::Ordering::SeqCst);
        self.restore_maximized_count
            .fetch_add(1, std::sync::atomic::Ordering::SeqCst);
    }

    async fn wmctrl_move_resize(&self, _id: u64, e_arg: &str) -> bool {
        self.wmctrl_e_calls.lock().unwrap().push(e_arg.to_string());
        true
    }

    async fn xdotool_move(&self, _id: u64, _x: i32, _y: i32) -> Result<()> {
        Ok(())
    }

    async fn xdotool_resize(&self, _id: u64, _width: u32, _height: u32) -> Result<()> {
        Ok(())
    }

    async fn verify_placement(&self, _id: u64) -> Result<Option<(i32, i32, u32, u32)>> {
        let mut q = self.verify_queue.lock().unwrap();
        if let Some(next) = q.pop_front() {
            return Ok(Some(next));
        }
        Ok(Some(self.unmaximized_geom))
    }

    async fn focus_raw(&self, _id: u64) -> Result<()> {
        Ok(())
    }

    async fn minimize_raw(&self, _id: u64) -> Result<()> {
        Ok(())
    }

    async fn close_raw(&self, _id: u64) -> Result<()> {
        Ok(())
    }

    async fn sleep_poll(&self) {}
}

#[tokio::test]
async fn linux_ops_ownership_gates_focus_move_resize_minimize_and_close() {
    let policy = rule6_policy();
    let ops = MockLinuxOps {
        windows: std::sync::Mutex::new(vec![
            WindowInfo {
                id: WindowId(0x10),
                title: "Firefox".to_string(),
                app_name: "firefox".to_string(),
                x: 1920,
                y: 800,
                width: 1200,
                height: 800,
                is_focused: false,
                is_minimized: false,
            },
            WindowInfo {
                id: WindowId(0x20),
                title: "sw-study-1".to_string(),
                app_name: "gnome-terminal".to_string(),
                x: 1920,
                y: 800,
                width: 1200,
                height: 800,
                is_focused: false,
                is_minimized: false,
            },
        ]),
        maximized: std::sync::atomic::AtomicBool::new(false),
        unmaximized_geom: (1920, 800, 1200, 800),
        verify_queue: std::sync::Mutex::new(std::collections::VecDeque::new()),
        wmctrl_e_calls: std::sync::Mutex::new(Vec::new()),
        restore_maximized_count: std::sync::atomic::AtomicUsize::new(0),
    };

    let unowned = WindowId(0x10);
    for res in [
        linux_focus_window_with_ops(Some(&policy), &ops, &unowned).await,
        linux_move_window_with_ops(Some(&policy), &ops, &unowned, 1920, 800).await,
        linux_resize_window_with_ops(Some(&policy), &ops, &unowned, 1000, 700).await,
        linux_minimize_window_with_ops(Some(&policy), &ops, &unowned).await,
        linux_close_window_with_ops(Some(&policy), &ops, &unowned).await,
    ] {
        assert!(res.is_err(), "unowned Firefox window must be rejected");
    }

    let owned = WindowId(0x20);
    assert!(linux_focus_window_with_ops(Some(&policy), &ops, &owned)
        .await
        .is_ok());
}

#[tokio::test]
async fn linux_move_unmaximizes_fullscreen_window_scales_mutter_and_settles_past_stale_frame() {
    let policy = rule6_policy();
    // Window starts maximized at (0, 768) 7680x2160; once unmaximized it is 1600x1000.
    // During post-move settlement:
    // - poll 0..1: unmaximize probe settles on (400, 800, 1600, 1000)
    // - poll 0 after move to (0, 768): stale out-of-region frame (0, 740, 1600, 1000) within 64px!
    // - poll 1 after move: settled inside region at (0, 768, 1600, 1000)
    let queue = std::collections::VecDeque::from([
        (400, 800, 1600, 1000),
        (400, 800, 1600, 1000),
        (1920, 740, 1600, 1000),
        (1920, 768, 1600, 1000),
    ]);
    let ops = MockLinuxOps {
        windows: std::sync::Mutex::new(vec![WindowInfo {
            id: WindowId(0x42),
            title: "sw-worker-1".to_string(),
            app_name: "kitty".to_string(),
            x: 0,
            y: 768,
            width: 7680,
            height: 2160,
            is_focused: true,
            is_minimized: false,
        }]),
        maximized: std::sync::atomic::AtomicBool::new(true),
        unmaximized_geom: (0, 768, 1600, 1000),
        verify_queue: std::sync::Mutex::new(queue),
        wmctrl_e_calls: std::sync::Mutex::new(Vec::new()),
        restore_maximized_count: std::sync::atomic::AtomicUsize::new(0),
    };

    linux_move_window_with_ops(Some(&policy), &ops, &WindowId(0x42), 1920, 768)
        .await
        .expect("maximized sw-* window must unmaximize, halve request_scale=2, and settle cleanly");

    assert!(!ops.maximized.load(std::sync::atomic::Ordering::SeqCst));
    let calls = ops.wmctrl_e_calls.lock().unwrap().clone();
    assert_eq!(calls, vec!["0,960,384,-1,-1"]);
}

#[tokio::test]
async fn linux_move_rolls_back_scaled_position_on_persistent_mutter_violation() {
    let policy = rule6_policy();
    // Mutter stubbornly reports y=0 (above visible y_min=768) across all settlement polls
    let mut bad_polls = std::collections::VecDeque::new();
    for _ in 0..8 {
        bad_polls.push_back((1920, 0, 1400, 900));
    }
    let ops = MockLinuxOps {
        windows: std::sync::Mutex::new(vec![WindowInfo {
            id: WindowId(0x77),
            title: "sw-study-2".to_string(),
            app_name: "alacritty".to_string(),
            x: 1920,
            y: 800,
            width: 1400,
            height: 900,
            is_focused: true,
            is_minimized: false,
        }]),
        maximized: std::sync::atomic::AtomicBool::new(true),
        unmaximized_geom: (1920, 0, 1400, 900),
        verify_queue: std::sync::Mutex::new(bad_polls),
        wmctrl_e_calls: std::sync::Mutex::new(Vec::new()),
        restore_maximized_count: std::sync::atomic::AtomicUsize::new(0),
    };

    let err = linux_move_window_with_ops(Some(&policy), &ops, &WindowId(0x77), 2400, 900)
        .await
        .unwrap_err()
        .to_string();
    assert!(err.contains("restored prior position"), "{err}");

    let calls = ops.wmctrl_e_calls.lock().unwrap().clone();
    assert_eq!(
        calls.last().map(String::as_str),
        Some("0,960,400,1400,900"),
        "rollback must halve (orig_x=1920, orig_y=800) to (960, 400) while keeping 1400x900"
    );
    assert_eq!(
        ops.restore_maximized_count
            .load(std::sync::atomic::Ordering::SeqCst),
        1
    );
}

#[tokio::test]
async fn linux_move_and_resize_reject_stale_unchanged_geometry_and_roll_back() {
    let policy = rule6_policy();
    // 1. Stale in-region pre-move coordinates `(1920, 800, 1200, 800)` repeated across
    //    all polls when moving to `(400, 900)` must NOT be accepted on poll_idx >= 1!
    let mut stale_move_polls = std::collections::VecDeque::new();
    for _ in 0..16 {
        stale_move_polls.push_back((1920, 800, 1200, 800));
    }
    let move_ops = MockLinuxOps {
        windows: std::sync::Mutex::new(vec![WindowInfo {
            id: WindowId(0x88),
            title: "sw-stale-move".to_string(),
            app_name: "kitty".to_string(),
            x: 1920,
            y: 800,
            width: 1200,
            height: 800,
            is_focused: true,
            is_minimized: false,
        }]),
        maximized: std::sync::atomic::AtomicBool::new(false),
        unmaximized_geom: (1920, 800, 1200, 800),
        verify_queue: std::sync::Mutex::new(stale_move_polls),
        wmctrl_e_calls: std::sync::Mutex::new(Vec::new()),
        restore_maximized_count: std::sync::atomic::AtomicUsize::new(0),
    };
    let move_err = linux_move_window_with_ops(Some(&policy), &move_ops, &WindowId(0x88), 400, 900)
        .await
        .expect_err("stale pre-move frame must fail verification and roll back");
    assert!(move_err.to_string().contains("restored prior position"));
    assert_eq!(
        move_ops
            .wmctrl_e_calls
            .lock()
            .unwrap()
            .last()
            .map(String::as_str),
        Some("0,960,400,1200,800")
    );

    // 2. Stale pre-resize dimensions `(1200, 800)` when `800x600` was requested must
    //    keep polling until deadline, fail, and roll back!
    let mut stale_resize_polls = std::collections::VecDeque::new();
    for _ in 0..8 {
        stale_resize_polls.push_back((1920, 800, 1200, 800));
    }
    let resize_ops = MockLinuxOps {
        windows: std::sync::Mutex::new(vec![WindowInfo {
            id: WindowId(0x89),
            title: "sw-stale-resize".to_string(),
            app_name: "kitty".to_string(),
            x: 1920,
            y: 800,
            width: 1200,
            height: 800,
            is_focused: true,
            is_minimized: false,
        }]),
        maximized: std::sync::atomic::AtomicBool::new(false),
        unmaximized_geom: (1920, 800, 1200, 800),
        verify_queue: std::sync::Mutex::new(stale_resize_polls),
        wmctrl_e_calls: std::sync::Mutex::new(Vec::new()),
        restore_maximized_count: std::sync::atomic::AtomicUsize::new(0),
    };
    let resize_err =
        linux_resize_window_with_ops(Some(&policy), &resize_ops, &WindowId(0x89), 800, 600)
            .await
            .expect_err("unchanged size after resize must fail verification and roll back");
    assert!(resize_err
        .to_string()
        .contains("did not reach requested size"));
    assert_eq!(
        resize_ops
            .wmctrl_e_calls
            .lock()
            .unwrap()
            .last()
            .map(String::as_str),
        Some("0,960,400,1200,800")
    );
}

#[test]
fn resolve_linux_window_listing_fails_closed_on_backend_or_display_errors_and_allows_empty_desktop()
{
    let x11_err = resolve_linux_window_listing(
        DisplayServer::X11,
        Some(Err(anyhow::anyhow!("wmctrl missing"))),
        Some(Err(anyhow::anyhow!("xdotool missing"))),
    )
    .expect_err("X11 with both wmctrl and xdotool failing must fail closed")
    .to_string();
    assert!(
        x11_err.contains("wmctrl") && x11_err.contains("xdotool"),
        "{x11_err}"
    );

    let x11_fallback_empty = resolve_linux_window_listing(
        DisplayServer::X11,
        Some(Err(anyhow::anyhow!("wmctrl missing"))),
        Some(Ok(Vec::new())),
    )
    .expect("real empty X11 desktop reported by xdotool must return Ok(empty)");
    assert!(x11_fallback_empty.is_empty());

    let wayland_err = resolve_linux_window_listing(
        DisplayServer::Wayland,
        Some(Err(anyhow::anyhow!("Cannot open display"))),
        None,
    )
    .expect_err("Wayland wmctrl failure must fail closed")
    .to_string();
    assert!(
        wayland_err.contains("Wayland") && wayland_err.contains("wmctrl"),
        "{wayland_err}"
    );

    let unknown_err = resolve_linux_window_listing(DisplayServer::Unknown, None, None)
        .expect_err("Unknown display server must fail closed")
        .to_string();
    assert!(
        unknown_err.contains("unknown display server"),
        "{unknown_err}"
    );
}

#[tokio::test]
async fn linux_move_waits_past_repeated_stale_maximized_polls_after_clear_maximized() {
    let policy = rule6_policy();
    // First two polls after `clear_maximized` still report the maximized 7680x2160 frame
    // 25ms apart; polls 2..=3 report the restored 1600x1000 frame; post-move settles at (1920, 768).
    let queue = std::collections::VecDeque::from([
        (0, 768, 7680, 2160),
        (0, 768, 7680, 2160),
        (400, 800, 1600, 1000),
        (400, 800, 1600, 1000),
        (1920, 768, 1600, 1000),
    ]);
    let ops = MockLinuxOps {
        windows: std::sync::Mutex::new(vec![WindowInfo {
            id: WindowId(0x91),
            title: "sw-unmax-slow".to_string(),
            app_name: "kitty".to_string(),
            x: 0,
            y: 768,
            width: 7680,
            height: 2160,
            is_focused: true,
            is_minimized: false,
        }]),
        maximized: std::sync::atomic::AtomicBool::new(true),
        unmaximized_geom: (1920, 768, 1600, 1000),
        verify_queue: std::sync::Mutex::new(queue),
        wmctrl_e_calls: std::sync::Mutex::new(Vec::new()),
        restore_maximized_count: std::sync::atomic::AtomicUsize::new(0),
    };

    linux_move_window_with_ops(Some(&policy), &ops, &WindowId(0x91), 1920, 768)
        .await
        .expect("two stale maximized polls must not be treated as restored size");
    assert_eq!(
        ops.restore_maximized_count
            .load(std::sync::atomic::Ordering::SeqCst),
        0
    );
}

#[tokio::test]
async fn default_window_policy_and_none_policy_verify_move_and_resize_by_default() {
    for policy_opt in [Some(WindowPolicy::default()), None] {
        let mut stale_polls = std::collections::VecDeque::new();
        for _ in 0..8 {
            stale_polls.push_back((100, 100, 1200, 800));
        }
        let ops = MockLinuxOps {
            windows: std::sync::Mutex::new(vec![WindowInfo {
                id: WindowId(0x92),
                title: "any-window".to_string(),
                app_name: "xterm".to_string(),
                x: 100,
                y: 100,
                width: 1200,
                height: 800,
                is_focused: true,
                is_minimized: false,
            }]),
            maximized: std::sync::atomic::AtomicBool::new(false),
            unmaximized_geom: (100, 100, 1200, 800),
            verify_queue: std::sync::Mutex::new(stale_polls),
            wmctrl_e_calls: std::sync::Mutex::new(Vec::new()),
            restore_maximized_count: std::sync::atomic::AtomicUsize::new(0),
        };

        let res =
            linux_move_window_with_ops(policy_opt.as_ref(), &ops, &WindowId(0x92), 900, 500).await;
        assert!(
            res.is_err(),
            "stale move must fail under default verification (policy={policy_opt:?})"
        );
    }
}

#[tokio::test]
async fn verify_after_move_false_never_reports_success_when_geometry_stays_put() {
    let no_verify_policy = WindowPolicy {
        verify_after_move: false,
        ..Default::default()
    };

    // 1. wmctrl exits 0 on move, but listed geometry never leaves (100, 100) -> must fail.
    let mut stale_move_polls = std::collections::VecDeque::new();
    for _ in 0..16 {
        stale_move_polls.push_back((100, 100, 1200, 800));
    }
    let move_ops = MockLinuxOps {
        windows: std::sync::Mutex::new(vec![WindowInfo {
            id: WindowId(0x95),
            title: "stuck-move".to_string(),
            app_name: "xterm".to_string(),
            x: 100,
            y: 100,
            width: 1200,
            height: 800,
            is_focused: true,
            is_minimized: false,
        }]),
        maximized: std::sync::atomic::AtomicBool::new(false),
        unmaximized_geom: (100, 100, 1200, 800),
        verify_queue: std::sync::Mutex::new(stale_move_polls),
        wmctrl_e_calls: std::sync::Mutex::new(Vec::new()),
        restore_maximized_count: std::sync::atomic::AtomicUsize::new(0),
    };
    assert!(
        linux_move_window_with_ops(
            Some(&no_verify_policy),
            &move_ops,
            &WindowId(0x95),
            900,
            500
        )
        .await
        .is_err(),
        "verify_after_move=false must not report move success when window geometry stays put"
    );

    // 2. wmctrl exits 0 on resize, but listed geometry stays 1200x800 instead of 800x600 -> must fail.
    let mut stale_resize_polls = std::collections::VecDeque::new();
    for _ in 0..16 {
        stale_resize_polls.push_back((100, 100, 1200, 800));
    }
    let resize_ops = MockLinuxOps {
        windows: std::sync::Mutex::new(vec![WindowInfo {
            id: WindowId(0x96),
            title: "stuck-resize".to_string(),
            app_name: "xterm".to_string(),
            x: 100,
            y: 100,
            width: 1200,
            height: 800,
            is_focused: true,
            is_minimized: false,
        }]),
        maximized: std::sync::atomic::AtomicBool::new(false),
        unmaximized_geom: (100, 100, 1200, 800),
        verify_queue: std::sync::Mutex::new(stale_resize_polls),
        wmctrl_e_calls: std::sync::Mutex::new(Vec::new()),
        restore_maximized_count: std::sync::atomic::AtomicUsize::new(0),
    };
    assert!(
        linux_resize_window_with_ops(
            Some(&no_verify_policy),
            &resize_ops,
            &WindowId(0x96),
            800,
            600,
        )
        .await
        .is_err(),
        "verify_after_move=false must not report resize success when window size stays put"
    );

    // 3. xdotool fallback exits 0 on move, but listed geometry stays put -> must fail.
    let mut xdo_stale = std::collections::VecDeque::new();
    for _ in 0..16 {
        xdo_stale.push_back((100, 100, 1200, 800));
    }
    let xdo_ops = MockLinuxOps {
        windows: std::sync::Mutex::new(vec![WindowInfo {
            id: WindowId(0x97),
            title: "stuck-xdo".to_string(),
            app_name: "xterm".to_string(),
            x: 100,
            y: 100,
            width: 1200,
            height: 800,
            is_focused: true,
            is_minimized: false,
        }]),
        maximized: std::sync::atomic::AtomicBool::new(false),
        unmaximized_geom: (100, 100, 1200, 800),
        verify_queue: std::sync::Mutex::new(xdo_stale),
        wmctrl_e_calls: std::sync::Mutex::new(Vec::new()),
        restore_maximized_count: std::sync::atomic::AtomicUsize::new(0),
    };
    assert!(
        linux_move_window_xdotool_with_ops(
            Some(&no_verify_policy),
            &xdo_ops,
            &WindowId(0x97),
            900,
            500,
            Some((100, 100, 1200, 800)),
            false,
            1,
        )
        .await
        .is_err(),
        "xdotool fallback must also verify post-move geometry when verify_after_move=false"
    );

    // 4. When geometry actually reaches the requested position, verify_after_move=false succeeds.
    let ok_ops = MockLinuxOps {
        windows: std::sync::Mutex::new(vec![WindowInfo {
            id: WindowId(0x98),
            title: "moved-ok".to_string(),
            app_name: "xterm".to_string(),
            x: 100,
            y: 100,
            width: 1200,
            height: 800,
            is_focused: true,
            is_minimized: false,
        }]),
        maximized: std::sync::atomic::AtomicBool::new(false),
        unmaximized_geom: (900, 500, 1200, 800),
        verify_queue: std::sync::Mutex::new(std::collections::VecDeque::from([(
            900, 500, 1200, 800,
        )])),
        wmctrl_e_calls: std::sync::Mutex::new(Vec::new()),
        restore_maximized_count: std::sync::atomic::AtomicUsize::new(0),
    };
    linux_move_window_with_ops(Some(&no_verify_policy), &ok_ops, &WindowId(0x98), 900, 500)
        .await
        .expect("verified post-move frame at (900, 500) must succeed");
}

#[test]
fn macos_and_windows_window_builders_prevent_injection_and_parse_json() {
    let evil = "Evil\"; do shell script \"id";
    for args in [
        build_macos_move_args(evil, 100, 200),
        build_macos_resize_args(evil, 800, 600),
        build_macos_minimize_args(evil),
        build_macos_close_args(evil),
    ] {
        let sep = args.iter().position(|a| a == "--").expect("argv separator");
        assert!(
            !args[..sep].iter().any(|s| s.contains("do shell script")),
            "app name must never enter AppleScript source: {args:?}"
        );
        assert_eq!(args[sep + 1], evil);
    }

    let evil_title = "sw-1\"; do shell script \"whoami";
    let ident = MacosWindowIdentity {
        pid: 4242,
        app_name: evil.to_string(),
        window_title: evil_title.to_string(),
        window_index: 2,
        x: 500,
        y: 800,
        width: 1200,
        height: 700,
    };
    assert_eq!(
        (ident.x, ident.y, ident.width, ident.height),
        (500, 800, 1200, 700)
    );
    assert_eq!(
        encode_macos_window_id(4242, 1),
        WindowId((4242_u64 << 16) | 1)
    );
    assert_eq!(
        encode_macos_window_id(4242, 2),
        WindowId((4242_u64 << 16) | 2)
    );
    let list_proc_args = build_macos_list_process_windows_args(4242, evil);
    let list_sep = list_proc_args
        .iter()
        .position(|a| a == "--")
        .expect("argv separator");
    assert!(!list_proc_args[..list_sep]
        .iter()
        .any(|s| s.contains("do shell script")));
    assert_eq!(list_proc_args[list_sep + 1], "4242");
    assert_eq!(list_proc_args[list_sep + 2], evil);

    assert_eq!(
        parse_macos_geometry_tsv("1920\t800\t1200\t900\n"),
        Some((1920, 800, 1200, 900))
    );
    assert_eq!(parse_macos_geometry_tsv("invalid"), None);

    let parsed_wins = parse_macos_process_windows(
        "1\t1920\t800\t1200\t900\tfalse\tsw-1: study\n2\t100\t900\t800\t600\ttrue\t\n3\t200\t950\t700\t500\tfalse\tmissing value\n",
    );
    assert_eq!(parsed_wins.len(), 3);
    assert_eq!(parsed_wins[0].window_index, 1);
    assert_eq!(
        (
            parsed_wins[0].x,
            parsed_wins[0].y,
            parsed_wins[0].width,
            parsed_wins[0].height
        ),
        (1920, 800, 1200, 900)
    );
    assert_eq!(parsed_wins[0].window_title, "sw-1: study");
    assert!(!parsed_wins[0].is_minimized);
    assert_eq!(parsed_wins[1].window_index, 2);
    assert_eq!(parsed_wins[1].window_title, "");
    assert!(parsed_wins[1].is_minimized);
    assert_eq!(parsed_wins[2].window_index, 3);
    assert_eq!(parsed_wins[2].window_title, "");

    let r6 = rule6_region();
    assert!(validate_macos_move_precheck(&WindowId(1), &r6, 7000, 800, 1200, 800).is_err());
    assert!(validate_macos_move_precheck(&WindowId(1), &r6, 6400, 800, 1200, 800).is_ok());
    assert!(validate_macos_resize_precheck(&WindowId(1), &r6, 6500, 800, 1500, 800).is_err());
    assert!(validate_macos_resize_precheck(&WindowId(1), &r6, 6500, 800, 1100, 800).is_ok());
    assert!(
        validate_macos_landed_geometry(&WindowId(1), &r6, (7000, 800, 1200, 800), "move").is_err()
    );

    assert_eq!(
        parse_macos_visible_processes("101\tFinder\n4242\tApp, With, Commas\n"),
        vec![
            (101, "Finder".to_string()),
            (4242, "App, With, Commas".to_string()),
        ]
    );
    for id_args in [
        build_macos_verify_identity_args(&ident),
        build_macos_focus_identity_args(&ident),
        build_macos_move_identity_args(&ident, 100, 200),
        build_macos_resize_identity_args(&ident, 800, 600),
        build_macos_minimize_identity_args(&ident),
        build_macos_close_identity_args(&ident),
    ] {
        let sep = id_args
            .iter()
            .position(|a| a == "--")
            .expect("argv separator");
        assert!(
            !id_args[..sep].iter().any(|s| s.contains("do shell script")),
            "app name and window title must never enter PID-pinned AppleScript source: {id_args:?}"
        );
        assert_eq!(id_args[sep + 1], "4242");
        assert_eq!(id_args[sep + 2], evil);
        assert_eq!(id_args[sep + 3], "2");
        assert_eq!(id_args[sep + 4], evil_title);
    }

    let single_obj = r#"{"id":101,"title":"Notepad","app_name":"notepad","x":10,"y":20,"width":640,"height":480,"is_focused":true,"is_minimized":false}"#;
    let parsed = parse_windows_window_list_json(single_obj).unwrap();
    assert_eq!(parsed.len(), 1);
    assert_eq!(parsed[0].id, WindowId(101));
    assert_eq!(parsed[0].title, "Notepad");
    assert!(parse_windows_window_list_json("").unwrap().is_empty());

    let (prog, ps_args, envs) =
        build_windows_window_action_spec(&WindowId(101), "move", Some((300, 400)), None);
    assert_eq!(prog, "powershell.exe");
    assert!(!ps_args[3].contains("300"));
    assert!(envs.contains(&("SELFWARE_WIN_HWND", "101".to_string())));
    assert!(envs.contains(&("SELFWARE_WIN_X", "300".to_string())));
}
