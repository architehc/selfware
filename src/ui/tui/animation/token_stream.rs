//! Token Stream Visualization
//!
//! Shows tokens flowing through a stream with:
//! - Wave background animation
//! - Token particles of different sizes
//! - Color-coded by token size

use super::{colors, Animation};
use ratatui::{
    buffer::Buffer,
    layout::Rect,
    style::{Color, Modifier, Style},
    widgets::Widget,
};
use std::collections::VecDeque;

/// Token size categories
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum TokenSize {
    /// Small tokens (1K-10K)
    Small,
    /// Medium tokens (10K-100K)
    Medium,
    /// Large tokens (100K-500K)
    Large,
    /// Massive tokens (500K+)
    Massive,
}

impl TokenSize {
    /// Get the symbol for this token size
    pub fn symbol(&self) -> &'static str {
        match self {
            TokenSize::Small => "●",
            TokenSize::Medium => "◆",
            TokenSize::Large => "▲",
            TokenSize::Massive => "★",
        }
    }

    /// Get the color for this token size
    pub fn color(&self) -> Color {
        match self {
            TokenSize::Small => colors::SECONDARY, // Blue
            TokenSize::Medium => colors::ACCENT,   // Mint
            TokenSize::Large => colors::WARNING,   // Yellow
            TokenSize::Massive => colors::PRIMARY, // Coral
        }
    }

    /// Create TokenSize from a token count
    pub fn from_count(count: u64) -> Self {
        if count >= 500_000 {
            TokenSize::Massive
        } else if count >= 100_000 {
            TokenSize::Large
        } else if count >= 10_000 {
            TokenSize::Medium
        } else {
            TokenSize::Small
        }
    }
}

/// A single token particle in the stream
#[derive(Debug, Clone)]
struct TokenParticle {
    /// Horizontal position (0.0 to 1.0)
    position: f32,
    /// Movement speed (position units per second)
    speed: f32,
    /// Token size category
    size: TokenSize,
    /// Vertical offset for wave effect
    wave_offset: f32,
}

/// Animated token stream visualization
pub struct TokenStream {
    /// Active token particles
    particles: VecDeque<TokenParticle>,
    /// Maximum particles to show
    max_particles: usize,
    /// Wave animation phase
    wave_phase: f32,
    /// Total tokens processed
    total_tokens: u64,
    /// Tokens per second rate
    tokens_per_second: f64,
    /// Auto-spawn particles based on rate
    auto_spawn: bool,
    /// Time since last auto-spawn
    spawn_timer: f32,
}

impl TokenStream {
    pub fn new(max_particles: usize) -> Self {
        Self {
            particles: VecDeque::new(),
            max_particles,
            wave_phase: 0.0,
            total_tokens: 0,
            tokens_per_second: 0.0,
            auto_spawn: true,
            spawn_timer: 0.0,
        }
    }

    pub fn with_auto_spawn(mut self, auto: bool) -> Self {
        self.auto_spawn = auto;
        self
    }

    /// Add a token particle to the stream
    pub fn add_token(&mut self, size: TokenSize) {
        if self.particles.len() >= self.max_particles {
            self.particles.pop_front();
        }

        // Random speed variation
        let base_speed = 0.3;
        let speed_variation = (self.particles.len() as f32 * 0.1) % 0.2;
        let speed = base_speed + speed_variation;

        // Random wave offset
        let wave_offset = (self.particles.len() as f32 * 0.5) % std::f32::consts::PI;

        self.particles.push_back(TokenParticle {
            position: 0.0,
            speed,
            size,
            wave_offset,
        });
    }

    /// Set the tokens per second rate
    pub fn set_rate(&mut self, rate: f64) {
        self.tokens_per_second = rate;
    }

    /// Set total tokens processed
    pub fn set_total(&mut self, total: u64) {
        self.total_tokens = total;
    }

    /// Get total tokens
    pub fn total_tokens(&self) -> u64 {
        self.total_tokens
    }

    /// Get current rate
    pub fn rate(&self) -> f64 {
        self.tokens_per_second
    }

    /// Get particle count
    pub fn particle_count(&self) -> usize {
        self.particles.len()
    }
}

