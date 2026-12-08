//! Keyboard control for desktop automation.
//!
//! Provides programmatic typing, key presses, and key combinations.
//! On Linux, uses xdotool for actual input. When running under WSL2 without
//! xdotool, falls back to PowerShell `SendKeys` via `powershell.exe`.
//! On macOS, typing goes through `osascript` (System Events); key presses and
//! combos return an explicit "not supported" error rather than silently
//! succeeding without performing the action.

#[cfg(all(any(target_os = "linux", target_os = "macos"), not(test)))]
use anyhow::Context;
use anyhow::{bail, Result};

use std::sync::OnceLock;
use tracing::debug;
#[cfg(target_os = "linux")]
use tracing::warn;

#[cfg(target_os = "linux")]
use super::xdotool::run_xdotool;
use super::xdotool::{can_use_wsl_powershell, xdotool_available};
use super::{is_blocked_combo, ActionRateLimiter, TypingProfile};

/// Backend used for keyboard input.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub(crate) enum KeyboardBackend {
    Xdotool,
    WindowsWsl,
}

impl KeyboardBackend {
    #[allow(dead_code)]
    pub(crate) fn doctor_name(self) -> &'static str {
        match self {
            Self::Xdotool => "xdotool",
            Self::WindowsWsl => "windows_wsl",
        }
    }

    #[allow(dead_code)]
    pub(crate) fn doctor_message(self) -> &'static str {
        match self {
            Self::Xdotool => "Keyboard control available via xdotool",
            Self::WindowsWsl => "Keyboard control available via Windows fallback (WSL)",
        }
    }
}

/// Detect the keyboard backend once and cache it.
fn detect_backend() -> Option<KeyboardBackend> {
    static BACKEND: OnceLock<Option<KeyboardBackend>> = OnceLock::new();
    *BACKEND.get_or_init(|| {
        if xdotool_available() {
            Some(KeyboardBackend::Xdotool)
        } else if can_use_wsl_powershell() {
            Some(KeyboardBackend::WindowsWsl)
        } else {
            None
        }
    })
}

/// Return the available keyboard backend (public for doctor checks).
#[allow(dead_code)]
pub(crate) fn available_backend() -> Option<KeyboardBackend> {
    detect_backend()
}

/// Keyboard controller with rate limiting, typing profiles, and held-modifier tracking.
pub struct KeyboardController {
    rate_limiter: ActionRateLimiter,
    typing_profile: TypingProfile,
    held_modifiers: std::sync::Mutex<std::collections::HashSet<String>>,
}

/// Map common key names to xdotool key names.
fn map_key_name(key: &str) -> &str {
    match key.to_lowercase().as_str() {
        "enter" | "return" | "kp_enter" => "Return",
        "tab" => "Tab",
        "escape" | "esc" => "Escape",
        "backspace" => "BackSpace",
        "delete" | "del" | "kp_delete" => "Delete",
        "space" => "space",
        "up" => "Up",
        "down" => "Down",
        "left" => "Left",
        "right" => "Right",
        "home" => "Home",
        "end" => "End",
        "pageup" | "page_up" => "Prior",
        "pagedown" | "page_down" => "Next",
        "insert" => "Insert",
        "f1" => "F1",
        "f2" => "F2",
        "f3" => "F3",
        "f4" => "F4",
        "f5" => "F5",
        "f6" => "F6",
        "f7" => "F7",
        "f8" => "F8",
        "f9" => "F9",
        "f10" => "F10",
        "f11" => "F11",
        "f12" => "F12",
        "shift" | "shift_l" | "shift_r" | "lshift" | "rshift" => "shift",
        "ctrl" | "control" | "ctl" | "control_l" | "control_r" | "lctrl" | "rctrl" => "ctrl",
        "alt" | "option" | "opt" | "alt_l" | "alt_r" | "meta_l" | "meta_r" | "mod1" | "lalt"
        | "ralt" => "alt",
        "super" | "meta" | "cmd" | "command" | "win" | "super_l" | "super_r" | "mod4" => "super",
        _ => key,
    }
}

/// Build the xdotool key string for a combo like "ctrl+shift+t".
fn build_xdotool_combo(combo: &str) -> String {
    combo
        .split('+')
        .map(|part| map_key_name(part.trim()))
        .collect::<Vec<_>>()
        .join("+")
}

