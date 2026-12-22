//! Selfware Theme System
//!
//! Configurable color themes for terminal output.
//! Supports multiple built-in themes and custom theme loading.

use colored::CustomColor;
use std::sync::atomic::{AtomicBool, AtomicU8, Ordering};

/// Global theme selection (0 = Amber, 1 = Ocean, 2 = Minimal, 3 = HighContrast)
static CURRENT_THEME: AtomicU8 = AtomicU8::new(0);

/// Global `--no-color` accessibility latch.
static NO_COLOR_ENABLED: AtomicBool = AtomicBool::new(false);

/// Global `--ascii` accessibility latch.
static ASCII_ONLY_ENABLED: AtomicBool = AtomicBool::new(false);

/// Global reduced-motion accessibility latch (`!config.ui.animations`).
static REDUCED_MOTION_ENABLED: AtomicBool = AtomicBool::new(false);

/// Global keyboard-only TUI mouse-capture bypass latch.
static KEYBOARD_ONLY_MOUSE_DISABLED: AtomicBool = AtomicBool::new(false);

/// Theme identifier
#[derive(Debug, Clone, Copy, PartialEq, Eq, Default)]
pub enum ThemeId {
    #[default]
    Amber,
    Ocean,
    Minimal,
    HighContrast,
    Dracula,
    Monokai,
    SolarizedDark,
    SolarizedLight,
    Nord,
    Gruvbox,
}

impl ThemeId {
    pub fn from_u8(value: u8) -> Self {
        match value {
            0 => ThemeId::Amber,
            1 => ThemeId::Ocean,
            2 => ThemeId::Minimal,
            3 => ThemeId::HighContrast,
            4 => ThemeId::Dracula,
            5 => ThemeId::Monokai,
            6 => ThemeId::SolarizedDark,
            7 => ThemeId::SolarizedLight,
            8 => ThemeId::Nord,
            9 => ThemeId::Gruvbox,
            _ => ThemeId::Amber,
        }
    }

    pub fn to_u8(self) -> u8 {
        match self {
            ThemeId::Amber => 0,
            ThemeId::Ocean => 1,
            ThemeId::Minimal => 2,
            ThemeId::HighContrast => 3,
            ThemeId::Dracula => 4,
            ThemeId::Monokai => 5,
            ThemeId::SolarizedDark => 6,
            ThemeId::SolarizedLight => 7,
            ThemeId::Nord => 8,
            ThemeId::Gruvbox => 9,
        }
    }
}

/// A complete color theme
#[derive(Debug, Clone, Copy)]
pub struct ThemeColors {
    /// Primary action color (titles, emphasis)
    pub primary: CustomColor,
    /// Success/growth color
    pub success: CustomColor,
    /// Warning/attention color
    pub warning: CustomColor,
    /// Error/frost color
    pub error: CustomColor,
    /// Muted/secondary text
    pub muted: CustomColor,
    /// Accent color for highlights
    pub accent: CustomColor,
    /// Tool/action name color
    pub tool: CustomColor,
    /// Path/filename color
    pub path: CustomColor,
}

impl ThemeColors {
    /// Warm amber theme (default) - like aged paper, wood grain, and amber resin
    pub const AMBER: ThemeColors = ThemeColors {
        primary: CustomColor {
            r: 212,
            g: 163,
            b: 115,
        }, // #D4A373 - Warm amber
        success: CustomColor {
            r: 144,
            g: 190,
            b: 109,
        }, // #90BE6D - Fresh growth
        warning: CustomColor {
            r: 188,
            g: 108,
            b: 37,
        }, // #BC6C25 - Soil brown
        error: CustomColor {
            r: 100,
            g: 100,
            b: 120,
        }, // #646478 - Frost
        muted: CustomColor {
            r: 128,
            g: 128,
            b: 128,
        }, // #808080 - Stone gray
        accent: CustomColor {
            r: 184,
            g: 115,
            b: 51,
        }, // #B87333 - Copper
        tool: CustomColor {
            r: 184,
            g: 115,
            b: 51,
        }, // #B87333 - Copper
        path: CustomColor {
            r: 143,
            g: 151,
            b: 121,
        }, // #8F9779 - Sage
    };

    /// Cool ocean theme - blues and teals like deep water
    pub const OCEAN: ThemeColors = ThemeColors {
        primary: CustomColor {
            r: 100,
            g: 149,
            b: 237,
        }, // #6495ED - Cornflower blue
        success: CustomColor {
            r: 32,
            g: 178,
            b: 170,
        }, // #20B2AA - Light sea green
        warning: CustomColor {
            r: 255,
            g: 165,
            b: 0,
        }, // #FFA500 - Orange
        error: CustomColor {
            r: 255,
            g: 99,
            b: 71,
        }, // #FF6347 - Tomato
        muted: CustomColor {
            r: 119,
            g: 136,
            b: 153,
        }, // #778899 - Light slate gray
        accent: CustomColor {
            r: 0,
            g: 206,
            b: 209,
        }, // #00CED1 - Dark turquoise
        tool: CustomColor {
            r: 72,
            g: 209,
            b: 204,
        }, // #48D1CC - Medium turquoise
        path: CustomColor {
            r: 176,
            g: 196,
            b: 222,
        }, // #B0C4DE - Light steel blue
    };

    /// Minimal grayscale theme - clean and simple
    pub const MINIMAL: ThemeColors = ThemeColors {
        primary: CustomColor {
            r: 220,
            g: 220,
            b: 220,
        }, // #DCDCDC - Gainsboro
        success: CustomColor {
            r: 180,
            g: 180,
            b: 180,
        }, // #B4B4B4 - Silver
        warning: CustomColor {
            r: 160,
            g: 160,
            b: 160,
        }, // #A0A0A0 - Dark gray
        error: CustomColor {
            r: 140,
            g: 140,
            b: 140,
        }, // #8C8C8C - Gray
        muted: CustomColor {
            r: 100,
            g: 100,
            b: 100,
        }, // #646464 - Dim gray
        accent: CustomColor {
            r: 200,
            g: 200,
            b: 200,
        }, // #C8C8C8 - Light gray
        tool: CustomColor {
            r: 180,
            g: 180,
            b: 180,
        }, // #B4B4B4 - Silver
        path: CustomColor {
            r: 160,
            g: 160,
            b: 160,
        }, // #A0A0A0 - Dark gray
    };

