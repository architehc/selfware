//! Phi Fox Arena & Debt Slayer TUI Pane (`Ctrl+F` / `PaneType::PhiArena`).
//!
//! Brings Phi the Fox (Φ) into the native Rust `ratatui` TUI with:
//! - Live posture & emotion transitions driven by `.selfware/phi/activity`
//! - 10-viseme terminal mouth animation (`rest`, `mbp`, `etc`, `ai`, `e`, `o`, `u`, `fv`, `l_th`, `wq`)
//! - Gamified Verification Debt Boss HP bar, Grounded XP, `φ` streak multiplier, and quests
//! - Interactive Grounded Boss Battle Drills (`[b]` + `[1]`/`[2]`/`[3]`) built from real workspace symbols
//! - Persistent `.selfware/phi/arena_profile.json` progression & achievements with symlink/hardlink guards
//!
//! Honest status contract (`AGENTS.md` Rule 3):
//! - Activity captures are always labeled `TRUST: OBSERVED_SIGNALS`.
//! - Missing or stale captures never claim that unrun tests passed.

use crossterm::event::{KeyCode, KeyEvent, KeyModifiers};
use ratatui::{
    layout::{Alignment, Constraint, Direction, Layout, Rect},
    style::{Color, Modifier, Style},
    text::{Line, Span},
    widgets::{Block, Borders, Clear, Paragraph, Wrap},
    Frame,
};
use serde_json::Value;
use std::path::PathBuf;

pub use crate::phi::arena::{
    achievement_badge_title, classify_debt_boss_archetype, collect_workspace_landmarks,
    compute_debt_boss_state, generate_formal_drill, generate_formal_drill_in_workspace,
    generate_formal_drill_json, generate_formal_drill_json_in_workspace, generate_graph_drill,
    generate_graph_drill_in_workspace, generate_workspace_drill,
    is_drill_citation_grounded_in_workspace, load_arena_profile, save_arena_profile,
    update_arena_profile_locked, verify_phi_formal_invariants, BossBattleDrill, DebtBossState,
    LandmarkCandidate, PhiArenaProfile,
};
pub use crate::phi::viseme::{text_to_viseme_frames, word_to_viseme, Viseme};

const BRAILLE_SPARKS: [&str; 11] = ["⠁", "⠂", "⠄", "⡀", "⢀", "⠠", "⠐", "⠈", "✦", "✧", "φ"];

/// Interactive state for the Phi Fox Arena & Debt Slayer TUI pane.
pub struct PhiArenaPane {
    pub workspace_root: PathBuf,
    pub frame_tick: usize,
    pub god_mode: bool,
    pub emotion: String,
    pub laser_target: Option<String>,
    pub viseme_queue: Vec<Viseme>,
    pub peak_hp: u64,
    pub prev_raw_hp: Option<u64>,
    pub prev_failed_runs: Option<u64>,
    pub drill_damage: u64,
    pub streak: f64,
    pub activity: Value,
    pub boss: DebtBossState,
    pub profile: PhiArenaProfile,
    pub active_drill: Option<BossBattleDrill>,
    pub bot_log: Vec<(String, String)>,
    pub drill_seed: usize,
}

/// Action returned to the outer TUI event loop when a key is pressed in `PhiArenaPane`.
#[derive(Debug, Clone, PartialEq, Eq)]
pub enum PhiArenaAction {
    Close,
    Log(String),
    LaunchMission { label: String, prompt: String },
    ScoutEndpoint,
    RunGuardrailSuite,
}

/// Build a structured Phi Fox Meta-Agent mission prompt (`(label, prompt)`).
///
/// Supported modes:
/// - `"hunt"` (default): Cross-environment bug hunt combining `pty_shell`,
///   `screen_capture` + `vision_analyze`, container checks, and endpoint probes.
/// - `"screen"`: Visual screen & window reader mission (`screen_capture`,
///   `computer_window`, `vision_analyze`, `pty_shell`).
/// - `"terminal"`: Multi-terminal & background process manager mission (`pty_shell`
///   `list`/`start`/`send`/`read`/`status`/`close` + `process_list`).
pub fn build_phi_meta_agent_mission(mode: &str, extra_focus: Option<&str>) -> (String, String) {
    let focus_suffix = extra_focus
        .map(str::trim)
        .filter(|s| !s.is_empty())
        .map(|s| format!("\n\nAdditional user focus: {s}"))
        .unwrap_or_default();

    match mode.trim().to_ascii_lowercase().as_str() {
        "screen" | "visual" | "vision" => (
            "Phi Fox Meta-Agent: Visual Screen & Window Audit".to_string(),
            format!(
                "You are **Phi Fox (`🦊`)**, the visual & multi-terminal meta-agent.\n\
                 Execute a Visual Screen & Terminal Audit:\n\
                 1. Call `pty_shell` with `{{\"action\": \"list\"}}` and `computer_window` with `{{\"action\": \"list\"}}` to inventory active terminals and desktop windows.\n\
                 2. Call `screen_capture` to capture the live screen (falling back gracefully if running on a headless display) and inspect the resulting screenshot with `vision_analyze`.\n\
                 3. Report any frozen UI states, clipped terminal regions, layout anomalies, or cross-platform screen capture issues with exact `file:line` citations.{focus_suffix}"
            ),
        ),
        "terminal" | "terminals" | "pty" => (
            "Phi Fox Meta-Agent: Multi-Terminal Orchestrator".to_string(),
            format!(
                "You are **Phi Fox (`🦊`)**, the visual & multi-terminal meta-agent.\n\
                 Execute a Multi-Terminal & Process Orchestration pass:\n\
                 1. Call `pty_shell` with `{{\"action\": \"list\"}}` and `process_list` to enumerate all active PTY terminals and managed background processes.\n\
                 2. Start or inspect a diagnostic terminal session with `pty_shell` (`start` -> `send` -> `read` -> `status`) to verify shell health, working directory, and environment variables across the current OS.\n\
                 3. Summarize active terminal states, diagnose any stuck or failing commands, and clean up temporary sessions with `pty_shell` `{{\"action\": \"close\"}}`.{focus_suffix}"
            ),
        ),
        _ => (
            "Phi Fox Meta-Agent: Cross-Environment Visual & Terminal Bug Hunt".to_string(),
            format!(
                "You are **Phi Fox (`🦊`)**, the visual screen-reading and multi-terminal meta-agent.\n\
                 Your starter mission is to **find cross-environment bugs** across Windows, macOS, Linux, and container sandboxes using the configured OpenAI-compatible endpoint (or local FunctionGemma harness via `/endpoint scout`).\n\n\
                 Execute the following workflow:\n\
                 1. **Multi-Terminal & Environment Probe**: Use `pty_shell` (`{{\"action\": \"list\"}}`, then `{{\"action\": \"start\"}}` / `{{\"action\": \"send\"}}` / `{{\"action\": \"read\"}}`) and `process_list` to inspect the runtime OS, shell, display server, container availability, and configured endpoint connectivity.\n\
                 2. **Visual Screen Perception**: Use `screen_capture` (and `computer_window` / `vision_analyze` when a display is present) to visually verify terminal/UI state or confirm clean headless fallback behavior.\n\
                 3. **Cross-Environment Bug Hunt**: Audit and test code paths where Windows (`cmd.exe`/PowerShell, drive-letter paths `C:\\...`, `KeyEventKind::Release`, non-Unix PTY sessions), macOS, Linux (X11/Wayland/headless), and containers diverge.\n\
                 4. **Grounded Report**: Present every discovered bug or verified invariant with exact `file:line` citations, reproduction steps, and concrete fixes.{focus_suffix}"
            ),
        ),
    }
}

