//! Computer control module for desktop automation.
//!
//! Provides mouse, keyboard, screen capture, and window management capabilities
//! enabling the agent to control any desktop application.
//!
//! ## Safety
//! - All actions are rate-limited (max 10 actions/second by default)
//! - Dangerous key combos are blocked by default
//! - First use per session requires explicit confirmation
//! - All actions are logged to the audit trail

#![allow(unused_imports)]

pub mod keyboard;
pub mod mouse;
pub mod notifications;
pub mod screen;
pub mod ui_tree;
pub mod window;
pub(crate) mod xdotool;

pub use keyboard::*;
pub use mouse::*;
pub use notifications::*;
pub use screen::*;
pub use ui_tree::*;
pub use window::*;

/// Display-session variables that computer-control child processes
/// (xdotool, wmctrl, xprop, osascript, …) legitimately need to reach the
/// user's display server. Every `Command` spawned by this module passes
/// this list to `sanitize_command_env_preserve` so the child gets a
/// working session without inheriting credentials (`SELFWARE_API_KEY`,
/// `AWS_*`, tokens). Never add credential-bearing names here.
pub(crate) const SESSION_ENV_VARS: &[&str] = &[
    "DISPLAY",
    "WAYLAND_DISPLAY",
    "XDG_RUNTIME_DIR",
    "XAUTHORITY",
];

use serde::{Deserialize, Serialize};
use std::sync::atomic::{AtomicU64, Ordering};

/// Rate limiter for computer control actions.
#[derive(Debug)]
pub struct ActionRateLimiter {
    /// Maximum actions per second.
    max_actions_per_sec: u32,
    /// Timestamp of last action (epoch millis).
    last_action_ms: AtomicU64,
    /// Count of actions in current second window.
    actions_in_window: AtomicU64,
}

impl ActionRateLimiter {
    pub fn new(max_actions_per_sec: u32) -> Self {
        Self {
            max_actions_per_sec,
            last_action_ms: AtomicU64::new(0),
            actions_in_window: AtomicU64::new(0),
        }
    }

    /// Check if an action is allowed. Returns `true` if within rate limit.
    pub fn check(&self) -> bool {
        let now_ms = std::time::SystemTime::now()
            .duration_since(std::time::UNIX_EPOCH)
            .unwrap_or_default()
            .as_millis() as u64;

        let window_ms = 1000; // 1 second window

        loop {
            let last = self.last_action_ms.load(Ordering::Acquire);
            // saturating_sub avoids underflow to a huge value on clock skew
            // (last > now), which would spuriously open a new window.
            if now_ms.saturating_sub(last) > window_ms {
                // Only the thread that wins this CAS opens the new window and
                // resets the counter; losers retry and count against it.
                if self
                    .last_action_ms
                    .compare_exchange(last, now_ms, Ordering::AcqRel, Ordering::Acquire)
                    .is_ok()
                {
                    self.actions_in_window.store(1, Ordering::Release);
                    return true;
                }
                continue;
            } else {
                let count = self.actions_in_window.fetch_add(1, Ordering::AcqRel) + 1;
                return count <= self.max_actions_per_sec as u64;
            }
        }
    }
}

impl Default for ActionRateLimiter {
    fn default() -> Self {
        Self::new(10) // 10 actions per second
    }
}

/// Movement profile for mouse movements.
#[derive(Debug, Clone, Copy, Default, Serialize, Deserialize)]
#[serde(rename_all = "snake_case")]
pub enum MovementProfile {
    /// Instant movement (no animation).
    #[default]
    Linear,
    /// Smooth ease-in/ease-out curve.
    EaseInOut,
    /// Natural bezier curve with slight randomness.
    Bezier,
}

/// Typing profile for keyboard input.
#[derive(Debug, Clone, Default, Serialize, Deserialize)]
pub struct TypingProfile {
    /// Base delay between keystrokes in milliseconds.
    #[serde(default)]
    pub base_delay_ms: u64,
    /// Random variation in delay (±ms).
    #[serde(default)]
    pub variation_ms: u64,
}