    /// Dracula theme - purple and pink on dark
    pub const DRACULA: ThemeColors = ThemeColors {
        primary: CustomColor {
            r: 189,
            g: 147,
            b: 249,
        }, // #BD93F9 - Purple
        success: CustomColor {
            r: 80,
            g: 250,
            b: 123,
        }, // #50FA7B - Green
        warning: CustomColor {
            r: 241,
            g: 250,
            b: 140,
        }, // #F1FA8C - Yellow
        error: CustomColor {
            r: 255,
            g: 85,
            b: 85,
        }, // #FF5555 - Red
        muted: CustomColor {
            r: 98,
            g: 114,
            b: 164,
        }, // #6272A4 - Comment
        accent: CustomColor {
            r: 255,
            g: 121,
            b: 198,
        }, // #FF79C6 - Pink
        tool: CustomColor {
            r: 139,
            g: 233,
            b: 253,
        }, // #8BE9FD - Cyan
        path: CustomColor {
            r: 241,
            g: 250,
            b: 140,
        }, // #F1FA8C - Yellow
    };

    /// Monokai theme - warm and vibrant
    pub const MONOKAI: ThemeColors = ThemeColors {
        primary: CustomColor {
            r: 102,
            g: 217,
            b: 239,
        }, // #66D9EF - Blue
        success: CustomColor {
            r: 166,
            g: 226,
            b: 46,
        }, // #A6E22E - Green
        warning: CustomColor {
            r: 253,
            g: 151,
            b: 31,
        }, // #FD971F - Orange
        error: CustomColor {
            r: 249,
            g: 38,
            b: 114,
        }, // #F92672 - Red/Pink
        muted: CustomColor {
            r: 117,
            g: 113,
            b: 94,
        }, // #75715E - Comment
        accent: CustomColor {
            r: 174,
            g: 129,
            b: 255,
        }, // #AE81FF - Purple
        tool: CustomColor {
            r: 166,
            g: 226,
            b: 46,
        }, // #A6E22E - Green
        path: CustomColor {
            r: 230,
            g: 219,
            b: 116,
        }, // #E6DB74 - Yellow
    };

    /// Solarized Dark theme
    pub const SOLARIZED_DARK: ThemeColors = ThemeColors {
        primary: CustomColor {
            r: 38,
            g: 139,
            b: 210,
        }, // #268BD2 - Blue
        success: CustomColor {
            r: 133,
            g: 153,
            b: 0,
        }, // #859900 - Green
        warning: CustomColor {
            r: 181,
            g: 137,
            b: 0,
        }, // #B58900 - Yellow
        error: CustomColor {
            r: 220,
            g: 50,
            b: 47,
        }, // #DC322F - Red
        muted: CustomColor {
            r: 88,
            g: 110,
            b: 117,
        }, // #586E75 - Base01
        accent: CustomColor {
            r: 108,
            g: 113,
            b: 196,
        }, // #6C71C4 - Violet
        tool: CustomColor {
            r: 42,
            g: 161,
            b: 152,
        }, // #2AA198 - Cyan
        path: CustomColor {
            r: 147,
            g: 161,
            b: 161,
        }, // #93A1A1 - Base1
    };

    /// Solarized Light theme
    pub const SOLARIZED_LIGHT: ThemeColors = ThemeColors {
        primary: CustomColor {
            r: 38,
            g: 139,
            b: 210,
        }, // #268BD2 - Blue
        success: CustomColor {
            r: 133,
            g: 153,
            b: 0,
        }, // #859900 - Green
        warning: CustomColor {
            r: 181,
            g: 137,
            b: 0,
        }, // #B58900 - Yellow
        error: CustomColor {
            r: 220,
            g: 50,
            b: 47,
        }, // #DC322F - Red
        muted: CustomColor {
            r: 101,
            g: 123,
            b: 131,
        }, // #657B83 - Base00
        accent: CustomColor {
            r: 108,
            g: 113,
            b: 196,
        }, // #6C71C4 - Violet
        tool: CustomColor {
            r: 42,
            g: 161,
            b: 152,
        }, // #2AA198 - Cyan
        path: CustomColor {
            r: 88,
            g: 110,
            b: 117,
        }, // #586E75 - Base01
    };

    /// Nord theme - arctic, north-bluish palette
    pub const NORD: ThemeColors = ThemeColors {
        primary: CustomColor {
            r: 136,
            g: 192,
            b: 208,
        }, // #88C0D0 - Nord8
        success: CustomColor {
            r: 163,
            g: 190,
            b: 140,
        }, // #A3BE8C - Nord14
        warning: CustomColor {
            r: 235,
            g: 203,
            b: 139,
        }, // #EBCB8B - Nord13
        error: CustomColor {
            r: 191,
            g: 97,
            b: 106,
        }, // #BF616A - Nord11
        muted: CustomColor {
            r: 76,
            g: 86,
            b: 106,
        }, // #4C566A - Nord3
        accent: CustomColor {
            r: 180,
            g: 142,
            b: 173,
        }, // #B48EAD - Nord15
        tool: CustomColor {
            r: 129,
            g: 161,
            b: 193,
        }, // #81A1C1 - Nord9
        path: CustomColor {
            r: 143,
            g: 188,
            b: 187,
        }, // #8FBCBB - Nord7
    };

    /// Gruvbox theme - retro groove color scheme
    pub const GRUVBOX: ThemeColors = ThemeColors {
        primary: CustomColor {
            r: 131,
            g: 165,
            b: 152,
        }, // #83A598 - Blue
        success: CustomColor {
            r: 184,
            g: 187,
            b: 38,
        }, // #B8BB26 - Green
        warning: CustomColor {
            r: 250,
            g: 189,
            b: 47,
        }, // #FABD2F - Yellow
        error: CustomColor {
            r: 251,
            g: 73,
            b: 52,
        }, // #FB4934 - Red
        muted: CustomColor {
            r: 146,
            g: 131,
            b: 116,
        }, // #928374 - Gray
        accent: CustomColor {
            r: 211,
            g: 134,
            b: 155,
        }, // #D3869B - Purple
        tool: CustomColor {
            r: 142,
            g: 192,
            b: 124,
        }, // #8EC07C - Aqua
        path: CustomColor {
            r: 254,
            g: 128,
            b: 25,
        }, // #FE8019 - Orange
    };