impl PhiArenaPane {
    pub fn new(workspace_root: PathBuf) -> Self {
        let profile = load_arena_profile(&workspace_root);
        let activity = crate::evolve::server::read_workspace_activity(&workspace_root);
        let boss = compute_debt_boss_state(&activity, 100, 0);
        let emotion = boss.emotion.clone();
        let prev_raw_hp = boss.obs_complete.then_some(boss.raw_hp);
        let prev_failed_runs = boss.obs_complete.then_some(boss.failed_runs);
        Self {
            workspace_root,
            frame_tick: 0,
            god_mode: false,
            emotion,
            laser_target: None,
            viseme_queue: Vec::new(),
            peak_hp: boss.max_hp,
            prev_raw_hp,
            prev_failed_runs,
            drill_damage: 0,
            streak: profile.best_streak.max(1.0),
            activity,
            boss,
            profile,
            active_drill: None,
            bot_log: vec![(
                "Phi".to_string(),
                "Ready on perch. Press [r] Red?, [d] Debt, [h] Hunt, [b] Boss Drill, [v] Proof Drill, or [g] GodMode."
                    .to_string(),
            )],
            drill_seed: 0,
        }
    }

    pub fn refresh(&mut self) {
        self.activity = crate::evolve::server::read_workspace_activity(&self.workspace_root);
        self.boss = compute_debt_boss_state(&self.activity, self.peak_hp, self.drill_damage);
        self.peak_hp = self.peak_hp.max(self.boss.max_hp);

        let mut drained_this_tick = false;
        if self.boss.obs_complete {
            if let Some(prev_raw) = self.prev_raw_hp {
                if prev_raw > self.boss.raw_hp {
                    drained_this_tick = true;
                    let drained = prev_raw - self.boss.raw_hp;
                    let boss_raw_hp = self.boss.raw_hp;
                    let cleared_failing =
                        self.prev_failed_runs.unwrap_or(0) > 0 && self.boss.failed_runs == 0;
                    let streak = self.streak;
                    match update_arena_profile_locked(&self.workspace_root, |prof| {
                        prof.xp += drained;
                        if boss_raw_hp == 0 {
                            prof.bosses_slain += 1;
                        }
                        prof.recompute_level_and_achievements(streak, drained, cleared_failing);
                    }) {
                        Ok((updated, ())) => self.profile = updated,
                        Err(err) => {
                            self.profile.xp += drained;
                            if boss_raw_hp == 0 {
                                self.profile.bosses_slain += 1;
                            }
                            self.profile.recompute_level_and_achievements(
                                streak,
                                drained,
                                cleared_failing,
                            );
                            self.profile.save_error = Some(err.to_string());
                        }
                    }
                }
            }
            self.prev_raw_hp = Some(self.boss.raw_hp);
            self.prev_failed_runs = Some(self.boss.failed_runs);
        } else {
            self.prev_raw_hp = None;
            self.prev_failed_runs = None;
        }
        if !drained_this_tick && self.profile.save_error.is_none() {
            let disk_prof = load_arena_profile(&self.workspace_root);
            if disk_prof.load_error.is_none() {
                self.profile = disk_prof;
            }
        }

        if self.viseme_queue.is_empty() && !self.god_mode {
            self.emotion = self.boss.emotion.clone();
        }
    }

    pub fn current_viseme(&mut self) -> Viseme {
        self.frame_tick = self.frame_tick.wrapping_add(1);
        if !self.viseme_queue.is_empty() {
            self.viseme_queue.remove(0)
        } else {
            Viseme::Rest
        }
    }

    pub fn speak(&mut self, text: &str, emotion: &str, citation: Option<String>) {
        self.emotion = emotion.to_string();
        if let Some(cite) = citation {
            self.laser_target = Some(cite);
            let streak = self.streak;
            match update_arena_profile_locked(&self.workspace_root, |prof| {
                prof.citations_inspected += 1;
                prof.recompute_level_and_achievements(streak, 0, false);
            }) {
                Ok((updated, ())) => self.profile = updated,
                Err(err) => {
                    self.profile.citations_inspected += 1;
                    self.profile
                        .recompute_level_and_achievements(streak, 0, false);
                    self.profile.save_error = Some(err.to_string());
                }
            }
        }
        self.viseme_queue = text_to_viseme_frames(text, 20);
        self.bot_log.push(("Phi".to_string(), text.to_string()));
        if self.bot_log.len() > 6 {
            self.bot_log.drain(0..self.bot_log.len() - 6);
        }
    }

