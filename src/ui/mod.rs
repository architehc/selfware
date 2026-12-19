//! Selfware UI System
//!
//! A personal, artisanal terminal interface for your local AI workshop.
//! Built around the philosophy: software you own, software that knows you,
//! software that lasts.

#![allow(unused_imports)]

pub mod animations;
pub mod banners;
pub mod components;
pub mod garden;
pub mod loading_phrases;
pub mod mascot;
pub mod spinner;
pub mod sticky_bar;
pub mod style;
pub mod task_display;
pub mod theme;

pub use components::{
    frame_safe, render_header, render_task_complete, render_task_start, truncate_to_display_width,
    truncate_with_ellipsis_width, tui_safe_lines, tui_safe_text, visible_width, WorkshopContext,
};
pub use garden::{
    bed_display_name, build_garden_from_path, garden_status_short, render_plant, scan_directory,
    DigitalGarden, GardenBed, GardenPlant, GrowthStage, PlantType, Season,
};
pub use spinner::{
    fit_spinner_line_for_profile, format_spinner_completion_line, format_spinner_static_start_line,
    should_animate_spinner, spinner_frames_for_profile, stop_icon, stop_icon_for_profile,
    supports_ansi, supports_color, StopKind, TerminalSpinner, ASCII_SPINNER_FRAMES,
};
pub use sticky_bar::{
    active_bash_count, bash_finished, bash_started, fmt_elapsed, fmt_tokens,
    is_active as is_sticky_bar_active, BashGuard, StickyBar, StickyState,
};
pub use style::{Glyphs, SelfwareStyle};
pub use task_display::TaskDisplay;
pub use theme::{
    apply_ui_accessibility_config, available_themes, current_theme, current_theme_id,
    is_ascii_only_enabled, is_keyboard_only_env_requested, is_keyboard_only_mouse_disabled,
    is_no_color_enabled, is_reduced_motion_enabled, sanitize_for_ascii, set_ascii_only_enabled,
    set_keyboard_only_enabled, set_no_color_enabled, set_reduced_motion_enabled, set_theme,
    strip_ansi_if_no_color, theme_colors, theme_from_name, wrap_preserving_words_for_width,
    TerminalAccessibilityProfile, ThemeColors, ThemeId,
};

// TUI and demo modules
#[cfg(feature = "tui")]
pub mod demo;
#[cfg(feature = "tui")]
pub mod tui;
