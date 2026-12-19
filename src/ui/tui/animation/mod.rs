//! Animation Engine for Selfware TUI
//!
//! Provides animated widgets and effects for the terminal UI:
//! - Animated progress bars with wave effects
//! - Agent avatar widgets with pulse animations
//! - Message flow particles between agents
//! - Token stream visualizations
//! - Particle system for sparkle effects

pub mod agent_avatar;
pub mod message_flow;
pub mod particles;
pub mod progress;
pub mod token_stream;

pub use agent_avatar::{ActivityLevel, AgentAvatar, AgentRole};
pub use message_flow::{MessageFlow, MessageFlowManager, MessageType};
pub use particles::{EmitConfig, Particle, ParticleSystem};
pub use progress::AnimatedProgressBar;
pub use token_stream::{TokenSize, TokenStream};

use crate::ui::theme::{is_reduced_motion_enabled, TerminalAccessibilityProfile};
use std::time::Instant;

fn explicit_reduced_motion_env_active() -> bool {
    if is_reduced_motion_enabled() {
        return true;
    }
    for var in ["SELFWARE_REDUCED_MOTION", "REDUCE_MOTION"] {
        if std::env::var(var).ok().is_some_and(|v| {
            matches!(
                v.trim().to_ascii_lowercase().as_str(),
                "1" | "true" | "yes" | "on"
            )
        }) {
            return true;
        }
    }
    false
}

/// Effective animation tick: frozen at `0` when `profile.reduced_motion` is active
/// so decorative spinners, fox frames, and waves stay in a static steady state.
pub const fn effective_animation_tick(
    tick: usize,
    profile: &TerminalAccessibilityProfile,
) -> usize {
    if profile.reduced_motion {
        0
    } else {
        tick
    }
}

/// Profile-aware TUI spinner glyph honoring `reduced_motion` (steady state, `0` churn)
/// and `ascii_only` (pure 7-bit ASCII `["-", "\\", "|", "/"]` or static `"*"`).
pub fn spinner_glyph_for_profile(
    tick: usize,
    profile: &TerminalAccessibilityProfile,
) -> &'static str {
    if profile.reduced_motion {
        if profile.ascii_only {
            "*"
        } else {
            "●"
        }
    } else if profile.ascii_only {
        const ASCII_FRAMES: [&str; 4] = ["-", "\\", "|", "/"];
        ASCII_FRAMES[tick % ASCII_FRAMES.len()]
    } else {
        const DOTS: [&str; 10] = ["⠋", "⠙", "⠹", "⠸", "⠼", "⠴", "⠦", "⠧", "⠇", "⠏"];
        DOTS[tick % DOTS.len()]
    }
}

/// Profile-aware pulse intensity (`0..=255`): frozen at `255` when `profile.reduced_motion`
/// is active so border/avatar pulses never flicker.
pub fn pulse_intensity_for_profile(phase: f32, profile: &TerminalAccessibilityProfile) -> u8 {
    if profile.reduced_motion {
        255
    } else {
        let pulse = (phase.sin() + 1.0) * 0.5;
        (128.0 + pulse * 127.0) as u8
    }
}

/// Profile-aware progress/shimmer cell glyph honoring `reduced_motion` and `ascii_only`.
pub const fn shimmer_glyph_for_profile(
    slot: usize,
    tick: usize,
    filled: bool,
    profile: &TerminalAccessibilityProfile,
) -> char {
    if profile.ascii_only {
        return if filled { '#' } else { '.' };
    }
    if !filled {
        return '░';
    }
    if profile.reduced_motion {
        return '█';
    }
    match (slot.wrapping_add(tick)) % 4 {
        0 => '█',
        1 => '▓',
        2 => '▒',
        _ => '░',
    }
}