    /// High contrast theme - accessibility focused
    pub const HIGH_CONTRAST: ThemeColors = ThemeColors {
        primary: CustomColor {
            r: 255,
            g: 255,
            b: 255,
        }, // #FFFFFF - White
        success: CustomColor { r: 0, g: 255, b: 0 }, // #00FF00 - Lime
        warning: CustomColor {
            r: 255,
            g: 255,
            b: 0,
        }, // #FFFF00 - Yellow
        error: CustomColor { r: 255, g: 0, b: 0 },   // #FF0000 - Red
        muted: CustomColor {
            r: 192,
            g: 192,
            b: 192,
        }, // #C0C0C0 - Silver
        accent: CustomColor {
            r: 0,
            g: 255,
            b: 255,
        }, // #00FFFF - Cyan
        tool: CustomColor {
            r: 255,
            g: 0,
            b: 255,
        }, // #FF00FF - Magenta
        path: CustomColor {
            r: 0,
            g: 255,
            b: 255,
        }, // #00FFFF - Cyan
    };
}

/// Set the global theme
pub fn set_theme(theme: ThemeId) {
    CURRENT_THEME.store(theme.to_u8(), Ordering::SeqCst);
}

/// Get the current theme ID
pub fn current_theme_id() -> ThemeId {
    ThemeId::from_u8(CURRENT_THEME.load(Ordering::SeqCst))
}

/// Get the current theme colors
pub fn current_theme() -> ThemeColors {
    theme_colors(current_theme_id())
}

/// Get theme colors by ID
pub fn theme_colors(id: ThemeId) -> ThemeColors {
    match id {
        ThemeId::Amber => ThemeColors::AMBER,
        ThemeId::Ocean => ThemeColors::OCEAN,
        ThemeId::Minimal => ThemeColors::MINIMAL,
        ThemeId::HighContrast => ThemeColors::HIGH_CONTRAST,
        ThemeId::Dracula => ThemeColors::DRACULA,
        ThemeId::Monokai => ThemeColors::MONOKAI,
        ThemeId::SolarizedDark => ThemeColors::SOLARIZED_DARK,
        ThemeId::SolarizedLight => ThemeColors::SOLARIZED_LIGHT,
        ThemeId::Nord => ThemeColors::NORD,
        ThemeId::Gruvbox => ThemeColors::GRUVBOX,
    }
}

/// Get a theme by name (case-insensitive)
pub fn theme_from_name(name: &str) -> Option<ThemeId> {
    match name.to_lowercase().as_str() {
        "amber" => Some(ThemeId::Amber),
        "ocean" => Some(ThemeId::Ocean),
        "minimal" => Some(ThemeId::Minimal),
        "highcontrast" | "high-contrast" | "high_contrast" => Some(ThemeId::HighContrast),
        "dracula" => Some(ThemeId::Dracula),
        "monokai" => Some(ThemeId::Monokai),
        "solarized-dark" | "solarizeddark" | "solarized_dark" => Some(ThemeId::SolarizedDark),
        "solarized-light" | "solarizedlight" | "solarized_light" => Some(ThemeId::SolarizedLight),
        "nord" => Some(ThemeId::Nord),
        "gruvbox" => Some(ThemeId::Gruvbox),
        _ => None,
    }
}

/// Get a list of all available theme names
pub fn available_themes() -> Vec<&'static str> {
    vec![
        "amber",
        "ocean",
        "minimal",
        "high-contrast",
        "dracula",
        "monokai",
        "solarized-dark",
        "solarized-light",
        "nord",
        "gruvbox",
    ]
}

// ============================================================================
// Unified Terminal Accessibility Profile (P1.4)
// ============================================================================

/// Enable or disable global `--no-color` accessibility mode.
pub fn set_no_color_enabled(enabled: bool) {
    NO_COLOR_ENABLED.store(enabled, Ordering::SeqCst);
    if enabled {
        colored::control::set_override(false);
    }
}

/// Check whether global `--no-color` accessibility mode was latched.
pub fn is_no_color_enabled() -> bool {
    NO_COLOR_ENABLED.load(Ordering::Relaxed)
}

/// Enable or disable global ASCII-only accessibility mode.
/// Synchronizes [`crate::ui::style::set_ascii_mode`] so all UI glyph tables agree.
pub fn set_ascii_only_enabled(enabled: bool) {
    ASCII_ONLY_ENABLED.store(enabled, Ordering::SeqCst);
    crate::ui::style::set_ascii_mode(enabled);
}

/// Check whether global ASCII-only accessibility mode is active.
pub fn is_ascii_only_enabled() -> bool {
    ASCII_ONLY_ENABLED.load(Ordering::Relaxed) || crate::ui::style::is_ascii_mode()
}

/// Enable or disable global reduced-motion accessibility mode (`!config.ui.animations`).
pub fn set_reduced_motion_enabled(enabled: bool) {
    REDUCED_MOTION_ENABLED.store(enabled, Ordering::SeqCst);
}

/// Check whether global reduced-motion accessibility mode is active.
pub fn is_reduced_motion_enabled() -> bool {
    REDUCED_MOTION_ENABLED.load(Ordering::Relaxed)
}

/// Enable or disable global keyboard-only TUI mouse-capture bypass.
pub fn set_keyboard_only_enabled(enabled: bool) {
    KEYBOARD_ONLY_MOUSE_DISABLED.store(enabled, Ordering::SeqCst);
}

/// Test-only: reset all global UI theme and accessibility latches to clean defaults.
#[cfg(test)]
pub(crate) fn reset_ui_theme_for_test() {
    set_theme(ThemeId::Amber);
    NO_COLOR_ENABLED.store(false, Ordering::SeqCst);
    ASCII_ONLY_ENABLED.store(false, Ordering::SeqCst);
    REDUCED_MOTION_ENABLED.store(false, Ordering::SeqCst);
    KEYBOARD_ONLY_MOUSE_DISABLED.store(false, Ordering::SeqCst);
    crate::ui::style::set_ascii_mode(false);
}