    pub fn on_key(&mut self, key: KeyEvent) -> Option<PhiArenaAction> {
        if key.kind == crossterm::event::KeyEventKind::Release {
            return None;
        }
        if key.code == KeyCode::Esc
            || key.code == KeyCode::Char('q')
            || key.code == KeyCode::Char('Q')
            || (key.code == KeyCode::Char('f') && key.modifiers == KeyModifiers::CONTROL)
        {
            return Some(PhiArenaAction::Close);
        }

        match key.code {
            KeyCode::Char('r') | KeyCode::Char('R') => {
                self.refresh();
                let msg = if self.boss.current_hp > 0 {
                    format!(
                        "Observed signals: {}. Debt Boss HP: {}/{}.",
                        self.boss.status_label, self.boss.current_hp, self.boss.max_hp
                    )
                } else {
                    format!(
                        "{}. Honest status: absence of failed captures does not claim unrun tests passed.",
                        self.boss.status_label
                    )
                };
                let emo = if self.boss.failed_runs > 0 {
                    "error"
                } else if self.boss.trust_state == "degraded" {
                    "guard"
                } else if self.boss.current_hp > 0 || self.boss.trust_state == "warning" {
                    "skeptical"
                } else {
                    "curious"
                };
                self.speak(&msg, emo, None);
                Some(PhiArenaAction::Log(
                    "Phi Arena: probed red signals".to_string(),
                ))
            }
            KeyCode::Char('d') | KeyCode::Char('D') => {
                self.refresh();
                let quests = self.boss.quests.join(" | ");
                let msg = format!(
                    "Boss: {} ({}/{} HP) · Quests: {}",
                    self.boss.boss_name, self.boss.current_hp, self.boss.max_hp, quests
                );
                let emo = if self.boss.failed_runs > 0 {
                    "error"
                } else if self.boss.trust_state == "degraded" {
                    "guard"
                } else if self.boss.current_hp > 0 || self.boss.trust_state == "warning" {
                    "skeptical"
                } else {
                    "analytical"
                };
                self.speak(&msg, emo, None);
                Some(PhiArenaAction::Log(
                    "Phi Arena: checked verification debt".to_string(),
                ))
            }
            KeyCode::Char('h') | KeyCode::Char('H') => {
                let landmarks = collect_workspace_landmarks(&self.workspace_root, 12);
                let target = landmarks
                    .get(self.drill_seed % landmarks.len().max(1))
                    .map(|l| format!("{}:{}", l.rel_path, l.line_no))
                    .unwrap_or_else(|| "src/lib.rs:1".to_string());
                self.drill_seed = self.drill_seed.wrapping_add(1);
                let msg =
                    format!("Optical laser locked onto `{target}`. Press [b] for a Boss Drill!");
                self.speak(&msg, "analytical", Some(target.clone()));
                Some(PhiArenaAction::Log(format!(
                    "Phi Laser locked onto {target}"
                )))
            }
            KeyCode::Char('b') | KeyCode::Char('B') => {
                let drill = generate_workspace_drill(&self.workspace_root, self.drill_seed);
                self.drill_seed = self.drill_seed.wrapping_add(1);
                let msg = format!(
                    "{} Press [1], [2], or [3] to strike the Debt Boss!",
                    drill.question
                );
                self.active_drill = Some(drill);
                self.speak(&msg, "working", None);
                Some(PhiArenaAction::Log(
                    "Phi Arena: started Boss Battle drill".to_string(),
                ))
            }
            KeyCode::Char('v') | KeyCode::Char('V') => {
                let drill =
                    generate_formal_drill_in_workspace(&self.workspace_root, self.drill_seed);
                self.drill_seed = self.drill_seed.wrapping_add(1);
                let msg = format!(
                    "{} Press [1], [2], or [3] to verify the Lean 4 invariant!",
                    drill.question
                );
                self.active_drill = Some(drill);
                self.speak(&msg, "analytical", None);
                Some(PhiArenaAction::Log(
                    "Phi Arena: started Lean 4 Formal Proof drill".to_string(),
                ))
            }
            KeyCode::Char(c @ ('1' | '2' | '3')) => {
                let drill = self.active_drill.take()?;
                let choice = (c as usize) - ('1' as usize);
                let is_formal = drill.symbol_name.starts_with("PA")
                    || drill.symbol_name.starts_with("PT")
                    || drill.symbol_name.starts_with("W");
                if choice == drill.correct_index {
                    let xp_bonus = if is_formal { 50 } else { 35 };
                    self.drill_damage += 50;
                    self.streak = ((self.streak + 0.25).min(3.0) * 100.0).round() / 100.0;
                    let streak = self.streak;
                    match update_arena_profile_locked(&self.workspace_root, |prof| {
                        prof.xp += xp_bonus;
                        prof.drills_completed += 1;
                        prof.recompute_level_and_achievements(streak, 0, false);
                        if is_formal {
                            prof.unlock("formal_sentinel");
                        }
                    }) {
                        Ok((updated, ())) => self.profile = updated,
                        Err(err) => {
                            self.profile.xp += xp_bonus;
                            self.profile.drills_completed += 1;
                            self.profile
                                .recompute_level_and_achievements(streak, 0, false);
                            if is_formal {
                                self.profile.unlock("formal_sentinel");
                            }
                            self.profile.save_error = Some(err.to_string());
                        }
                    }
                    self.refresh();
                    let grounded =
                        is_drill_citation_grounded_in_workspace(&self.workspace_root, &drill);
                    let verdict_phrase = if grounded {
                        format!("verified at `{}`", drill.citation)
                    } else {
                        format!("correct (reference `{}`)", drill.citation)
                    };
                    let msg = format!(
                        "CRITICAL HIT! `{}` {verdict_phrase} (+{xp_bonus} XP, -50 Boss HP, {:.2}x φ streak)!",
                        drill.symbol_name, self.streak
                    );
                    self.speak(&msg, "analytical", Some(drill.citation));
                    Some(PhiArenaAction::Log(
                        "Phi Arena: Boss Battle drill critical hit!".to_string(),
                    ))
                } else {
                    self.streak = 1.0;
                    let msg = format!(
                        "Glancing blow! `{}` actually lives at `{}` (`{}`).",
                        drill.symbol_name, drill.citation, drill.code_snippet
                    );
                    self.speak(&msg, "skeptical", Some(drill.citation));
                    None
                }
            }
            KeyCode::Char('g') | KeyCode::Char('G') => {
                self.god_mode = !self.god_mode;
                let msg = if self.god_mode {
                    "✧ Celestial God Mode engaged — golden spiral telemetry active."
                } else {
                    "Returning to quiet amber study glow."
                };
                let emo = if self.god_mode { "god_mode" } else { "curious" };
                self.speak(msg, emo, None);
                None
            }
            KeyCode::Char('m') | KeyCode::Char('M') => {
                let (label, prompt) = build_phi_meta_agent_mission("hunt", None);
                self.speak(
                    "Launching Phi Fox Meta-Agent cross-environment bug hunt!",
                    "working",
                    None,
                );
                Some(PhiArenaAction::LaunchMission { label, prompt })
            }
            KeyCode::Char('s') | KeyCode::Char('S') => {
                let (label, prompt) = build_phi_meta_agent_mission("screen", None);
                self.speak(
                    "Launching Phi Fox Visual Screen & Window Audit!",
                    "working",
                    None,
                );
                Some(PhiArenaAction::LaunchMission { label, prompt })
            }
            KeyCode::Char('t') | KeyCode::Char('T') => {
                let (label, prompt) = build_phi_meta_agent_mission("terminal", None);
                self.speak(
                    "Launching Phi Fox Multi-Terminal Orchestrator!",
                    "working",
                    None,
                );
                Some(PhiArenaAction::LaunchMission { label, prompt })
            }
            KeyCode::Char('e') | KeyCode::Char('E') => {
                self.speak(
                    "Loading FunctionGemma 270M to scout and switch to a live endpoint!",
                    "scouting",
                    None,
                );
                Some(PhiArenaAction::ScoutEndpoint)
            }
            KeyCode::Char('x') | KeyCode::Char('X') => {
                self.speak(
                    "Running built-in unwanted-action guardrail verification suite...",
                    "working",
                    None,
                );
                Some(PhiArenaAction::RunGuardrailSuite)
            }
            _ => None,
        }
    }
}

/// Compact 1-line animated Phi Fox status badge for TUI headers and status bars.
pub fn compact_fox_status_badge(emotion: &str, frame_tick: usize) -> String {
    let tail = ["φ", "✦", "✧", "φ"][frame_tick % 4];
    let blink = frame_tick > 0 && frame_tick.is_multiple_of(17) && emotion != "error";
    let face = if blink {
        "-.-"
    } else {
        match emotion {
            "working" | "pouncing" => "◉.◉",
            "scouting" => "◎.◎",
            "analytical" => "◈.◉",
            "skeptical" | "unimpressed" | "warning" => "¬.o",
            "guard" | "degraded" => "o.¬",
            "shield" => "Ѻ.Ѻ",
            "error" => ">.<",
            "god_mode" => "✦.✦",
            _ => "o.o",
        }
    };
    format!("🦊({face}){tail}")
}