impl Animation for TokenStream {
    fn update(&mut self, delta_time: f32) {
        // Update wave phase
        self.wave_phase += delta_time * 3.0;
        if self.wave_phase > std::f32::consts::PI * 2.0 {
            self.wave_phase -= std::f32::consts::PI * 2.0;
        }

        // Update particle positions
        for particle in &mut self.particles {
            particle.position += particle.speed * delta_time;
        }

        // Remove particles that have exited
        self.particles.retain(|p| p.position < 1.5);

        // Auto-spawn based on rate
        if self.auto_spawn && self.tokens_per_second > 0.0 {
            self.spawn_timer += delta_time;
            let spawn_interval = 1.0 / (self.tokens_per_second as f32 / 1000.0).max(0.1);

            if self.spawn_timer >= spawn_interval {
                self.spawn_timer = 0.0;
                // Spawn particle based on recent activity
                let size = TokenSize::from_count(self.total_tokens / 10);
                self.add_token(size);
            }
        }
    }

    fn is_complete(&self) -> bool {
        false // Token streams don't complete
    }
}

impl Widget for &TokenStream {
    fn render(self, area: Rect, buf: &mut Buffer) {
        if area.width < 5 || area.height < 3 {
            return;
        }

        // Wave symbols for background
        let wave_symbols = ["≋", "≈", "∿", "~"];

        // Draw wave background
        for x in area.x..area.x + area.width {
            let wave_idx = ((x as f32 + self.wave_phase * 5.0) as usize) % wave_symbols.len();
            let wave_color = Color::Rgb(0x25, 0x25, 0x3D);

            for y in area.y..area.y + area.height {
                // Alternate wave patterns vertically
                let symbol_idx = (wave_idx + (y - area.y) as usize) % wave_symbols.len();
                buf[(x, y)]
                    .set_symbol(wave_symbols[symbol_idx])
                    .set_style(Style::default().fg(wave_color));
            }
        }

        // Draw particles
        let center_y = area.y + area.height / 2;

        for particle in &self.particles {
            if !particle.position.is_finite() || particle.position < 0.0 {
                continue;
            }
            let rel_x = (particle.position * area.width as f32).floor() as u32;
            if rel_x < u32::from(area.width) {
                let x = area.x + rel_x as u16;
                // Calculate vertical position with wave effect
                let wave = (self.wave_phase + particle.wave_offset).sin();
                let y_offset = (wave * (area.height as f32 / 4.0)) as i16;
                let y = (center_y as i16 + y_offset)
                    .clamp(area.y as i16, (area.y + area.height - 1) as i16)
                    as u16;

                let symbol = particle.size.symbol();
                let color = particle.size.color();

                // Draw particle with glow effect
                buf[(x, y)]
                    .set_symbol(symbol)
                    .set_style(Style::default().fg(color).add_modifier(Modifier::BOLD));

                // Glow on sides
                if x > area.x {
                    buf[(x - 1, y)]
                        .set_symbol("·")
                        .set_style(Style::default().fg(color));
                }
                if x < area.x + area.width - 1 {
                    buf[(x + 1, y)]
                        .set_symbol("·")
                        .set_style(Style::default().fg(color));
                }
            }
        }

        // Draw stats at bottom using set_stringn so wide emoji sets cell skip properly
        if area.height > 2 {
            let prefix = if crate::ui::style::is_ascii_mode() {
                "*"
            } else {
                "💫"
            };
            let sep = if crate::ui::style::is_ascii_mode() {
                "|"
            } else {
                "│"
            };
            let stats = format!(
                "{} {} tok/s {} {} total",
                prefix,
                self.tokens_per_second as u64,
                sep,
                if self.total_tokens >= 1_000_000 {
                    format!("{:.1}M", self.total_tokens as f64 / 1_000_000.0)
                } else if self.total_tokens >= 1_000 {
                    format!("{}K", self.total_tokens / 1_000)
                } else {
                    format!("{}", self.total_tokens)
                }
            );

            let stats_y = area.y + area.height - 1;
            buf.set_stringn(
                area.x,
                stats_y,
                &stats,
                area.width as usize,
                Style::default().fg(Color::Gray),
            );
        }
    }
}

#[cfg(test)]
#[path = "../../../../tests/unit/ui/tui/animation/token_stream/token_stream_test.rs"]
mod tests;