/// True when TUI `EnableMouseCapture` / `DisableMouseCapture` must be skipped so
/// terminal screen readers and native mouse drag-selection work unimpeded
/// (`SELFWARE_KEYBOARD_ONLY=1`, `TERM=dumb`, or [`set_keyboard_only_enabled`]).
pub fn is_keyboard_only_mouse_disabled() -> bool {
    if KEYBOARD_ONLY_MOUSE_DISABLED.load(Ordering::Relaxed) {
        return true;
    }
    is_keyboard_only_env_requested(|k| std::env::var(k).ok())
}

/// Pure predicate checking whether `env_lookup` requests TUI mouse-capture bypass
/// via `SELFWARE_KEYBOARD_ONLY=1` (`true`/`yes`/`on`) or `TERM=dumb`.
pub fn is_keyboard_only_env_requested<F>(env_lookup: F) -> bool
where
    F: Fn(&str) -> Option<String>,
{
    if env_lookup("TERM").is_some_and(|t| t.trim().eq_ignore_ascii_case("dumb")) {
        return true;
    }
    env_lookup("SELFWARE_KEYBOARD_ONLY").is_some_and(|v| parse_env_truthy(&v))
}

/// Apply [`crate::config::UiConfig`] accessibility settings (`!ui.animations` ->
/// reduced motion; `"no-color"` / `"none"` / `"mono"` theme -> `no_color`).
pub fn apply_ui_accessibility_config(ui: &crate::config::UiConfig) {
    set_reduced_motion_enabled(!ui.animations);
    if is_no_color_theme_name(&ui.theme) {
        set_no_color_enabled(true);
    } else if let Some(id) = theme_from_name(&ui.theme) {
        set_theme(id);
    }
}

fn is_no_color_theme_name(name: &str) -> bool {
    matches!(
        name.trim().to_ascii_lowercase().as_str(),
        "no-color" | "no_color" | "nocolor" | "none" | "mono" | "monochrome"
    )
}

fn parse_env_truthy(raw: &str) -> bool {
    matches!(
        raw.trim().to_ascii_lowercase().as_str(),
        "1" | "true" | "yes" | "on"
    )
}

fn parse_env_falsy(raw: &str) -> bool {
    matches!(
        raw.trim().to_ascii_lowercase().as_str(),
        "0" | "false" | "no" | "off"
    )
}

/// Unified terminal accessibility profile governing `NO_COLOR`, pure 7-bit ASCII UI chrome,
/// reduced-motion, narrow-terminal column wrapping, and keyboard-only navigation.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub struct TerminalAccessibilityProfile {
    /// Suppress all ANSI color sequences and convey status via text contrast tags.
    pub no_color: bool,
    /// Emit strictly 7-bit ASCII (`byte < 0x80`) across UI chrome (borders, icons,
    /// dividers, status badges, spinners) while preserving UTF-8 model/user/file content.
    pub ascii_only: bool,
    /// Suppress rapid spinner/shimmer/pulse redraw loops in favor of static status.
    pub reduced_motion: bool,
    /// Effective terminal column width (clamped sensibly; `< 80` is narrow).
    pub columns: usize,
    /// Accessible keyboard-only navigation enabled (`true` by default).
    pub keyboard_only: bool,
}

impl Default for TerminalAccessibilityProfile {
    fn default() -> Self {
        Self::detect()
    }
}

impl TerminalAccessibilityProfile {
    /// Minimum clamped column budget for narrow-terminal layout and wrapping.
    pub const MIN_COLUMNS: usize = 20;
    /// Maximum clamped column budget.
    pub const MAX_COLUMNS: usize = 512;
    /// Default fallback column width when terminal size cannot be queried.
    pub const DEFAULT_COLUMNS: usize = 80;

    /// Pure deterministic constructor for unit tests (`keyboard_only = true`).
    pub const fn for_test(
        no_color: bool,
        ascii_only: bool,
        reduced_motion: bool,
        columns: usize,
    ) -> Self {
        let clamped_cols = if columns == 0 {
            Self::DEFAULT_COLUMNS
        } else if columns < Self::MIN_COLUMNS {
            Self::MIN_COLUMNS
        } else if columns > Self::MAX_COLUMNS {
            Self::MAX_COLUMNS
        } else {
            columns
        };
        Self {
            no_color,
            ascii_only,
            reduced_motion,
            columns: clamped_cols,
            keyboard_only: true,
        }
    }

    /// Override `keyboard_only` on a profile value.
    pub const fn with_keyboard_only(mut self, keyboard_only: bool) -> Self {
        self.keyboard_only = keyboard_only;
        self
    }

    /// Layer [`crate::config::UiConfig`] overrides onto this profile.
    /// When `ui.animations == false`, enables `reduced_motion` (and `no_color`
    /// when `color_override_on_disabled_animations` or a monochrome theme is set).
    pub fn with_ui_config(mut self, ui: &crate::config::UiConfig) -> Self {
        if !ui.animations {
            self.reduced_motion = true;
        }
        if is_no_color_theme_name(&ui.theme) {
            self.no_color = true;
        }
        self
    }

    /// Layer `UiConfig.animations == false` as both reduced-motion and color override.
    pub fn with_ui_animations_color_override(mut self, animations_enabled: bool) -> Self {
        if !animations_enabled {
            self.reduced_motion = true;
            self.no_color = true;
        }
        self
    }

    /// True when the terminal width is narrow (`columns < 80`).
    pub const fn is_narrow(&self) -> bool {
        self.columns < 80
    }