/// Render a multi-frame ASCII/Unicode showcase of Phi Fox companion animations for `/fox` in Chat.
pub fn render_fox_animation_showcase() -> String {
    [
        "🦊 **Phi Fox (`Φ`) Companion Animation Showcase**",
        "",
        "```text",
        "  [1] CURIOUS (Idle Perch)          [2] SCOUTING (FunctionGemma :8787)     [3] GUARDRAIL SHIELD (Safety Gate)",
        "        ⠁   φ   ✧                         ✦   φ   ⠁                              ✧   φ   ✦",
        "       /\\_/\\   CURIOUS                   /\\^/\\   SCOUTING ENDPOINTS             /\\█/\\   GUARDRAIL ACTIVE",
        "      ( o . o ) Viseme: [REST]          ( ◎ . ◎ ) Viseme: [ WQ ]               ( Ѻ . Ѻ ) Viseme: [ FV ]",
        "      (  ─‿─  ) Tail:   ╭─φ─╮           (  ╭○╮  ) Tail:   ╭─✦─╮                (  ═══  ) Tail:   🛡️─φ─🛡️",
        "     ╭─┴─────┴─╮                       ╭─┴─────┴─╮                            ╭─┴─────┴─╮",
        "     │  ╭───╮  │ ╭─φ─╮                 │  ╭───╮  │ ╭─✦─╮                      │  ╭───╮  │ ╰─φ─╯",
        "     ╰──┴───┴──╯                       ╰──┴───┴──╯                            ╰──┴───┴──╯",
        "",
        "  [4] ANALYTICAL (Laser Lock)       [5] GOD MODE (Golden Spiral φ)",
        "        ⠠   φ   ✦                         ✦   φ   ✧",
        "       /\\_/\\   ═══╬══► 🎯 src/           /\\φ/\\   ✧ GOD MODE · GOLDEN SPIRAL ✧",
        "      ( ◈ _ ◉ ) Viseme: [L_TH]          ( ✦ . ✦ ) Viseme: [ AI ]",
        "      (  ▽▽▽  ) Tail:   ╰─φ─╯           (  △▽△  ) Tail:   ╭─φ─╰",
        "     ╭─┴─────┴─╮                       ╭─┴─────┴─╮",
        "     │  ╭───╮  │ ╰─φ─╯                 │  ╭───╮  │ ╭─φ─╰",
        "     ╰──┴───┴──╯                       ╰──┴───┴──╯",
        "```",
        "- Press **`Ctrl+F`** at any time to open the live interactive **Phi Fox Arena** (`[e]` Scout Endpoint, `[x]` Guardrail Suite, `[b]` Boss Drill, `[g]` God Mode).",
    ]
    .join("\n")
}

/// Render the animated Phi Fox sprite lines for `ratatui`.
pub fn render_fox_sprite_lines(
    emotion: &str,
    frame_tick: usize,
    viseme: Viseme,
    god_mode: bool,
    laser_target: Option<&str>,
) -> Vec<Line<'static>> {
    let effective = if god_mode { "god_mode" } else { emotion };
    let ear_twitch = frame_tick.is_multiple_of(7);
    let (color, badge, eyes, ears) = match effective {
        "working" | "pouncing" => (
            Color::Rgb(250, 204, 21),
            "WORKING · TRACKING RUN",
            "◉ . ◉",
            if ear_twitch { "/\\^/\\" } else { "/\\_/\\" },
        ),
        "scouting" => (
            Color::Rgb(74, 222, 128),
            "SCOUTING · FUNCTIONGEMMA 270M",
            "◎ . ◎",
            if ear_twitch { "/\\^/\\" } else { "/\\_/\\" },
        ),
        "analytical" => (
            Color::Rgb(56, 189, 248),
            "ANALYTICAL · LASER LOCK",
            "◈ _ ◉",
            "/\\_/\\",
        ),
        "skeptical" | "unimpressed" | "warning" => (
            Color::Rgb(251, 146, 60),
            "SKEPTICAL · DEBT RISING",
            "¬ . o",
            "/\\_/˜",
        ),
        "guard" | "degraded" => (
            Color::Rgb(217, 119, 6),
            "GUARD · UNCERTAIN EVIDENCE",
            "o . ¬",
            "/\\_/\\",
        ),
        "shield" => (
            Color::Rgb(56, 189, 248),
            "SHIELD · BOUNDARY GATE",
            "Ѻ . Ѻ",
            "/\\_/\\",
        ),
        "error" => (
            Color::Rgb(248, 113, 113),
            "ALERT · RED CHECKS OBSERVED",
            "> . <",
            "\\_/_/",
        ),
        "god_mode" => (
            Color::Rgb(34, 211, 238),
            "✧ GOD MODE · GOLDEN SPIRAL ✧",
            "✦ . ✦",
            "/\\φ/\\",
        ),
        _ => (
            Color::Rgb(245, 158, 11),
            "CURIOUS · EARS PERKED",
            "o . o",
            if ear_twitch { "/\\^/\\" } else { "/\\_/\\" },
        ),
    };

    let spark_a = BRAILLE_SPARKS[frame_tick % BRAILLE_SPARKS.len()];
    let spark_b = BRAILLE_SPARKS[(frame_tick + 3) % BRAILLE_SPARKS.len()];
    let blink = frame_tick > 0 && frame_tick.is_multiple_of(19) && effective != "error";
    let shown_eyes = if blink { "- . -" } else { eyes };
    let mouth = viseme.glyph();
    let tail = ["╭─φ─╮", "╭─✦─╮", "╰─φ─╯", "╭─φ─╰"][frame_tick % 4];
    let body_style = Style::default().fg(color).add_modifier(Modifier::BOLD);
    let gold_style = Style::default().fg(Color::Rgb(245, 158, 11));
    let cyan_style = Style::default().fg(Color::Rgb(56, 189, 248));

    let laser_span = if let Some(target) = laser_target {
        Span::styled(format!("   ═══╬══► 🎯 {target}"), cyan_style)
    } else {
        Span::styled(format!("   {badge}"), body_style)
    };

    vec![
        Line::from(vec![
            Span::raw("      "),
            Span::styled(format!("{spark_a}   φ   {spark_b}"), gold_style),
        ]),
        Line::from(vec![
            Span::raw("     "),
            Span::styled(ears.to_string(), body_style),
            laser_span,
        ]),
        Line::from(vec![
            Span::raw("    "),
            Span::styled(format!("( {shown_eyes} )"), body_style),
            Span::styled(
                format!("   Viseme: [{:^4}]", viseme.code().to_uppercase()),
                gold_style,
            ),
        ]),
        Line::from(vec![
            Span::raw("    "),
            Span::styled(format!("(  {mouth}  )"), body_style),
            Span::styled(format!("   Tail:   {tail}"), gold_style),
        ]),
        Line::from(vec![
            Span::raw("   "),
            Span::styled("╭─┴─────┴─╮".to_string(), body_style),
        ]),
        Line::from(vec![
            Span::raw("   "),
            Span::styled(format!("│  ╭───╮  │ {tail}"), body_style),
        ]),
        Line::from(vec![
            Span::raw("   "),
            Span::styled("╰──┴───┴──╯".to_string(), body_style),
        ]),
    ]
}

