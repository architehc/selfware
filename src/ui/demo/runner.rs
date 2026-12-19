//! Demo Runner
//!
//! Orchestrates demo scenario execution with animation coordination.

use super::{DemoConfig, DemoEvent};
use crate::ui::theme::{is_reduced_motion_enabled, TerminalAccessibilityProfile};
use crate::ui::tui::animation::{
    agent_avatar::{ActivityLevel, AgentAvatar, AgentRole},
    message_flow::{MessageFlow, MessageFlowManager, MessageType},
    particles::ParticleSystem,
    progress::AnimatedProgressBar,
    token_stream::TokenStream,
    Animation, AnimationManager,
};
use std::collections::HashMap;
use std::time::{Duration, Instant};

fn explicit_reduced_motion_active() -> bool {
    if is_reduced_motion_enabled() {
        return true;
    }
    if std::env::var("TERM")
        .ok()
        .is_some_and(|t| t.trim().eq_ignore_ascii_case("dumb"))
    {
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

/// Current state of the demo
#[derive(Debug, Clone, PartialEq, Eq)]
pub enum DemoState {
    /// Not yet started
    Idle,
    /// Running a scenario
    Running,
    /// Paused mid-execution
    Paused,
    /// Scenario completed
    Completed,
    /// Error occurred
    Error(String),
}

/// Demo scenario trait
pub trait DemoScenario: Send + Sync {
    /// Get scenario name
    fn name(&self) -> &str;

    /// Get scenario description
    fn description(&self) -> &str;

    /// Get total number of stages
    fn total_stages(&self) -> usize;

    /// Initialize the scenario
    fn initialize(&mut self, runner: &mut DemoRunner);

    /// Execute the next stage
    fn execute_stage(&mut self, stage: usize, runner: &mut DemoRunner) -> bool;

    /// Clean up after completion
    fn cleanup(&mut self, runner: &mut DemoRunner);
}

/// Demo runner that coordinates scenario execution
pub struct DemoRunner {
    /// Configuration
    config: DemoConfig,
    /// Current state
    state: DemoState,
    /// Current scenario name
    scenario_name: Option<String>,
    /// Current stage
    current_stage: usize,
    /// Total stages
    total_stages: usize,
    /// Start time
    start_time: Option<Instant>,
    /// Event history
    events: Vec<DemoEvent>,
    /// Animation manager
    animation_manager: AnimationManager,
    /// Particle system
    particle_system: ParticleSystem,
    /// Message flow manager
    message_flow_manager: MessageFlowManager,
    /// Token stream visualization
    token_stream: TokenStream,
    /// Progress bar
    progress_bar: AnimatedProgressBar,
    /// Agent avatars
    agents: HashMap<String, AgentAvatar>,
    /// Explicit reduced-motion latch freezing demo animations at deterministic static frames
    reduced_motion: bool,
}

impl DemoRunner {
    /// Create a new demo runner
    pub fn new(config: DemoConfig) -> Self {
        let reduced_motion = explicit_reduced_motion_active();
        let mut animation_manager = AnimationManager::new();
        animation_manager.set_reduced_motion(reduced_motion);
        Self {
            config: config.clone(),
            state: DemoState::Idle,
            scenario_name: None,
            current_stage: 0,
            total_stages: 0,
            start_time: None,
            events: Vec::new(),
            animation_manager,
            particle_system: ParticleSystem::new(config.max_particles),
            message_flow_manager: MessageFlowManager::new(),
            token_stream: TokenStream::new(50),
            progress_bar: AnimatedProgressBar::new(0.0).animated(!reduced_motion),
            agents: HashMap::new(),
            reduced_motion,
        }
    }

    /// Builder setting explicit `reduced_motion` mode on this demo runner.
    pub fn with_reduced_motion(mut self, reduced_motion: bool) -> Self {
        self.set_reduced_motion(reduced_motion);
        self
    }

    /// Enable or disable reduced-motion mode, freezing progress/avatar/particle animations
    /// at deterministic static frames and skipping decorative delays when active.
    pub fn set_reduced_motion(&mut self, reduced_motion: bool) {
        self.reduced_motion = reduced_motion;
        let active = self.is_reduced_motion();
        self.animation_manager.set_reduced_motion(active);
        if active {
            self.particle_system.clear();
            let ratio = self.progress();
            self.progress_bar = AnimatedProgressBar::new(ratio).animated(false);
        }
    }

    /// True when reduced motion is active via runner override, global UI config latch, or env.
    pub fn is_reduced_motion(&self) -> bool {
        self.reduced_motion || explicit_reduced_motion_active()
    }

    /// Effective stage delay: `Duration::ZERO` when `is_reduced_motion()` is active so
    /// demo runs never sleep solely for decorative animation pacing.
    pub fn effective_step_delay(&self) -> Duration {
        if self.is_reduced_motion() {
            Duration::ZERO
        } else {
            self.config.step_delay
        }
    }

    /// Start a demo scenario
    pub fn start(&mut self, scenario: &mut dyn DemoScenario) {
        self.scenario_name = Some(scenario.name().to_string());
        self.total_stages = scenario.total_stages();
        self.current_stage = 0;
        self.start_time = Some(Instant::now());
        self.state = DemoState::Running;
        self.events.clear();

        self.emit_event(DemoEvent::ScenarioStarted {
            name: scenario.name().to_string(),
        });

        scenario.initialize(self);
    }

    /// Execute the next stage
    pub fn next_stage(&mut self, scenario: &mut dyn DemoScenario) -> bool {
        if self.state != DemoState::Running {
            return false;
        }

        if self.current_stage >= self.total_stages {
            self.complete(scenario);
            return false;
        }

        let success = scenario.execute_stage(self.current_stage, self);

        if success {
            self.emit_event(DemoEvent::StageCompleted {
                stage: self.current_stage,
                total: self.total_stages,
            });

            self.current_stage += 1;
            let ratio = self.current_stage as f32 / self.total_stages.max(1) as f32;
            if self.is_reduced_motion() {
                self.progress_bar = AnimatedProgressBar::new(ratio).animated(false);
            } else {
                self.progress_bar.set_progress(ratio);
            }
        }

        success
    }

    /// Complete the scenario
    fn complete(&mut self, scenario: &mut dyn DemoScenario) {
        let duration = self
            .start_time
            .map(|t| t.elapsed().as_secs_f32())
            .unwrap_or(0.0);

        self.emit_event(DemoEvent::ScenarioCompleted {
            duration_secs: duration,
        });

        scenario.cleanup(self);
        self.state = DemoState::Completed;
    }

    /// Pause execution
    pub fn pause(&mut self) {
        if self.state == DemoState::Running {
            self.state = DemoState::Paused;
            self.animation_manager.toggle_pause();
        }
    }

    /// Resume execution
    pub fn resume(&mut self) {
        if self.state == DemoState::Paused {
            self.state = DemoState::Running;
            self.animation_manager.toggle_pause();
        }
    }

    /// Reset the runner
    pub fn reset(&mut self) {
        self.state = DemoState::Idle;
        self.scenario_name = None;
        self.current_stage = 0;
        self.total_stages = 0;
        self.start_time = None;
        self.events.clear();
        self.agents.clear();
        self.particle_system.clear();
        self.message_flow_manager = MessageFlowManager::new();
        self.progress_bar = AnimatedProgressBar::new(0.0).animated(!self.is_reduced_motion());
    }

    /// Update all animations (frozen at deterministic static frames when reduced motion is active).
    pub fn update(&mut self, delta_time: f32) {
        if self.is_reduced_motion() {
            self.particle_system.clear();
            return;
        }
        let adjusted_delta = delta_time * self.config.speed_multiplier;

        self.animation_manager.update(adjusted_delta);
        self.particle_system.update(adjusted_delta);
        self.message_flow_manager.update(adjusted_delta);
        self.token_stream.update(adjusted_delta);
        self.progress_bar.update(adjusted_delta);

        for avatar in self.agents.values_mut() {
            avatar.update(adjusted_delta);
        }
    }

    /// Profile-aware animation update honoring `profile.reduced_motion`.
    pub fn update_with_profile(&mut self, delta_time: f32, profile: &TerminalAccessibilityProfile) {
        if profile.reduced_motion || self.is_reduced_motion() {
            self.particle_system.clear();
            return;
        }
        self.update(delta_time);
    }

    // === Agent Management ===

    /// Add an agent to the demo
    pub fn add_agent(&mut self, id: &str, role: AgentRole) {
        let avatar = AgentAvatar::new(role).with_name(id);
        self.agents.insert(id.to_string(), avatar);
    }

    /// Set agent activity level
    pub fn set_agent_activity(&mut self, id: &str, level: ActivityLevel) {
        if let Some(avatar) = self.agents.get_mut(id) {
            avatar.set_activity(level);
        }
    }

    /// Add tokens to an agent
    pub fn add_agent_tokens(&mut self, id: &str, tokens: u64) {
        if let Some(avatar) = self.agents.get_mut(id) {
            avatar.add_tokens(tokens);
        }

        self.emit_event(DemoEvent::TokensProcessed {
            count: tokens,
            rate: tokens as f64 / 0.016, // Assume 60fps
        });
    }

    /// Get agent avatar reference
    pub fn agent(&self, id: &str) -> Option<&AgentAvatar> {
        self.agents.get(id)
    }

    // === Message Flow ===

    /// Send a message between agents
    pub fn send_message(
        &mut self,
        from: &str,
        to: &str,
        msg_type: MessageType,
        from_pos: (f32, f32),
        to_pos: (f32, f32),
    ) {
        if !self.is_reduced_motion() {
            let flow = MessageFlow::new(from_pos, to_pos, msg_type);
            self.message_flow_manager.add(flow);
        }

        self.emit_event(DemoEvent::MessageSent {
            from: from.to_string(),
            to: to.to_string(),
            msg_type: format!("{:?}", msg_type),
        });
    }

    // === Particle Effects ===

    /// Trigger a sparkle effect
    pub fn sparkle(&mut self, x: f32, y: f32, count: usize) {
        if self.config.particles_enabled {
            if !self.is_reduced_motion() {
                self.particle_system.sparkle(x, y, count);
            }
            self.emit_event(DemoEvent::EffectTriggered {
                effect_type: "sparkle".to_string(),
                x,
                y,
            });
        }
    }

    /// Trigger an explosion effect
    pub fn explode(&mut self, x: f32, y: f32, count: usize) {
        if self.config.particles_enabled {
            if !self.is_reduced_motion() {
                self.particle_system.explode(x, y, count);
            }
            self.emit_event(DemoEvent::EffectTriggered {
                effect_type: "explode".to_string(),
                x,
                y,
            });
        }
    }

    /// Trigger a celebration effect
    pub fn celebrate(&mut self, x: f32, y: f32) {
        if self.config.particles_enabled {
            if !self.is_reduced_motion() {
                self.particle_system.celebrate(x, y);
            }
            self.emit_event(DemoEvent::EffectTriggered {
                effect_type: "celebrate".to_string(),
                x,
                y,
            });
        }
    }

    // === Token Stream ===

    /// Set token rate
    pub fn set_token_rate(&mut self, rate: f64) {
        self.token_stream.set_rate(rate);
    }

    /// Set total tokens
    pub fn set_total_tokens(&mut self, total: u64) {
        self.token_stream.set_total(total);
    }

    // === Event System ===

    /// Emit a demo event
    pub fn emit_event(&mut self, event: DemoEvent) {
        self.events.push(event);
    }

    /// Get event history
    pub fn events(&self) -> &[DemoEvent] {
        &self.events
    }

    // === Accessors ===

    pub fn state(&self) -> &DemoState {
        &self.state
    }

    pub fn current_stage(&self) -> usize {
        self.current_stage
    }

    pub fn total_stages(&self) -> usize {
        self.total_stages
    }

    pub fn progress(&self) -> f32 {
        if self.total_stages == 0 {
            0.0
        } else {
            self.current_stage as f32 / self.total_stages as f32
        }
    }

    pub fn elapsed(&self) -> Duration {
        self.start_time.map(|t| t.elapsed()).unwrap_or_default()
    }

    pub fn particle_system(&self) -> &ParticleSystem {
        &self.particle_system
    }

    pub fn message_flow_manager(&self) -> &MessageFlowManager {
        &self.message_flow_manager
    }

    pub fn token_stream(&self) -> &TokenStream {
        &self.token_stream
    }

    pub fn progress_bar(&self) -> &AnimatedProgressBar {
        &self.progress_bar
    }

    pub fn agents(&self) -> &HashMap<String, AgentAvatar> {
        &self.agents
    }

    pub fn config(&self) -> &DemoConfig {
        &self.config
    }
}

impl Default for DemoRunner {
    fn default() -> Self {
        Self::new(DemoConfig::default())
    }
}

#[cfg(test)]
#[path = "../../../tests/unit/ui/demo/runner/runner_test.rs"]
mod tests;

#[cfg(test)]
mod reduced_motion_runner_tests {
    use super::*;
    use ratatui::{buffer::Buffer, layout::Rect, widgets::Widget};

    struct ReducedMotionScenario;

    impl DemoScenario for ReducedMotionScenario {
        fn name(&self) -> &str {
            "rm-scenario"
        }

        fn description(&self) -> &str {
            "Reduced motion invariance scenario"
        }

        fn total_stages(&self) -> usize {
            4
        }

        fn initialize(&mut self, runner: &mut DemoRunner) {
            runner.add_agent("coder", AgentRole::Coder);
            runner.set_agent_activity("coder", ActivityLevel::Max);
            runner.set_token_rate(180.0);
            runner.set_total_tokens(2_048);
        }

        fn execute_stage(&mut self, _stage: usize, runner: &mut DemoRunner) -> bool {
            runner.sparkle(12.0, 4.0, 12);
            runner.explode(16.0, 5.0, 16);
            runner.celebrate(20.0, 6.0);
            runner.send_message(
                "coder",
                "reviewer",
                MessageType::Request,
                (2.0, 2.0),
                (40.0, 8.0),
            );
            true
        }

        fn cleanup(&mut self, _runner: &mut DemoRunner) {}
    }

    fn render_runner_snapshot(runner: &DemoRunner) -> Vec<(String, ratatui::style::Style)> {
        let area = Rect::new(0, 0, 60, 12);
        let mut buf = Buffer::empty(area);
        runner
            .progress_bar()
            .render(Rect::new(0, 0, 60, 1), &mut buf);
        if let Some(avatar) = runner.agent("coder") {
            avatar.render(Rect::new(0, 2, 24, 5), &mut buf);
        }
        runner
            .token_stream()
            .render(Rect::new(0, 8, 60, 2), &mut buf);
        runner.particle_system().render(area, &mut buf);
        runner.message_flow_manager().render(area, &mut buf);
        buf.content()
            .iter()
            .map(|c| (c.symbol().to_string(), c.style()))
            .collect()
    }

    #[test]
    fn demo_runner_reduced_motion_freezes_static_frames_and_zeros_decorative_step_delay() {
        let mut runner = DemoRunner::new(DemoConfig::default()).with_reduced_motion(true);
        let mut scenario = ReducedMotionScenario;
        assert!(runner.is_reduced_motion());
        assert_eq!(runner.effective_step_delay(), Duration::ZERO);

        runner.start(&mut scenario);
        assert!(runner.next_stage(&mut scenario));
        assert!(
            (runner.progress_bar().progress() - 0.25).abs() < f32::EPSILON,
            "reduced_motion must snap progress_bar immediately to deterministic stage ratio"
        );

        let rm_profile = TerminalAccessibilityProfile::for_test(false, false, true, 80);
        let baseline = render_runner_snapshot(&runner);
        for _ in 0..32 {
            std::thread::sleep(Duration::from_millis(2));
            runner.update(0.25);
            runner.update_with_profile(0.25, &rm_profile);
            assert_eq!(
                render_runner_snapshot(&runner),
                baseline,
                "DemoRunner widgets must remain frame-invariant across ticks under reduced_motion"
            );
        }
    }
}