    /// Detect the active terminal accessibility profile from environment variables,
    /// global CLI latches, `colored::control::SHOULD_COLORIZE`, and terminal dimensions.
    pub fn detect() -> Self {
        let term_cols = crossterm::terminal::size()
            .ok()
            .and_then(|(w, _)| (w > 0).then_some(w as usize));
        let colorize_allowed = colored::control::SHOULD_COLORIZE.should_colorize();
        Self::detect_with_latches(
            |key| std::env::var(key).ok(),
            std::env::var_os("NO_COLOR").is_some(),
            term_cols,
            colorize_allowed,
            is_no_color_enabled(),
            is_ascii_only_enabled(),
            is_reduced_motion_enabled(),
        )
    }

    /// Pure deterministic profile resolution from an environment lookup closure
    /// (without reading global process latches), ideal for hermetic unit tests.
    pub fn detect_from_lookup<F>(
        env_lookup: F,
        detected_cols: Option<usize>,
        colorize_allowed: bool,
    ) -> Self
    where
        F: Fn(&str) -> Option<String>,
    {
        let no_color_present = env_lookup("NO_COLOR").is_some();
        Self::detect_with_latches(
            env_lookup,
            no_color_present,
            detected_cols,
            colorize_allowed,
            false,
            false,
            false,
        )
    }

    fn detect_with_latches<F>(
        env_lookup: F,
        no_color_env_present: bool,
        detected_cols: Option<usize>,
        colorize_allowed: bool,
        no_color_latch: bool,
        ascii_latch: bool,
        reduced_motion_latch: bool,
    ) -> Self
    where
        F: Fn(&str) -> Option<String>,
    {
        let term_is_dumb =
            env_lookup("TERM").is_some_and(|t| t.trim().eq_ignore_ascii_case("dumb"));

        let no_color = no_color_env_present || term_is_dumb || no_color_latch || !colorize_allowed;

        let ascii_env = env_lookup("SELFWARE_ASCII").is_some_and(|v| parse_env_truthy(&v));
        // Only enable UI-chrome ASCII mode when explicitly requested via `--ascii`,
        // truthy `SELFWARE_ASCII` (`1`, `true`, `yes`, `on`), or `TERM=dumb` — never
        // from `LANG=C` / `LC_ALL=C` / `LC_CTYPE=POSIX` (cron and container environments
        // routinely run under `LANG=C` while handling UTF-8 source code and completions).
        let ascii_only = ascii_env || term_is_dumb || ascii_latch;

        let reduced_motion = term_is_dumb
            || reduced_motion_latch
            || env_lookup("SELFWARE_REDUCED_MOTION").is_some_and(|v| parse_env_truthy(&v))
            || env_lookup("REDUCE_MOTION").is_some_and(|v| parse_env_truthy(&v))
            || env_lookup("CI").is_some_and(|v| parse_env_truthy(&v));

        // Prioritize explicit `SELFWARE_COLUMNS` first, then live terminal width
        // (`crossterm::terminal::size()`), falling back to `COLUMNS` only when live
        // terminal width detection is unavailable.
        let raw_cols = env_lookup("SELFWARE_COLUMNS")
            .and_then(|v| v.trim().parse::<usize>().ok())
            .filter(|&c| c > 0)
            .or_else(|| detected_cols.filter(|&c| c > 0))
            .or_else(|| {
                env_lookup("COLUMNS")
                    .and_then(|v| v.trim().parse::<usize>().ok())
                    .filter(|&c| c > 0)
            })
            .unwrap_or(Self::DEFAULT_COLUMNS);
        let columns = raw_cols.clamp(Self::MIN_COLUMNS, Self::MAX_COLUMNS);

        // `true` by default for accessible navigation; only `false` if explicitly opted out.
        let keyboard_only =
            !env_lookup("SELFWARE_KEYBOARD_ONLY").is_some_and(|v| parse_env_falsy(&v));

        Self {
            no_color,
            ascii_only,
            reduced_motion,
            columns,
            keyboard_only,
        }
    }
}

/// Strip ANSI escape sequences (CSI `\x1b[...`, OSC `\x1b]...`, DCS/APC/PM/SOS,
/// charset designators, and bare `\x1b`) when `no_color` is `true`.
pub fn strip_ansi_if_no_color(text: &str, no_color: bool) -> String {
    if !no_color || !text.contains('\x1b') {
        return text.to_string();
    }
    let mut out = String::with_capacity(text.len());
    let mut chars = text.chars().peekable();
    while let Some(c) = chars.next() {
        if c == '\x1b' {
            match chars.peek().copied() {
                Some('[') => {
                    chars.next();
                    while let Some(p) = chars.peek().copied() {
                        if (' '..='?').contains(&p) {
                            chars.next();
                        } else {
                            if ('@'..='~').contains(&p) {
                                chars.next();
                            }
                            break;
                        }
                    }
                }
                Some(']' | 'P' | 'X' | '^' | '_') => {
                    chars.next();
                    while let Some(f) = chars.next() {
                        if f == '\x07' {
                            break;
                        }
                        if f == '\x1b' && chars.peek() == Some(&'\\') {
                            chars.next();
                            break;
                        }
                    }
                }
                Some('(' | ')' | '*' | '+') => {
                    chars.next();
                    chars.next();
                }
                Some(next) if (' '..='~').contains(&next) => {
                    chars.next();
                }
                _ => {}
            }
            continue;
        }
        out.push(c);
    }
    out
}