fn format_hp_bar_string_for_trust(
    current_hp: u64,
    max_hp: u64,
    width: usize,
    trust_state: &str,
) -> (String, Color) {
    let safe_max = max_hp.max(1);
    let ratio = (current_hp as f64 / safe_max as f64).clamp(0.0, 1.0);
    let filled = ((ratio * width as f64).round() as usize).min(width);
    let empty = width.saturating_sub(filled);
    let color = if ratio > 0.6 {
        Color::Rgb(248, 113, 113)
    } else if ratio > 0.2 || matches!(trust_state, "warning" | "degraded") {
        Color::Rgb(245, 158, 11)
    } else {
        Color::Rgb(74, 222, 128)
    };
    (
        format!(
            "[{}{}] {current_hp}/{safe_max} HP",
            "█".repeat(filled),
            "░".repeat(empty)
        ),
        color,
    )
}

/// Render the Phi Fox Arena inside `area` (used for both `PaneType::PhiArena` and `Ctrl+F` modal).
pub fn render_phi_arena(frame: &mut Frame, area: Rect, pane: &mut PhiArenaPane, focused: bool) {
    if area.width < 16 || area.height < 6 {
        let tiny = Paragraph::new("🦊 φ Arena").alignment(Alignment::Center);
        frame.render_widget(tiny, area);
        return;
    }

    let viseme = pane.current_viseme();
    let border_color = if focused {
        Color::Rgb(245, 158, 11)
    } else {
        Color::Rgb(120, 113, 108)
    };

    let block = Block::default()
        .borders(Borders::ALL)
        .border_style(Style::default().fg(border_color))
        .title(format!(
            " 🦊 φ PHI FOX ARENA & DEBT SLAYER · [TRUST: {}] ",
            pane.boss.trust_state.to_uppercase()
        ));
    let inner = block.inner(area);
    frame.render_widget(block, area);

    let chunks = Layout::default()
        .direction(Direction::Vertical)
        .constraints([
            Constraint::Length(8),
            Constraint::Length(5),
            Constraint::Min(4),
            Constraint::Length(2),
        ])
        .split(inner);

    // 1. Animated Fox Sprite
    let sprite_lines = render_fox_sprite_lines(
        &pane.emotion,
        pane.frame_tick,
        viseme,
        pane.god_mode,
        pane.laser_target.as_deref(),
    );
    frame.render_widget(Paragraph::new(sprite_lines), chunks[0]);

    // 2. Debt Boss HP & Grounded XP / Achievements
    let (hp_bar, hp_color) = format_hp_bar_string_for_trust(
        pane.boss.current_hp,
        pane.boss.max_hp,
        22,
        pane.boss.trust_state,
    );
    let xp_color = if matches!(pane.boss.trust_state, "warning" | "degraded") {
        Color::Rgb(245, 158, 11)
    } else {
        Color::Rgb(74, 222, 128)
    };
    let badges: String = if pane.profile.achievements.is_empty() {
        "None yet — press [h] or [b] to unlock".to_string()
    } else {
        pane.profile
            .achievements
            .iter()
            .map(|id| achievement_badge_title(id))
            .collect::<Vec<_>>()
            .join(" · ")
    };

    let boss_lines = vec![
        Line::from(vec![
            Span::styled(" ◆ BOSS: ", Style::default().add_modifier(Modifier::BOLD)),
            Span::raw(pane.boss.boss_name.clone()),
            Span::styled(
                format!(
                    "   Lv.{} · {} XP ({:.2}x φ)",
                    pane.profile.level, pane.profile.xp, pane.streak
                ),
                Style::default().fg(xp_color).add_modifier(Modifier::BOLD),
            ),
        ]),
        Line::from(vec![
            Span::styled(" ♥ DEBT: ", Style::default().add_modifier(Modifier::BOLD)),
            Span::styled(hp_bar, Style::default().fg(hp_color)),
        ]),
        Line::from(vec![
            Span::styled(" 📡 ", Style::default().fg(Color::Rgb(168, 162, 158))),
            Span::styled(
                pane.boss.status_label.clone(),
                Style::default().fg(Color::Rgb(168, 162, 158)),
            ),
        ]),
        Line::from(vec![
            Span::styled(
                " 🏅 BADGES: ",
                Style::default().add_modifier(Modifier::BOLD),
            ),
            Span::styled(badges, Style::default().fg(Color::Rgb(250, 204, 21))),
        ]),
        Line::from(vec![
            Span::styled(
                " 📐 FORMAL: ",
                Style::default().add_modifier(Modifier::BOLD),
            ),
            Span::styled(
                "PA1–PA82 · PT1–PT5 [TABLE_CONFORMANCE]",
                Style::default().fg(Color::Rgb(56, 189, 248)),
            ),
        ]),
    ];
    frame.render_widget(Paragraph::new(boss_lines), chunks[1]);

    // 3. Quests / Active Boss Battle Drill & Bot Channel
    let mut body_lines: Vec<Line> = Vec::new();
    if let Some(drill) = &pane.active_drill {
        body_lines.push(Line::from(Span::styled(
            format!(" ⚡ {}", drill.question),
            Style::default()
                .fg(Color::Rgb(56, 189, 248))
                .add_modifier(Modifier::BOLD),
        )));
        for (idx, opt) in drill.options.iter().enumerate() {
            body_lines.push(Line::from(format!("    [{}] {}", idx + 1, opt)));
        }
    } else {
        body_lines.push(Line::from(Span::styled(
            " 📜 ACTIVE QUESTS & VERIFICATION OBLIGATIONS:",
            Style::default().add_modifier(Modifier::BOLD),
        )));
        for q in pane.boss.quests.iter().take(2) {
            body_lines.push(Line::from(format!("    • {q}")));
        }
    }
    if let Some((speaker, msg)) = pane.bot_log.last() {
        body_lines.push(Line::from(vec![
            Span::styled(
                format!(" 💬 {speaker}: "),
                Style::default()
                    .fg(Color::Rgb(56, 189, 248))
                    .add_modifier(Modifier::BOLD),
            ),
            Span::raw(msg.clone()),
        ]));
    }
    frame.render_widget(
        Paragraph::new(body_lines).wrap(Wrap { trim: false }),
        chunks[2],
    );

    // 4. Hotkey Footer (2 lines, each <= 72 cols so `[Esc] Close` stays visible in 80-col modals)
    let footer = Paragraph::new(vec![
        Line::from(vec![
            Span::styled(" Keys: ", Style::default().add_modifier(Modifier::BOLD)),
            Span::styled("[m]", Style::default().fg(Color::Rgb(56, 189, 248))),
            Span::raw(" Meta "),
            Span::styled("[s]", Style::default().fg(Color::Rgb(56, 189, 248))),
            Span::raw(" Screen "),
            Span::styled("[t]", Style::default().fg(Color::Rgb(56, 189, 248))),
            Span::raw(" Term "),
            Span::styled("[e]", Style::default().fg(Color::Rgb(56, 189, 248))),
            Span::raw(" Scout "),
            Span::styled("[x]", Style::default().fg(Color::Rgb(56, 189, 248))),
            Span::raw(" Guard "),
            Span::styled("[g]", Style::default().fg(Color::Rgb(245, 158, 11))),
            Span::raw(" God"),
        ]),
        Line::from(vec![
            Span::raw(" "),
            Span::styled("[r]", Style::default().fg(Color::Rgb(245, 158, 11))),
            Span::raw(" Red? "),
            Span::styled("[d]", Style::default().fg(Color::Rgb(245, 158, 11))),
            Span::raw(" Debt "),
            Span::styled("[h]", Style::default().fg(Color::Rgb(245, 158, 11))),
            Span::raw(" Hunt "),
            Span::styled("[b]", Style::default().fg(Color::Rgb(245, 158, 11))),
            Span::raw(" Boss "),
            Span::styled("[v]", Style::default().fg(Color::Rgb(56, 189, 248))),
            Span::raw(" Proof "),
            Span::styled("[1-3]", Style::default().fg(Color::Rgb(56, 189, 248))),
            Span::raw(" Strike "),
            Span::styled("[Esc]", Style::default().fg(Color::Rgb(245, 158, 11))),
            Span::raw(" Close"),
        ]),
    ]);
    frame.render_widget(footer, chunks[3]);
}