/// Profile-aware activity indicator badge with pure 7-bit ASCII fallbacks.
pub const fn activity_symbol_for_profile(
    activity: ActivityLevel,
    profile: &TerminalAccessibilityProfile,
) -> &'static str {
    if profile.ascii_only || profile.no_color {
        match activity {
            ActivityLevel::Idle => "[IDLE]",
            ActivityLevel::Low => "[.]",
            ActivityLevel::Medium => "[o]",
            ActivityLevel::High => "[O]",
            ActivityLevel::Max => "[*]",
            ActivityLevel::Complete => "[OK]",
            ActivityLevel::Error => "[ERR]",
        }
    } else {
        match activity {
            ActivityLevel::Idle => "○",
            ActivityLevel::Low => "◐",
            ActivityLevel::Medium => "◑",
            ActivityLevel::High => "◓",
            ActivityLevel::Max => "●",
            ActivityLevel::Complete => "✓",
            ActivityLevel::Error => "✗",
        }
    }
}

/// Animation manager that coordinates all animations
pub struct AnimationManager {
    animations: Vec<Box<dyn Animation>>,
    _last_update: Instant,
    paused: bool,
    reduced_motion: bool,
}

/// Trait for animatable elements
pub trait Animation: Send + Sync {
    fn update(&mut self, delta_time: f32);
    fn is_complete(&self) -> bool;
}

impl AnimationManager {
    pub fn new() -> Self {
        Self {
            animations: Vec::new(),
            _last_update: Instant::now(),
            paused: false,
            reduced_motion: explicit_reduced_motion_env_active(),
        }
    }

    /// Construct an [`AnimationManager`] configured from an explicit
    /// [`TerminalAccessibilityProfile`] (honoring `profile.reduced_motion`).
    pub fn with_profile(profile: TerminalAccessibilityProfile) -> Self {
        Self {
            animations: Vec::new(),
            _last_update: Instant::now(),
            paused: false,
            reduced_motion: profile.reduced_motion,
        }
    }

    pub fn set_reduced_motion(&mut self, reduced_motion: bool) {
        self.reduced_motion = reduced_motion;
    }

    pub fn is_reduced_motion(&self) -> bool {
        self.reduced_motion || explicit_reduced_motion_env_active()
    }

    pub fn add<A: Animation + 'static>(&mut self, animation: A) {
        self.animations.push(Box::new(animation));
    }

    pub fn update(&mut self, delta_time: f32) {
        if self.paused || self.is_reduced_motion() {
            return;
        }

        for animation in &mut self.animations {
            animation.update(delta_time);
        }

        // Remove completed animations
        self.animations.retain(|a| !a.is_complete());
    }

    /// Profile-aware update tick: freezes all registered animations when
    /// `profile.reduced_motion` is active (`0` decorative redraw churn).
    pub fn update_with_profile(&mut self, delta_time: f32, profile: &TerminalAccessibilityProfile) {
        if self.paused || profile.reduced_motion || self.is_reduced_motion() {
            return;
        }
        for animation in &mut self.animations {
            animation.update(delta_time);
        }
        self.animations.retain(|a| !a.is_complete());
    }

    pub fn toggle_pause(&mut self) {
        self.paused = !self.paused;
    }

    pub fn is_paused(&self) -> bool {
        self.paused
    }

    pub fn animation_count(&self) -> usize {
        self.animations.len()
    }
}

impl Default for AnimationManager {
    fn default() -> Self {
        Self::new()
    }
}

/// Animation timing constants
pub mod timing {
    use std::time::Duration;

    /// Micro animations (button presses, instant feedback)
    pub const MICRO: Duration = Duration::from_millis(100);

    /// Standard transitions
    pub const STANDARD: Duration = Duration::from_millis(300);
}

/// Color palette for animations
pub mod colors {
    use ratatui::style::Color;

    /// Primary (Coral) - Used for agents
    pub const PRIMARY: Color = Color::Rgb(0xFF, 0x6B, 0x6B);

    /// Secondary (Sky Blue) - Used for messages
    pub const SECONDARY: Color = Color::Rgb(0x4E, 0xC5, 0xF1);

    /// Accent (Mint) - Used for success
    pub const ACCENT: Color = Color::Rgb(0x95, 0xE1, 0xD3);