/// Transliterate and sanitize arbitrary UTF-8 text into strictly 7-bit ASCII
/// (`output.is_ascii() == true`), preserving readable semantic tags for box
/// drawing, bullets, arrows, dashes, status markers, and Selfware icons.
pub fn sanitize_for_ascii(text: &str) -> String {
    if text.is_ascii() {
        return text.to_string();
    }
    let mut out = String::with_capacity(text.len() + 16);
    for ch in text.chars() {
        if ch.is_ascii() {
            out.push(ch);
            continue;
        }
        match ch {
            // Zero-width / variation selectors / emoji modifiers / BOM
            '\u{FE00}'..='\u{FE0F}'
            | '\u{200B}'..='\u{200F}'
            | '\u{2060}'
            | '\u{FEFF}'
            | '\u{1F3FB}'..='\u{1F3FF}'
            | '\u{E0100}'..='\u{E01EF}'
            | '\u{0300}'..='\u{036F}' => {}

            // Non-breaking / Unicode spaces
            '\u{00A0}' | '\u{2000}'..='\u{200A}' | '\u{202F}' | '\u{205F}' | '\u{3000}' => {
                out.push(' ');
            }

            // Box drawing: horizontal
            '─' | '━' | '╌' | '╍' | '┄' | '┅' | '┈' | '┉' => out.push('-'),
            '═' => out.push('='),
            // Box drawing: vertical
            '│' | '┃' | '╎' | '╏' | '┆' | '┇' | '┊' | '┋' => out.push('|'),
            // Box drawing: corners & intersections
            '┌' | '┐' | '└' | '┘' | '├' | '┤' | '┬' | '┴' | '┼' | '╭' | '╮' | '╰' | '╯' | '┏'
            | '┓' | '┗' | '┛' | '┣' | '┫' | '┳' | '┻' | '╋' | '╞' | '╡' | '╟' | '╢' | '╠' | '╣'
            | '╤' | '╥' | '╦' | '╧' | '╨' | '╩' | '╪' | '╫' | '╬' => {
                out.push('+');
            }

            // Bullets & pointers
            '·' | '•' | '▪' | '▫' | '◦' | '∙' | '⋅' | '✦' | '✧' | '⋆' | '∗' | '✨' =>
            {
                out.push('*');
            }
            '▸' | '▶' | '►' | '▹' | '▷' | '❯' | '»' | '›' => out.push('>'),
            '◂' | '◀' | '◄' | '❮' | '«' | '‹' => out.push('<'),

            // Arrows
            '→' | '⟶' | '⇒' | '➔' | '➜' | '➞' | '↪' | '⟹' => out.push_str("->"),
            '←' | '⟵' | '⇐' | '⏪' | '⟸' => out.push_str("<-"),
            '↔' | '⇔' => out.push_str("<->"),
            '↑' | '⇡' => out.push('^'),
            '↓' | '⇣' => out.push('v'),

            // Punctuation, dashes, quotes, math
            '…' => out.push_str("..."),
            '—' => out.push_str("--"),
            '–' | '−' | '‒' | '‑' => out.push('-'),
            '‘' | '’' | '‚' | '‛' => out.push('\''),
            '“' | '”' | '„' | '‟' => out.push('"'),
            '≤' => out.push_str("<="),
            '≥' => out.push_str(">="),
            '≠' => out.push_str("!="),
            '≈' | '≋' => out.push_str("~="),
            '×' => out.push('x'),
            '÷' => out.push('/'),
            '±' => out.push_str("+/-"),
            '°' => out.push_str("deg"),

            // Status glyphs
            '✅' | '✓' | '✔' | '🟢' => out.push_str("[OK]"),
            '⚠' | '🟡' => out.push_str("[WARN]"),
            '❌' | '✗' | '✘' | '✕' | '🚫' | '🔴' => out.push_str("[ERR]"),
            'ℹ' | '💡' => out.push_str("[INFO]"),

            // Selfware & TUI semantic icons
            '🦊' => out.push_str("[selfware]"),
            '💾' => out.push_str("[disk]"),
            '⚡' => out.push_str("[!]"),
            '📊' => out.push_str("[stats]"),
            '💭' => out.push_str("[think]"),
            '🔄' | '🔁' => out.push_str("[sync]"),
            '📚' => out.push_str("[docs]"),
            '📝' => out.push_str("[step]"),
            '📋' => out.push_str("[clip]"),
            '🔧' | '🛠' | '🔨' => out.push_str("[tool]"),
            '🌱' | '🌿' | '🍃' | '🌳' | '🌾' | '🍂' | '🌸' | '✿' | '❀' => {
                out.push_str("[garden]")
            }
            '🔍' => out.push_str("[search]"),
            '📦' => out.push_str("[box]"),
            '🛡' | '🔒' => out.push_str("[shield]"),
            '🖱' => out.push_str("[mouse]"),
            '🖼' => out.push_str("[img]"),
            '📥' => out.push_str("[in]"),
            '📨' => out.push_str("[queue]"),
            '⏳' => out.push_str("[wait]"),
            '⏹' => out.push_str("[stop]"),
            '❓' => out.push_str("[?]"),
            '🎛' => out.push_str("[orch]"),
            '🔌' => out.push_str("[net]"),
            '👑' => out.push_str("[coord]"),
            '🧹' | '🗑' => out.push_str("[clean]"),
            '📁' => out.push_str("[dir]"),
            '📄' => out.push_str("[file]"),
            '🔗' => out.push_str("[link]"),
            '💬' => out.push_str("[chat]"),
            '🖥' => out.push_str("[term]"),
            '📜' => out.push_str("[log]"),
            '⚙' => out.push_str("[cfg]"),
            '🚀' => out.push_str("[go]"),
            '❄' => out.push_str("[frost]"),

            // Progress, block, spinner, and circle glyphs
            '█' | '▓' | '▉' | '▊' | '▋' => out.push('#'),
            '▌' => out.push('|'),
            '▒' => out.push('='),
            '░' | '▍' | '▎' | '▏' => out.push('.'),
            '▁' | '▂' | '▃' | '▄' | '▅' | '▆' | '▇' => out.push('#'),
            '●' => out.push('*'),
            '○' | '◌' | '◯' | '◐' | '◑' | '◓' | '◔' | '◕' => out.push('o'),
            '\u{2800}'..='\u{28FF}' => out.push('*'),

            // Common precomposed Latin accented characters
            'À' | 'Á' | 'Â' | 'Ã' | 'Ä' | 'Å' => out.push('A'),
            'Æ' => out.push_str("AE"),
            'Ç' => out.push('C'),
            'È' | 'É' | 'Ê' | 'Ë' => out.push('E'),
            'Ì' | 'Í' | 'Î' | 'Ï' => out.push('I'),
            'Ñ' => out.push('N'),
            'Ò' | 'Ó' | 'Ô' | 'Õ' | 'Ö' | 'Ø' => out.push('O'),
            'Ù' | 'Ú' | 'Û' | 'Ü' => out.push('U'),
            'Ý' => out.push('Y'),
            'ß' => out.push_str("ss"),
            'à' | 'á' | 'â' | 'ã' | 'ä' | 'å' => out.push('a'),
            'æ' => out.push_str("ae"),
            'ç' => out.push('c'),
            'è' | 'é' | 'ê' | 'ë' => out.push('e'),
            'ì' | 'í' | 'î' | 'ï' => out.push('i'),
            'ñ' => out.push('n'),
            'ò' | 'ó' | 'ô' | 'õ' | 'ö' | 'ø' => out.push('o'),
            'ù' | 'ú' | 'û' | 'ü' => out.push('u'),
            'ý' | 'ÿ' => out.push('y'),

            // Fallback for any other non-ASCII codepoint (e.g. CJK or rare emoji):
            // drop zero-width marks, map visible glyphs to '?' so `out.is_ascii()` holds.
            other => {
                if unicode_width::UnicodeWidthChar::width(other).unwrap_or(0) > 0 {
                    out.push('?');
                }
            }
        }
    }
    debug_assert!(out.is_ascii());
    out
}