/// Build the command args for an xdotool invocation.
/// Returns (program, args) tuple for testability.
#[allow(dead_code)]
fn build_xdotool_type_cmd(text: &str) -> (&'static str, Vec<String>) {
    (
        "xdotool",
        vec![
            "type".to_string(),
            "--clearmodifiers".to_string(),
            "--".to_string(),
            text.to_string(),
        ],
    )
}

#[allow(dead_code)]
fn build_xdotool_key_cmd(key: &str) -> (&'static str, Vec<String>) {
    ("xdotool", vec!["key".to_string(), key.to_string()])
}

#[allow(dead_code)]
fn build_xdotool_keydown_cmd(key: &str) -> (&'static str, Vec<String>) {
    ("xdotool", vec!["keydown".to_string(), key.to_string()])
}

#[allow(dead_code)]
fn build_xdotool_keyup_cmd(key: &str) -> (&'static str, Vec<String>) {
    ("xdotool", vec!["keyup".to_string(), key.to_string()])
}

/// Map a key name to the PowerShell `SendKeys` notation.
#[allow(dead_code)]
fn map_key_to_sendkeys(key: &str) -> String {
    match key.to_lowercase().as_str() {
        "enter" | "return" => "{ENTER}".to_string(),
        "tab" => "{TAB}".to_string(),
        "escape" | "esc" => "{ESC}".to_string(),
        "backspace" => "{BACKSPACE}".to_string(),
        "delete" | "del" => "{DELETE}".to_string(),
        "space" => " ".to_string(),
        "up" => "{UP}".to_string(),
        "down" => "{DOWN}".to_string(),
        "left" => "{LEFT}".to_string(),
        "right" => "{RIGHT}".to_string(),
        "home" => "{HOME}".to_string(),
        "end" => "{END}".to_string(),
        "pageup" | "page_up" | "prior" => "{PGUP}".to_string(),
        "pagedown" | "page_down" | "next" => "{PGDN}".to_string(),
        "insert" => "{INSERT}".to_string(),
        "f1" => "{F1}".to_string(),
        "f2" => "{F2}".to_string(),
        "f3" => "{F3}".to_string(),
        "f4" => "{F4}".to_string(),
        "f5" => "{F5}".to_string(),
        "f6" => "{F6}".to_string(),
        "f7" => "{F7}".to_string(),
        "f8" => "{F8}".to_string(),
        "f9" => "{F9}".to_string(),
        "f10" => "{F10}".to_string(),
        "f11" => "{F11}".to_string(),
        "f12" => "{F12}".to_string(),
        // Single printable characters go through as-is but must be escaped
        // if they are special SendKeys characters.
        other => escape_sendkeys_char(other),
    }
}

/// Escape characters that have special meaning in SendKeys.
#[allow(dead_code)]
fn escape_sendkeys_char(s: &str) -> String {
    let mut out = String::with_capacity(s.len() + 4);
    for ch in s.chars() {
        match ch {
            '+' | '^' | '%' | '~' | '(' | ')' | '{' | '}' | '[' | ']' => {
                out.push('{');
                out.push(ch);
                out.push('}');
            }
            _ => out.push(ch),
        }
    }
    out
}

/// Escape text for SendKeys (batch of printable characters).
#[allow(dead_code)]
fn escape_sendkeys_text(text: &str) -> String {
    let mut out = String::with_capacity(text.len() + 16);
    for ch in text.chars() {
        match ch {
            '+' | '^' | '%' | '~' | '(' | ')' | '{' | '}' | '[' | ']' => {
                out.push('{');
                out.push(ch);
                out.push('}');
            }
            '\n' => out.push_str("{ENTER}"),
            '\t' => out.push_str("{TAB}"),
            _ => out.push(ch),
        }
    }
    out
}

/// Build a PowerShell SendKeys combo string from "ctrl+shift+t" style input.
/// SendKeys modifiers: ^ = Ctrl, % = Alt, + = Shift.
#[allow(dead_code)]
fn build_sendkeys_combo(combo: &str) -> String {
    let mut prefix = String::new();
    let mut key_part = String::new();

    for part in combo.split('+') {
        let trimmed = part.trim();
        match trimmed.to_lowercase().as_str() {
            "ctrl" | "control" => prefix.push('^'),
            "alt" => prefix.push('%'),
            "shift" => prefix.push('+'),
            "super" | "meta" | "cmd" | "command" => prefix.push('^'), // best-effort: map super to ctrl on Windows
            _ => key_part = map_key_to_sendkeys(trimmed),
        }
    }

    format!("{}{}", prefix, key_part)
}