/// Blocked key chords: `(required_modifiers_subset, primary_key)`.
/// Any chord whose normalized modifier set is a superset of `required_modifiers_subset`
/// and whose normalized non-modifier keys include `primary_key` is blocked, regardless
/// of token order or extra modifiers (e.g. `f4+alt`, `delete+ctrl+alt`, `alt+shift+f4`,
/// `Alt_L+F4`, `Control_L+Mod1+KP_Delete`).
const BLOCKED_CHORDS: &[(&[&str], &str)] = &[
    (&["alt", "ctrl"], "delete"),
    (&["cmd"], "q"),          // Force quit on macOS
    (&["alt"], "f4"),         // Close window on Windows/Linux
    (&["alt", "ctrl"], "f1"), // Switch to TTY on Linux
    (&["alt", "ctrl"], "f2"),
    (&["alt", "ctrl"], "f3"),
    (&["alt", "ctrl"], "f4"),
    (&["alt", "ctrl"], "f5"),
    (&["alt", "ctrl"], "f6"),
    (&["alt", "ctrl"], "f7"),
    (&["alt", "ctrl"], "f8"),
    (&["alt", "ctrl"], "f9"),
    (&["alt", "ctrl"], "f10"),
    (&["alt", "ctrl"], "f11"),
    (&["alt", "ctrl"], "f12"),
];

pub(crate) fn normalize_key_token(token: &str) -> String {
    let lowered = token.trim().to_ascii_lowercase();
    match lowered.as_str() {
        "control" | "ctl" | "ctrl" | "control_l" | "control_r" | "lctrl" | "rctrl" => {
            "ctrl".to_string()
        }
        "option" | "opt" | "alt" | "alt_l" | "alt_r" | "meta_l" | "meta_r" | "mod1" | "lalt"
        | "ralt" | "iso_level3_shift" => "alt".to_string(),
        "command" | "super" | "meta" | "win" | "cmd" | "super_l" | "super_r" | "hyper_l"
        | "hyper_r" | "mod4" | "lwin" | "rwin" => "cmd".to_string(),
        "shift" | "shift_l" | "shift_r" | "lshift" | "rshift" => "shift".to_string(),
        "del" | "delete" | "kp_delete" => "delete".to_string(),
        "return" | "enter" | "kp_enter" => "enter".to_string(),
        "esc" | "escape" => "escape".to_string(),
        "backspace" => "backspace".to_string(),
        other => {
            if let Some(vt) = other.strip_prefix("xf86switch_vt_") {
                if !vt.is_empty() && vt.chars().all(|c| c.is_ascii_digit()) {
                    return format!("f{vt}");
                }
            }
            if let Some(kp_f) = other.strip_prefix("kp_f") {
                if !kp_f.is_empty() && kp_f.chars().all(|c| c.is_ascii_digit()) {
                    return format!("f{kp_f}");
                }
            }
            other.to_string()
        }
    }
}

pub(crate) fn is_modifier_token(normalized: &str) -> bool {
    matches!(normalized, "ctrl" | "alt" | "cmd" | "shift")
}

pub(crate) fn is_blocked_normalized_tokens(tokens: &[String]) -> bool {
    let mut modifiers = std::collections::HashSet::new();
    let mut keys = std::collections::HashSet::new();
    for tok in tokens {
        if tok.is_empty() {
            continue;
        }
        if is_modifier_token(tok) {
            modifiers.insert(tok.as_str());
        } else {
            keys.insert(tok.as_str());
        }
    }
    if keys.is_empty() {
        return false;
    }
    BLOCKED_CHORDS.iter().any(|(req_mods, trigger)| {
        keys.contains(trigger) && req_mods.iter().all(|m| modifiers.contains(m))
    })
}

/// Check if a key combination is blocked for safety.
pub fn is_blocked_combo(combo: &str) -> bool {
    let parts: Vec<String> = combo
        .split('+')
        .map(normalize_key_token)
        .filter(|t| !t.is_empty())
        .collect();
    if parts.len() < 2 {
        // Note: `XF86Switch_VT_1..12` single keysyms switch Linux VTs directly even
        // without explicit modifier tokens; refuse them too.
        return combo.split('+').any(|raw| {
            raw.trim()
                .to_ascii_lowercase()
                .starts_with("xf86switch_vt_")
        });
    }
    is_blocked_normalized_tokens(&parts)
}

#[cfg(test)]
#[path = "../../tests/unit/computer/mod_test.rs"]
mod tests;