/// Word-preserving, UTF-8 and display-width safe line wrapper.
///
/// Guarantees:
/// - Never panics on multi-byte UTF-8, emoji, CJK, or narrow widths (`max_cols = 1..40`).
/// - Preserves paragraph breaks (`\n`) and reasonable leading indentation (`< max_cols / 3`).
/// - Splits any single token wider than `max_cols` on display-width cluster boundaries so
///   every returned line fits within `max_cols` display columns (for `max_cols >= 2`).
pub fn wrap_preserving_words_for_width(text: &str, max_cols: usize) -> Vec<String> {
    if max_cols == 0 {
        return Vec::new();
    }
    if text.is_empty() {
        return vec![String::new()];
    }

    let mut out = Vec::new();
    for raw_line in text.split('\n') {
        let logical = raw_line.trim_end_matches('\r');
        if logical.trim().is_empty() {
            out.push(String::new());
            continue;
        }

        let leading_spaces = logical.chars().take_while(|&c| c == ' ').count();
        let keep_indent = if leading_spaces < max_cols / 3 {
            leading_spaces
        } else {
            0
        };
        let indent_str = " ".repeat(keep_indent);
        let avail = max_cols.saturating_sub(keep_indent).max(1);

        let mut current = String::new();
        let mut current_w = 0usize;

        for word in logical.split_whitespace() {
            let word_w = crate::ui::components::visible_width(word);
            if current_w == 0 && word_w <= avail {
                current.push_str(word);
                current_w = word_w;
            } else if current_w > 0 && current_w + 1 + word_w <= avail {
                current.push(' ');
                current.push_str(word);
                current_w += 1 + word_w;
            } else if word_w <= avail {
                out.push(format!("{indent_str}{current}"));
                current.clear();
                current.push_str(word);
                current_w = word_w;
            } else {
                // Single token exceeds `avail`: flush current line first, then chunk safely.
                if current_w > 0 {
                    out.push(format!("{indent_str}{current}"));
                    current.clear();
                    current_w = 0;
                }
                let plain_word = strip_ansi_if_no_color(word, true);
                let mut rem = plain_word.as_str();
                while !rem.is_empty() {
                    let chunk = crate::ui::components::truncate_to_display_width(rem, avail);
                    if chunk.is_empty() {
                        // Happens only when `avail == 1` and next glyph is 2 columns wide:
                        // drop indent if present, else advance 1 char so forward progress is guaranteed.
                        if keep_indent > 0 {
                            let wider =
                                crate::ui::components::truncate_to_display_width(rem, max_cols);
                            if !wider.is_empty() {
                                rem = &rem[wider.len()..];
                                out.push(wider);
                                continue;
                            }
                        }
                        let step = rem.chars().next().map_or(rem.len(), char::len_utf8);
                        out.push(rem[..step].to_string());
                        rem = &rem[step..];
                        continue;
                    }
                    let chunk_len = chunk.len();
                    rem = &rem[chunk_len..];
                    if !rem.is_empty() {
                        out.push(format!("{indent_str}{chunk}"));
                    } else {
                        current_w = crate::ui::components::visible_width(&chunk);
                        current = chunk;
                    }
                }
            }
        }

        if !current.is_empty() {
            out.push(format!("{indent_str}{current}"));
        }
    }

    out
}

#[cfg(test)]
#[path = "../../tests/unit/ui/theme/theme_test.rs"]
mod tests;

#[cfg(test)]
mod p1_4_accessibility_profile_tests {
    use super::*;
    use std::collections::HashMap;