/// Run a PowerShell SendKeys command via powershell.exe.
#[cfg(all(target_os = "linux", not(test)))]
async fn run_powershell_sendkeys(sendkeys_sequence: &str) -> Result<()> {
    use tokio::process::Command;

    let script = format!(
        "Add-Type -AssemblyName System.Windows.Forms; [System.Windows.Forms.SendKeys]::SendWait('{}')",
        sendkeys_sequence.replace('\'', "''")
    );

    let mut cmd = Command::new("powershell.exe");
    crate::safety::process_env::sanitize_command_env_preserve(&mut cmd, super::SESSION_ENV_VARS);
    let output = cmd
        .args(["-NoProfile", "-Command", &script])
        .output()
        .await
        .context("Failed to execute powershell.exe for keyboard input")?;

    if !output.status.success() {
        let stderr = String::from_utf8_lossy(&output.stderr);
        bail!(
            "PowerShell SendKeys failed (exit {}): {}",
            output.status,
            stderr.trim()
        );
    }

    Ok(())
}

/// No-op PowerShell stub for tests.
#[cfg(all(target_os = "linux", test))]
async fn run_powershell_sendkeys(_sendkeys_sequence: &str) -> Result<()> {
    Ok(())
}

/// Build `osascript` argv that passes `text` as data (`item 1 of argv`) rather
/// than interpolating untrusted characters into AppleScript source.
#[cfg(any(target_os = "macos", test))]
pub(crate) fn build_macos_keystroke_args(text: &str) -> Vec<String> {
    vec![
        "-e".to_string(),
        "on run argv".to_string(),
        "-e".to_string(),
        "tell application \"System Events\" to keystroke (item 1 of argv)".to_string(),
        "-e".to_string(),
        "end run".to_string(),
        "--".to_string(),
        text.to_string(),
    ]
}

/// Run an AppleScript `keystroke` invocation via `osascript` `on run argv`.
#[cfg(all(target_os = "macos", not(test)))]
async fn run_macos_keystroke(text: &str) -> Result<()> {
    let mut cmd = tokio::process::Command::new("osascript");
    crate::safety::process_env::sanitize_command_env_preserve(&mut cmd, super::SESSION_ENV_VARS);
    let args = build_macos_keystroke_args(text);
    let output = cmd
        .args(&args)
        .output()
        .await
        .context("failed to run osascript for macOS keyboard typing")?;
    if !output.status.success() {
        let stderr = String::from_utf8_lossy(&output.stderr);
        bail!(
            "macOS keyboard typing via System Events failed (exit {}): {} — grant Accessibility permissions to the terminal app",
            output.status,
            stderr.trim()
        );
    }
    Ok(())
}

/// No-op osascript stub for tests.
///
/// Without this, `cargo test` on macOS really types the test strings
/// ("hello world", "hi", 10,000 × "x") into whichever window is focused.
#[cfg(all(target_os = "macos", test))]
async fn run_macos_keystroke(text: &str) -> Result<()> {
    let _ = build_macos_keystroke_args(text);
    Ok(())
}

impl KeyboardController {
    pub fn new() -> Self {
        Self {
            rate_limiter: ActionRateLimiter::default(),
            typing_profile: TypingProfile::default(),
            held_modifiers: std::sync::Mutex::new(std::collections::HashSet::new()),
        }
    }

    fn ensure_chord_allowed(&self, raw: &str, kind: &str) -> Result<Vec<String>> {
        if is_blocked_combo(raw) {
            bail!(
                "{} '{}' is blocked for safety. Blocked combos cannot be executed.",
                kind,
                raw
            );
        }
        let mut tokens: Vec<String> = raw
            .split('+')
            .map(super::normalize_key_token)
            .filter(|t| !t.is_empty())
            .collect();
        let held = self
            .held_modifiers
            .lock()
            .unwrap_or_else(|e| e.into_inner());
        if !held.is_empty() {
            let mut combined = tokens.clone();
            combined.extend(held.iter().cloned());
            if super::is_blocked_normalized_tokens(&combined) {
                bail!(
                    "{} '{}' combined with held modifier(s) is blocked for safety. Blocked combos cannot be executed.",
                    kind,
                    raw
                );
            }
        }
        drop(held);
        tokens.retain(|t| super::is_modifier_token(t));
        Ok(tokens)
    }