/// Render `PhiArenaPane` as a centered modal overlay when opened via `Ctrl+F` or `/phi`.
pub fn render_phi_arena_modal(frame: &mut Frame, area: Rect, pane: &mut PhiArenaPane) {
    let modal_w = area.width.saturating_sub(4).max(area.width.min(20));
    let modal_h = area.height.saturating_sub(2).max(area.height.min(10));
    let x = area.x + (area.width.saturating_sub(modal_w)) / 2;
    let y = area.y + (area.height.saturating_sub(modal_h)) / 2;
    let modal_rect = Rect::new(x, y, modal_w, modal_h);
    frame.render_widget(Clear, modal_rect);
    render_phi_arena(frame, modal_rect, pane, true);
}

#[cfg(test)]
mod tests {
    use super::*;
    use ratatui::{backend::TestBackend, Terminal};
    use serde_json::json;

    #[test]
    fn all_ten_visemes_are_reachable_in_rust_engine() {
        assert_eq!(word_to_viseme("..."), Viseme::Rest);
        assert_eq!(word_to_viseme("module"), Viseme::Mbp);
        assert_eq!(word_to_viseme("fox"), Viseme::Fv);
        assert_eq!(word_to_viseme("laser"), Viseme::LTh);
        assert_eq!(word_to_viseme("quick"), Viseme::Wq);
        assert_eq!(word_to_viseme("cairn"), Viseme::Ai);
        assert_eq!(word_to_viseme("test"), Viseme::E);
        assert_eq!(word_to_viseme("code"), Viseme::O);
        assert_eq!(word_to_viseme("rust"), Viseme::U);
        assert_eq!(word_to_viseme("sync"), Viseme::Etc);

        let frames = text_to_viseme_frames("module fox laser quick cairn test code rust sync", 16);
        assert_eq!(frames.last(), Some(&Viseme::Rest));
        assert!(frames.len() >= 10);
    }

    #[test]
    fn debt_boss_hp_drains_with_drill_damage_and_preserves_honest_trust_state() {
        let activity = json!({
            "status": "available",
            "reason": null,
            "agents": [{
                "status": "available",
                "phase": "running",
                "evidence": {
                    "unreviewed_lines": 60,
                    "untested_lines": 20,
                    "outstanding": 2,
                    "failed_runs": 1,
                    "unknown_runs": 0,
                    "unknown_size_obligations": 0,
                    "unattributed_mutations": 0
                }
            }]
        });
        // 60 + 20*2 + 2*25 + 1*50 = 200 HP
        let boss = compute_debt_boss_state(&activity, 100, 0);
        assert_eq!(boss.current_hp, 200);
        assert_eq!(boss.trust_state, "warning");
        assert!(boss.boss_name.contains("Regression Hydra"));

        let after_strike = compute_debt_boss_state(&activity, boss.max_hp, 50);
        assert_eq!(after_strike.current_hp, 150);

        let clean_activity = json!({
            "status": "available",
            "reason": null,
            "agents": [{
                "status": "available",
                "phase": "completed",
                "evidence": {
                    "unreviewed_lines": 0,
                    "untested_lines": 0,
                    "outstanding": 0,
                    "removal_obligations": 0,
                    "failed_runs": 0,
                    "unknown_runs": 0,
                    "unknown_size_obligations": 0,
                    "unattributed_mutations": 0
                }
            }]
        });
        let clean_boss = compute_debt_boss_state(&clean_activity, 100, 0);
        assert_eq!(clean_boss.current_hp, 0);
        assert_eq!(clean_boss.trust_state, "observed_signals");
    }

    #[test]
    fn arena_profile_roundtrip_and_rejects_symlinks() {
        let dir = tempfile::tempdir().expect("tempdir");
        let ws = dir.path();

        let mut profile = PhiArenaProfile {
            xp: 140,
            citations_inspected: 1,
            drills_completed: 3,
            ..Default::default()
        };
        profile.recompute_level_and_achievements(1.75, 120, true);

        save_arena_profile(ws, &profile).expect("save profile");
        let loaded = load_arena_profile(ws);
        assert_eq!(loaded.level, 2);
        assert!(loaded
            .achievements
            .contains(&"first_laser_lock".to_string()));
        assert!(loaded.achievements.contains(&"debt_slayer_i".to_string()));
        assert!(loaded.achievements.contains(&"hydra_hunter".to_string()));
        assert!(loaded.achievements.contains(&"golden_spiral".to_string()));
        assert!(loaded.achievements.contains(&"drill_master".to_string()));

        #[cfg(unix)]
        {
            let target = ws.join(".selfware/phi/arena_profile.json");
            std::fs::remove_file(&target).unwrap();
            let outside = ws.join("outside.json");
            std::fs::write(&outside, "{}").unwrap();
            std::os::unix::fs::symlink(&outside, &target).unwrap();

            assert!(save_arena_profile(ws, &profile).is_err());
            let fallback = load_arena_profile(ws);
            assert_eq!(fallback.xp, 0);
        }
    }