    #[test]
    fn detect_from_lookup_honors_no_color_ascii_reduced_motion_columns_and_keyboard_only() {
        // 1. Default clean UTF-8 terminal at 100 cols
        let base_env: HashMap<&str, &str> =
            HashMap::from([("TERM", "xterm-256color"), ("LANG", "en_US.UTF-8")]);
        let p = TerminalAccessibilityProfile::detect_from_lookup(
            |k| base_env.get(k).map(|v| (*v).to_string()),
            Some(100),
            true,
        );
        assert!(!p.no_color);
        assert!(!p.ascii_only);
        assert!(!p.reduced_motion);
        assert_eq!(p.columns, 100);
        assert!(!p.is_narrow());
        assert!(p.keyboard_only);

        // 2. Empty `NO_COLOR=""` still activates `no_color` per https://no-color.org/
        let empty_nc: HashMap<&str, &str> =
            HashMap::from([("TERM", "xterm-256color"), ("NO_COLOR", "")]);
        let p_nc = TerminalAccessibilityProfile::detect_from_lookup(
            |k| empty_nc.get(k).map(|v| (*v).to_string()),
            Some(80),
            true,
        );
        assert!(p_nc.no_color);

        // 3. `TERM=dumb` activates no_color, ascii_only, reduced_motion, and mouse-capture bypass
        let dumb_env: HashMap<&str, &str> = HashMap::from([("TERM", "dumb")]);
        let p_dumb = TerminalAccessibilityProfile::detect_from_lookup(
            |k| dumb_env.get(k).map(|v| (*v).to_string()),
            Some(40),
            true,
        );
        assert!(p_dumb.no_color);
        assert!(p_dumb.ascii_only);
        assert!(p_dumb.reduced_motion);
        assert!(p_dumb.is_narrow());
        assert!(is_keyboard_only_env_requested(|k| {
            dumb_env.get(k).map(|v| (*v).to_string())
        }));

        // 4. `LANG=C`, `LC_ALL=C`, and `LC_CTYPE=POSIX` must NEVER auto-enable `ascii_only`,
        //    and falsy `SELFWARE_ASCII` values (`0`, `false`, `no`, `off`, `""`) evaluate to `false`.
        for (var, val) in [
            ("LC_ALL", "C"),
            ("LC_CTYPE", "POSIX"),
            ("LANG", "C"),
            ("LANG", "C.UTF-8"),
            ("LANG", "en_GB.utf8"),
            ("SELFWARE_ASCII", "0"),
            ("SELFWARE_ASCII", "false"),
            ("SELFWARE_ASCII", "no"),
            ("SELFWARE_ASCII", "off"),
            ("SELFWARE_ASCII", ""),
        ] {
            let env_map: HashMap<&str, &str> =
                HashMap::from([("TERM", "xterm-256color"), (var, val)]);
            let prof = TerminalAccessibilityProfile::detect_from_lookup(
                |k| env_map.get(k).map(|v| (*v).to_string()),
                Some(80),
                true,
            );
            assert!(!prof.ascii_only, "{var}={val} must not enable ascii_only");
        }

        // 4b. Column width priority: `SELFWARE_COLUMNS` > live `detected_cols` > `COLUMNS` > 80.
        let cols_env: HashMap<&str, &str> =
            HashMap::from([("TERM", "xterm-256color"), ("COLUMNS", "132")]);
        let p_live_wins = TerminalAccessibilityProfile::detect_from_lookup(
            |k| cols_env.get(k).map(|v| (*v).to_string()),
            Some(92),
            true,
        );
        assert_eq!(
            p_live_wins.columns, 92,
            "live terminal size must outrank stale COLUMNS env var"
        );
        let p_cols_fallback = TerminalAccessibilityProfile::detect_from_lookup(
            |k| cols_env.get(k).map(|v| (*v).to_string()),
            None,
            true,
        );
        assert_eq!(
            p_cols_fallback.columns, 132,
            "COLUMNS env var is used when live terminal size is unavailable"
        );

        // 5. `SELFWARE_ASCII=yes`, `REDUCE_MOTION=1`, `SELFWARE_COLUMNS=44`, `SELFWARE_KEYBOARD_ONLY=1`
        let custom_env: HashMap<&str, &str> = HashMap::from([
            ("TERM", "xterm-256color"),
            ("SELFWARE_ASCII", "yes"),
            ("REDUCE_MOTION", "1"),
            ("SELFWARE_COLUMNS", "44"),
            ("COLUMNS", "120"),
            ("SELFWARE_KEYBOARD_ONLY", "1"),
        ]);
        let p_custom = TerminalAccessibilityProfile::detect_from_lookup(
            |k| custom_env.get(k).map(|v| (*v).to_string()),
            Some(90),
            true,
        );
        assert!(p_custom.ascii_only);
        assert!(p_custom.reduced_motion);
        assert_eq!(p_custom.columns, 44);
        assert!(p_custom.is_narrow());
        assert!(p_custom.keyboard_only);
        assert!(is_keyboard_only_env_requested(|k| {
            custom_env.get(k).map(|v| (*v).to_string())
        }));

        // 6. `UiConfig.animations == false` activates reduced_motion (and color override helper)
        let ui_cfg = crate::config::UiConfig {
            animations: false,
            ..Default::default()
        };
        let p_ui = p.with_ui_config(&ui_cfg);
        assert!(p_ui.reduced_motion);
        let p_ui_color = p.with_ui_animations_color_override(false);
        assert!(p_ui_color.reduced_motion && p_ui_color.no_color);
    }

    #[test]
    fn sanitize_for_ascii_maps_all_required_glyphs_to_strict_7bit_ascii() {
        let sample =
            "┌─┬─┐ │box│ ╰═╯ · • ▪ ▸ ▶ → ⟶ ⇒ ← … — – ✅ ✓ ✔ ⚠️ ⚠ ❌ ✗ ✘ 🦊 💾 ⚡ カタカナ café";
        let ascii = sanitize_for_ascii(sample);
        assert!(ascii.is_ascii(), "must be strictly 7-bit ASCII: {ascii:?}");
        assert!(ascii.contains("+-+-+ |box| +=+"));
        assert!(ascii.contains("* * * > > -> -> -> <- ... -- -"));
        assert!(ascii.contains("[OK] [OK] [OK] [WARN] [WARN] [ERR] [ERR] [ERR]"));
        assert!(ascii.contains("[selfware] [disk] [!]"));
        assert!(ascii.contains("cafe"));
    }

    #[test]
    fn strip_ansi_if_no_color_removes_all_csi_and_osc_sequences() {
        let colored = "\x1b[32m✔\x1b[0m \x1b[1;38;2;212;163;115mSelfware\x1b[0m \x1b]8;;https://selfware.design\x07link\x1b]8;;\x07";
        assert_eq!(strip_ansi_if_no_color(colored, false), colored);
        let stripped = strip_ansi_if_no_color(colored, true);
        assert!(
            !stripped.contains('\x1b'),
            "no ESC bytes allowed: {stripped:?}"
        );
        assert_eq!(stripped, "✔ Selfware link");
    }

    #[test]
    fn wrap_preserving_words_for_width_is_utf8_safe_and_never_overflows_narrow_columns() {
        let text = "  Selfware sizes local models using measured RAM/VRAM and exact byte math — http://127.0.0.1:7777/panel/very/long/endpoint/path 🦊 正在分析大型仓库结构并检查所有模块依赖关系";
        for cols in [20usize, 28, 36, 40, 50] {
            let lines = wrap_preserving_words_for_width(text, cols);
            assert!(!lines.is_empty());
            for line in &lines {
                let w = crate::ui::components::visible_width(line);
                assert!(
                    w <= cols,
                    "wrapped line width {w} exceeded max_cols={cols}: {line:?}"
                );
            }
        }
    }
}