    /// Warning (Yellow)
    pub const WARNING: Color = Color::Rgb(0xFF, 0xD9, 0x3D);

    /// Error (Red)
    pub const ERROR: Color = Color::Rgb(0xFF, 0x5F, 0x5F);

    /// Success (Green)
    pub const SUCCESS: Color = Color::Rgb(0x52, 0xD6, 0x81);

    /// Purple accent
    pub const PURPLE: Color = Color::Rgb(0x6B, 0x7A, 0xF7);

    /// Orange accent
    pub const ORANGE: Color = Color::Rgb(0xFF, 0x9F, 0x43);

    /// Gradient for progress bars
    pub const GRADIENT: [Color; 4] = [
        Color::Rgb(0x52, 0xD6, 0x81), // Green
        Color::Rgb(0x95, 0xE1, 0xD3), // Mint
        Color::Rgb(0x4E, 0xC5, 0xF1), // Blue
        Color::Rgb(0x6B, 0x7A, 0xF7), // Purple
    ];
}

#[cfg(test)]
#[path = "../../../../tests/unit/ui/tui/animation/mod_test.rs"]
mod tests;

#[cfg(test)]
mod p1_4_animation_accessibility_tests {
    use super::*;
    use std::sync::atomic::{AtomicUsize, Ordering};
    use std::sync::Arc;

    struct CountingAnim {
        ticks: Arc<AtomicUsize>,
    }

    impl Animation for CountingAnim {
        fn update(&mut self, _delta_time: f32) {
            self.ticks.fetch_add(1, Ordering::SeqCst);
        }

        fn is_complete(&self) -> bool {
            false
        }
    }

    #[test]
    fn reduced_motion_freezes_animation_manager_pulse_shimmer_and_spinner_ticks() {
        let rm_profile = TerminalAccessibilityProfile::for_test(false, false, true, 80);
        let ticks = Arc::new(AtomicUsize::new(0));
        let mut mgr = AnimationManager::with_profile(rm_profile);
        mgr.add(CountingAnim {
            ticks: Arc::clone(&ticks),
        });
        for step in 0..32usize {
            mgr.update(0.016);
            mgr.update_with_profile(0.016, &rm_profile);
            assert_eq!(effective_animation_tick(step, &rm_profile), 0);
            assert_eq!(spinner_glyph_for_profile(step, &rm_profile), "●");
            assert_eq!(
                pulse_intensity_for_profile(step as f32 * 0.4, &rm_profile),
                255
            );
            assert_eq!(shimmer_glyph_for_profile(4, step, true, &rm_profile), '█');
        }
        assert_eq!(
            ticks.load(Ordering::SeqCst),
            0,
            "reduced_motion must suppress all decorative animation ticks"
        );
    }

    #[test]
    fn ascii_only_animation_glyphs_are_strictly_7bit_ascii() {
        let ascii_live = TerminalAccessibilityProfile::for_test(true, true, false, 80);
        let ascii_rm = TerminalAccessibilityProfile::for_test(true, true, true, 80);

        for tick in 0..16usize {
            let live_g = spinner_glyph_for_profile(tick, &ascii_live);
            let rm_g = spinner_glyph_for_profile(tick, &ascii_rm);
            assert!(live_g.is_ascii());
            assert_eq!(rm_g, "*");
            assert!(shimmer_glyph_for_profile(2, tick, true, &ascii_live).is_ascii());
            assert!(shimmer_glyph_for_profile(2, tick, false, &ascii_live).is_ascii());
        }
        for act in [
            ActivityLevel::Idle,
            ActivityLevel::Low,
            ActivityLevel::Medium,
            ActivityLevel::High,
            ActivityLevel::Max,
            ActivityLevel::Complete,
            ActivityLevel::Error,
        ] {
            let badge = activity_symbol_for_profile(act, &ascii_live);
            assert!(badge.is_ascii(), "badge must be pure ASCII: {badge:?}");
        }
    }
}