    #[test]
    fn interactive_drill_and_render_survive_normal_and_tiny_terminals() {
        let dir = tempfile::tempdir().expect("tempdir");
        let ws = dir.path();
        std::fs::create_dir_all(ws.join("src")).unwrap();
        std::fs::write(
            ws.join("src/alpha.rs"),
            "pub fn alpha_sentinel_gate() -> bool { true }\n",
        )
        .unwrap();
        std::fs::write(
            ws.join("src/beta.rs"),
            "pub struct BetaVerificationLedger { pub count: usize }\n",
        )
        .unwrap();
        std::fs::write(
            ws.join("src/gamma.rs"),
            "pub enum GammaTrustOutcome { Observed, Structural }\n",
        )
        .unwrap();

        let mut pane = PhiArenaPane::new(ws.to_path_buf());
        pane.on_key(KeyEvent::new(KeyCode::Char('b'), KeyModifiers::NONE));
        let drill = pane.active_drill.clone().expect("drill spawned");
        let correct_char = char::from_digit((drill.correct_index + 1) as u32, 10).unwrap();
        pane.on_key(KeyEvent::new(
            KeyCode::Char(correct_char),
            KeyModifiers::NONE,
        ));
        assert_eq!(pane.profile.drills_completed, 1);
        assert!(pane.profile.xp >= 35);

        // Press [v] for Lean 4 Formal Proof Drill -> answer correctly -> unlocks formal_sentinel
        pane.on_key(KeyEvent::new(KeyCode::Char('v'), KeyModifiers::NONE));
        let formal_drill = pane.active_drill.clone().expect("formal drill spawned");
        assert!(formal_drill.question.contains("PROOF DRILL"));
        let formal_char = char::from_digit((formal_drill.correct_index + 1) as u32, 10).unwrap();
        pane.on_key(KeyEvent::new(
            KeyCode::Char(formal_char),
            KeyModifiers::NONE,
        ));
        assert_eq!(pane.profile.drills_completed, 2);
        assert!(pane
            .profile
            .achievements
            .iter()
            .any(|a| a == "formal_sentinel"));

        // Normal terminal render
        let backend = TestBackend::new(100, 30);
        let mut terminal = Terminal::new(backend).unwrap();
        terminal
            .draw(|frame| render_phi_arena_modal(frame, frame.area(), &mut pane))
            .unwrap();
        let buffer = terminal.backend().buffer();
        let rendered: String = buffer.content().iter().map(|c| c.symbol()).collect();
        assert!(rendered.contains("PHI FOX ARENA"));
        assert!(rendered.contains("OBSERVED_SIGNALS"));
        assert!(rendered.contains("TABLE_CONFORMANCE"));

        // Tiny terminal survival (10x4)
        let tiny_backend = TestBackend::new(10, 4);
        let mut tiny_term = Terminal::new(tiny_backend).unwrap();
        tiny_term
            .draw(|frame| render_phi_arena_modal(frame, frame.area(), &mut pane))
            .unwrap();

        // Windows KeyEventKind::Release is ignored
        assert!(pane
            .on_key(KeyEvent::new_with_kind(
                KeyCode::Esc,
                KeyModifiers::NONE,
                crossterm::event::KeyEventKind::Release,
            ))
            .is_none());
    }

    #[test]
    fn phi_fox_meta_agent_hotkeys_launch_cross_env_screen_and_terminal_missions() {
        let dir = tempfile::tempdir().expect("tempdir");
        let mut pane = PhiArenaPane::new(dir.path().to_path_buf());

        let m_action = pane
            .on_key(KeyEvent::new(KeyCode::Char('m'), KeyModifiers::NONE))
            .expect("m launches meta-agent mission");
        match m_action {
            PhiArenaAction::LaunchMission { label, prompt } => {
                assert!(label.contains("Cross-Environment"));
                assert!(!prompt.contains("ivo.ngrok.dev"));
                assert!(!prompt.contains("192.168.1.224"));
                assert!(prompt.contains("pty_shell"));
                assert!(prompt.contains("screen_capture"));
            }
            other => panic!("unexpected action for [m]: {other:?}"),
        }

        let s_action = pane
            .on_key(KeyEvent::new(KeyCode::Char('s'), KeyModifiers::NONE))
            .expect("s launches visual screen mission");
        match s_action {
            PhiArenaAction::LaunchMission { label, prompt } => {
                assert!(label.contains("Visual Screen"));
                assert!(prompt.contains("screen_capture"));
                assert!(prompt.contains("vision_analyze"));
            }
            other => panic!("unexpected action for [s]: {other:?}"),
        }

        let t_action = pane
            .on_key(KeyEvent::new(KeyCode::Char('t'), KeyModifiers::NONE))
            .expect("t launches terminal mission");
        match t_action {
            PhiArenaAction::LaunchMission { label, prompt } => {
                assert!(label.contains("Multi-Terminal"));
                assert!(prompt.contains("pty_shell"));
                assert!(prompt.contains("process_list"));
            }
            other => panic!("unexpected action for [t]: {other:?}"),
        }

        let e_action = pane
            .on_key(KeyEvent::new(KeyCode::Char('e'), KeyModifiers::NONE))
            .expect("e launches FunctionGemma endpoint scout");
        assert_eq!(e_action, PhiArenaAction::ScoutEndpoint);

        let x_action = pane
            .on_key(KeyEvent::new(KeyCode::Char('x'), KeyModifiers::NONE))
            .expect("x launches FunctionGemma guardrail suite");
        assert_eq!(x_action, PhiArenaAction::RunGuardrailSuite);
        assert!(
            !pane
                .bot_log
                .last()
                .is_some_and(|(_, m)| m.contains("ACTIVE")),
            "must not claim Guardrail Shield ACTIVE before suite runs"
        );

        // Verify 80x24 modal keeps `[Esc] Close` visible on the wrapped 2-line footer
        let backend_80 = TestBackend::new(80, 24);
        let mut term_80 = Terminal::new(backend_80).unwrap();
        term_80
            .draw(|frame| render_phi_arena_modal(frame, frame.area(), &mut pane))
            .unwrap();
        let rendered_80: String = term_80
            .backend()
            .buffer()
            .content()
            .iter()
            .map(|c| c.symbol())
            .collect();
        assert!(rendered_80.contains("[Esc] Close"));

        // Verify `guard` (uncertain evidence) and `shield` (boundary gate) remain distinct
        let guard_sprite: String = render_fox_sprite_lines("guard", 1, Viseme::Rest, false, None)
            .iter()
            .flat_map(|l| l.spans.iter().map(|s| s.content.as_ref()))
            .collect();
        let shield_sprite: String = render_fox_sprite_lines("shield", 1, Viseme::Rest, false, None)
            .iter()
            .flat_map(|l| l.spans.iter().map(|s| s.content.as_ref()))
            .collect();
        assert!(guard_sprite.contains("GUARD · UNCERTAIN EVIDENCE"));
        assert!(shield_sprite.contains("SHIELD · BOUNDARY GATE"));

        let badge = compact_fox_status_badge("scouting", 1);
        assert!(badge.contains("🦊"));
        let showcase = render_fox_animation_showcase();
        assert!(showcase.contains("CURIOUS"));
        assert!(showcase.contains("SCOUTING"));
        assert!(showcase.contains("GUARDRAIL SHIELD"));
        assert!(showcase.contains("GOD MODE"));
    }