    #[cfg(test)]
    pub(crate) fn simulate_held_modifier_for_test(&self, modifier: &str) {
        let norm = super::normalize_key_token(modifier);
        if super::is_modifier_token(&norm) {
            self.held_modifiers
                .lock()
                .unwrap_or_else(|e| e.into_inner())
                .insert(norm);
        }
    }

    #[cfg(test)]
    pub(crate) fn clear_held_modifier_for_test(&self, modifier: &str) {
        let norm = super::normalize_key_token(modifier);
        self.held_modifiers
            .lock()
            .unwrap_or_else(|e| e.into_inner())
            .remove(&norm);
    }

    pub fn with_typing_profile(mut self, profile: TypingProfile) -> Self {
        self.typing_profile = profile;
        self
    }

    /// Type a string character by character.
    pub async fn type_text(&self, text: &str) -> Result<()> {
        if !self.rate_limiter.check() {
            bail!("Keyboard action rate limit exceeded");
        }

        // Validate text length to prevent abuse
        if text.len() > 10_000 {
            bail!(
                "Text too long for keyboard typing ({} chars, max 10000)",
                text.len()
            );
        }

        debug!("Keyboard type: {} chars", text.len());

        #[cfg(target_os = "linux")]
        {
            if text.is_empty() {
                return Ok(());
            }

            let backend = detect_backend();

            if self.typing_profile.base_delay_ms > 0 {
                // Human-like typing: type char by char with delays
                for ch in text.chars() {
                    let delay = self.typing_profile.base_delay_ms;
                    let char_str = ch.to_string();
                    match backend {
                        Some(KeyboardBackend::Xdotool) | None => {
                            let (_, args) = build_xdotool_type_cmd(&char_str);
                            run_xdotool(&args).await?;
                        }
                        Some(KeyboardBackend::WindowsWsl) => {
                            let escaped = escape_sendkeys_text(&char_str);
                            run_powershell_sendkeys(&escaped).await?;
                        }
                    }
                    tokio::time::sleep(std::time::Duration::from_millis(delay)).await;
                }
            } else {
                // Instant typing
                match backend {
                    Some(KeyboardBackend::Xdotool) | None => {
                        let (_, args) = build_xdotool_type_cmd(text);
                        run_xdotool(&args).await?;
                    }
                    Some(KeyboardBackend::WindowsWsl) => {
                        let escaped = escape_sendkeys_text(text);
                        run_powershell_sendkeys(&escaped).await?;
                    }
                }
            }
        }

        #[cfg(target_os = "macos")]
        {
            if !text.is_empty() {
                run_macos_keystroke(text).await?;
            }
        }

        #[cfg(not(any(target_os = "linux", target_os = "macos")))]
        {
            if !text.is_empty() {
                // Never silently succeed without typing anything.
                bail!("keyboard type_text is not supported on this platform");
            }
        }

        Ok(())
    }

    /// Press a single key.
    pub async fn press_key(&self, key: &str) -> Result<()> {
        if !self.rate_limiter.check() {
            bail!("Keyboard action rate limit exceeded");
        }

        self.ensure_chord_allowed(key, "Key")?;

        let mapped = map_key_name(key);
        debug!("Key press: {} (mapped: {})", key, mapped);

        #[cfg(target_os = "linux")]
        {
            match detect_backend() {
                Some(KeyboardBackend::Xdotool) | None => {
                    let (_, args) = build_xdotool_key_cmd(mapped);
                    run_xdotool(&args).await?;
                }
                Some(KeyboardBackend::WindowsWsl) => {
                    let sendkeys = map_key_to_sendkeys(key);
                    run_powershell_sendkeys(&sendkeys).await?;
                }
            }
        }

        #[cfg(target_os = "macos")]
        {
            // No key-name → macOS key-code mapping is implemented; never
            // silently succeed without pressing anything.
            bail!(
                "keyboard press_key('{}') is not supported on macOS: no key-code backend implemented (requires Accessibility permissions)",
                key
            );
        }

        #[cfg(not(any(target_os = "linux", target_os = "macos")))]
        {
            bail!("keyboard press_key is not supported on this platform");
        }

        #[cfg(target_os = "linux")]
        Ok(())
    }