    #[test]
    fn refresh_awards_xp_only_on_measured_complete_raw_hp_drop_not_dormant_fog_or_drill_damage() {
        let dir = tempfile::tempdir().expect("tempdir");
        let ws = dir.path().canonicalize().expect("canonicalize ws");
        std::fs::create_dir_all(ws.join("src")).unwrap();
        std::fs::write(ws.join("src/alpha.rs"), "pub fn alpha_gate() {}\n").unwrap();
        std::fs::write(ws.join("src/beta.rs"), "pub struct BetaLedger {}\n").unwrap();
        std::fs::write(ws.join("src/gamma.rs"), "pub enum GammaMode { A }\n").unwrap();

        let act_dir = ws.join(".selfware/phi/activity");
        std::fs::create_dir_all(&act_dir).unwrap();
        let now_ms = std::time::SystemTime::now()
            .duration_since(std::time::UNIX_EPOCH)
            .unwrap()
            .as_millis() as u64;

        let write_capture = |unreviewed: u64, ts_ms: u64| {
            let cap = serde_json::json!({
                "schema_version": 1,
                "workspace_root": ws.to_string_lossy(),
                "session_id": "sess-1",
                "agent_id": "agent-1",
                "task_id": "task-1",
                "recorded_at_ms": ts_ms,
                "phase": "running",
                "observation_truncated": false,
                "evidence": {
                    "outstanding": 0,
                    "unreviewed_lines": unreviewed,
                    "untested_lines": 0,
                    "unknown_size_obligations": 0,
                    "unattributed": [],
                    "possible_unrecorded_mutations": 0,
                    "citations": [],
                    "observations": []
                }
            });
            std::fs::write(
                act_dir.join("agent1.json"),
                serde_json::to_string(&cap).unwrap(),
            )
            .unwrap();
        };

        // Initial capture: 40 raw HP (below 100 floor). Repeat refreshes must award 0 XP.
        write_capture(40, now_ms);
        let mut pane = PhiArenaPane::new(ws.clone());
        assert_eq!(pane.boss.raw_hp, 40);
        assert_eq!(pane.profile.xp, 0);
        pane.refresh();
        pane.refresh();
        assert_eq!(pane.profile.xp, 0);
        assert_eq!(pane.profile.bosses_slain, 0);

        // Answering a drill drops effective_hp (40 -> 0) via drill_damage, NOT raw_hp:
        // must award ONLY the 35-XP drill bonus, never extra 40 XP or bosses_slain!
        pane.on_key(KeyEvent::new(KeyCode::Char('b'), KeyModifiers::NONE));
        let drill = pane.active_drill.clone().expect("drill");
        let ch = char::from_digit((drill.correct_index + 1) as u32, 10).unwrap();
        pane.on_key(KeyEvent::new(KeyCode::Char(ch), KeyModifiers::NONE));
        assert_eq!(pane.profile.xp, 35);
        assert_eq!(pane.profile.bosses_slain, 0);

        // Capture goes stale ("Dormant Fog"): must NOT award XP or increment bosses_slain.
        write_capture(40, now_ms.saturating_sub(10 * 60 * 1000));
        pane.refresh();
        assert!(pane.boss.boss_name.contains("Dormant Fog"));
        assert_eq!(pane.profile.xp, 35);
        assert_eq!(pane.profile.bosses_slain, 0);

        // Fresh complete capture at 60 raw HP followed by real clear to 0 raw HP -> +60 XP, 1 boss slain.
        write_capture(60, now_ms);
        pane.refresh();
        assert_eq!(pane.profile.xp, 35);
        write_capture(0, now_ms);
        pane.refresh();
        assert_eq!(pane.profile.xp, 95);
        assert_eq!(pane.profile.bosses_slain, 1);

        // Repeat poll on Arena Clear awards 0 additional XP and 0 additional bosses_slain.
        pane.refresh();
        assert_eq!(pane.profile.xp, 95);
        assert_eq!(pane.profile.bosses_slain, 1);

        // Concurrent Web update via `update_arena_profile_locked` before TUI drill hit must NOT be
        // clobbered by `PhiArenaPane::on_key` or `PhiArenaPane::speak` (`Audit-16`).
        update_arena_profile_locked(&ws, |prof| {
            prof.xp += 100;
            prof.drills_completed += 2;
        })
        .expect("web locked update");
        pane.on_key(KeyEvent::new(KeyCode::Char('b'), KeyModifiers::NONE));
        let drill2 = pane.active_drill.clone().expect("drill2");
        let ch2 = char::from_digit((drill2.correct_index + 1) as u32, 10).unwrap();
        pane.on_key(KeyEvent::new(KeyCode::Char(ch2), KeyModifiers::NONE));
        assert_eq!(
            pane.profile.xp,
            95 + 100 + 35,
            "TUI drill hit must preserve concurrent Web XP via update_arena_profile_locked"
        );
        assert_eq!(pane.profile.drills_completed, 1 + 2 + 1);
    }

    #[test]
    fn tui_arena_preserves_warning_fleet_badges_and_grades_w4_formal_drill() {
        for warning_emo in ["warning", "unimpressed", "skeptical"] {
            let badge = compact_fox_status_badge(warning_emo, 1);
            assert!(
                badge.contains("¬.o"),
                "warning emotion `{warning_emo}` must not collapse to curious o.o badge: {badge}"
            );
            let sprite: String = render_fox_sprite_lines(warning_emo, 1, Viseme::Rest, false, None)
                .iter()
                .flat_map(|l| l.spans.iter().map(|s| s.content.as_ref()))
                .collect();
            assert!(
                sprite.contains("SKEPTICAL"),
                "warning emotion `{warning_emo}` must render SKEPTICAL sprite: {sprite}"
            );
        }
        let degraded_badge = compact_fox_status_badge("degraded", 1);
        assert!(degraded_badge.contains("o.¬"), "{degraded_badge}");

        let dir = tempfile::tempdir().expect("tempdir");
        let mut pane = PhiArenaPane::new(dir.path().to_path_buf());
        let w4_seed = crate::phi::arena::find_formal_drill_seed("W4").expect("W4 drill seed");
        pane.drill_seed = w4_seed;
        pane.on_key(KeyEvent::new(KeyCode::Char('v'), KeyModifiers::NONE));
        let w4_drill = pane.active_drill.clone().expect("W4 drill active");
        assert!(w4_drill.symbol_name.starts_with("W4:"));
        let ch = char::from_digit((w4_drill.correct_index + 1) as u32, 10).unwrap();
        pane.on_key(KeyEvent::new(KeyCode::Char(ch), KeyModifiers::NONE));
        assert_eq!(pane.profile.xp, 50);
        assert!(pane
            .profile
            .achievements
            .contains(&"formal_sentinel".to_string()));
    }
}