    /// Execute a key combination (e.g., "ctrl+c", "cmd+v").
    pub async fn key_combo(&self, combo: &str) -> Result<()> {
        if !self.rate_limiter.check() {
            bail!("Keyboard action rate limit exceeded");
        }

        // Safety check for dangerous combos (including any held modifiers)
        self.ensure_chord_allowed(combo, "Key combo")?;

        let xdotool_combo = build_xdotool_combo(combo);
        debug!("Key combo: {} (xdotool: {})", combo, xdotool_combo);

        #[cfg(target_os = "linux")]
        {
            match detect_backend() {
                Some(KeyboardBackend::Xdotool) | None => {
                    let (_, args) = build_xdotool_key_cmd(&xdotool_combo);
                    run_xdotool(&args).await?;
                }
                Some(KeyboardBackend::WindowsWsl) => {
                    let sendkeys = build_sendkeys_combo(combo);
                    debug!("Key combo via SendKeys: {}", sendkeys);
                    run_powershell_sendkeys(&sendkeys).await?;
                }
            }
        }

        #[cfg(target_os = "macos")]
        {
            bail!(
                "keyboard key_combo('{}') is not supported on macOS: no key-code backend implemented (requires Accessibility permissions)",
                combo
            );
        }

        #[cfg(not(any(target_os = "linux", target_os = "macos")))]
        {
            bail!("keyboard key_combo is not supported on this platform");
        }

        #[cfg(target_os = "linux")]
        Ok(())
    }

    /// Press and hold a key.
    pub async fn key_down(&self, key: &str) -> Result<()> {
        if !self.rate_limiter.check() {
            bail!("Keyboard action rate limit exceeded");
        }

        let new_modifiers = self.ensure_chord_allowed(key, "Key")?;

        let mapped = map_key_name(key);
        debug!("Key down: {} (mapped: {})", key, mapped);

        #[cfg(target_os = "linux")]
        {
            match detect_backend() {
                Some(KeyboardBackend::Xdotool) | None => {
                    let (_, args) = build_xdotool_keydown_cmd(mapped);
                    run_xdotool(&args).await?;
                }
                Some(KeyboardBackend::WindowsWsl) => {
                    bail!(
                        "keyboard key_down('{}') is not supported on WSL: PowerShell SendKeys has no key-hold semantics",
                        key
                    );
                }
            }
            if !new_modifiers.is_empty() {
                let mut held = self
                    .held_modifiers
                    .lock()
                    .unwrap_or_else(|e| e.into_inner());
                held.extend(new_modifiers);
            }
            Ok(())
        }

        #[cfg(target_os = "macos")]
        {
            let _ = new_modifiers;
            bail!(
                "keyboard key_down('{}') is not supported on macOS: no key-code backend implemented (requires Accessibility permissions)",
                key
            );
        }

        #[cfg(not(any(target_os = "linux", target_os = "macos")))]
        {
            let _ = new_modifiers;
            bail!("keyboard key_down is not supported on this platform");
        }
    }

    /// Release a held key.
    pub async fn key_up(&self, key: &str) -> Result<()> {
        if !self.rate_limiter.check() {
            bail!("Keyboard action rate limit exceeded");
        }

        let mapped = map_key_name(key);
        debug!("Key up: {} (mapped: {})", key, mapped);

        #[cfg(target_os = "linux")]
        {
            match detect_backend() {
                Some(KeyboardBackend::Xdotool) | None => {
                    let (_, args) = build_xdotool_keyup_cmd(mapped);
                    run_xdotool(&args).await?;
                }
                Some(KeyboardBackend::WindowsWsl) => {
                    bail!(
                        "keyboard key_up('{}') is not supported on WSL: PowerShell SendKeys has no key-hold semantics",
                        key
                    );
                }
            }
            let mut held = self
                .held_modifiers
                .lock()
                .unwrap_or_else(|e| e.into_inner());
            for tok in key.split('+').map(super::normalize_key_token) {
                held.remove(&tok);
            }
        }

        #[cfg(target_os = "macos")]
        {
            bail!(
                "keyboard key_up('{}') is not supported on macOS: no key-code backend implemented (requires Accessibility permissions)",
                key
            );
        }

        #[cfg(not(any(target_os = "linux", target_os = "macos")))]
        {
            bail!("keyboard key_up is not supported on this platform");
        }

        #[cfg(target_os = "linux")]
        Ok(())
    }
}

impl Default for KeyboardController {
    fn default() -> Self {
        Self::new()
    }
}

#[cfg(test)]
#[path = "../../tests/unit/computer/keyboard/keyboard_test.rs"]
mod tests;
