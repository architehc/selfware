//! Interactive 6-step user-education walkthrough (`<90s`) and first-encounter
//! `"Did you know?"` micro-explanation tracker (`SPEC.md` §5A).
//!
//! Invoked by:
//! - `selfware tour`
//! - `selfware guide --tour` (interactive CLI walkthrough)
//! - `/tour` and `/walkthrough` inside `selfware chat` and the TUI

use std::collections::HashSet;
use std::path::Path;

use anyhow::Result;
use serde::{Deserialize, Serialize};

use crate::boot::model::{
    boot_dir, detect_available_disk_measured, measure_memory_snapshot, MODEL_FILE_NAME,
};
use crate::boot::state_machine::{build_host_upgrade_scorecard, STANDARD_DISK_RESERVE_MB};
use crate::boot::wizard::BootIo;
use crate::engine::hardware_probe::probe_hardware;

/// Single concise step in the `<90s` 6-step Selfware interactive walkthrough.
#[derive(Debug, Clone, Copy, PartialEq, Eq, Serialize)]
pub struct WalkthroughStep {
    pub number: usize,
    pub id: &'static str,
    pub title: &'static str,
    pub summary: &'static str,
    pub commands: &'static str,
    pub live_action_hint: &'static str,
}

/// Canonical 6-step walkthrough covering Selfware's core features (`<90s` total).
pub const WALKTHROUGH_STEPS: &[WalkthroughStep] = &[
    WalkthroughStep {
        number: 1,
        id: "hardware_fit_honeypot",
        title: "Measured Hardware Fit Scorecard & 20-Honeypot Model Safety",
        summary: "Selfware sizes local models using measured RAM/VRAM and exact byte math\n\
                  (Weight + Recurrent + KV MiB + 4,096 MiB free-disk reserve) — never guesses.\n\
                  Every model can be audited with a 20-probe Honeypot & 8-axis safety gate.",
        commands: "CLI: `selfware guide --models` · `selfware models test --honeypot`",
        live_action_hint: "Runs a live local hardware, memory, and 4 GiB disk-reserve probe",
    },
    WalkthroughStep {
        number: 2,
        id: "monitor_offline_fallback",
        title: "Always-On FunctionGemma-270M Monitor & Zero-Internet Offline Fallback",
        summary: "Run FunctionGemma 270M (`<= 300 MiB` RSS) continuously as a background device\n\
                  monitor. If your primary endpoint drops or `--offline` is active, Selfware\n\
                  auto-fails over to pure-Rust local `NativeGemma3Engine` (`0` outbound bytes)\n\
                  and restores cleanly via `/restore-primary` when online.",
        commands: "CLI: `selfware boot --monitor` · `selfware engine monitor` · `selfware --offline` · Chat: `/restore-primary`",
        live_action_hint: "Checks cached local FunctionGemma 270M GGUFs & current RSS footprint",
    },
    WalkthroughStep {
        number: 3,
        id: "cwd_jit_taint_undo",
        title: "On-the-Fly CWD/JIT Edit Assist, Taint Airlock & Causal `/undo`/`/redo`",
        summary: "When a target path sits outside your current directory or lacks edit scope,\n\
                  Selfware prompts on the fly (`[1] Allow this file once`, switch CWD, or update\n\
                  `allowed_paths`). Secrets (`.git`, `.env`, `~/.ssh`) stay hard-denied, tainted\n\
                  inputs trip the `SessionTaintState` airlock, and `/undo` reverts edits + config.",
        commands: "Chat: `/access status` · `/taint` · `/undo` · `/redo`",
        live_action_hint: "Inspects current workspace manifests and symlink-safe directory posture",
    },
    WalkthroughStep {
        number: 4,
        id: "multi_agent_honest_status",
        title: "Multi-Agent Lifecycle & Honest Status (`Verified` vs `CompletedWithCaveat`)",
        summary: "Selfware never renders green for unverified work (`AGENTS.md` Rule 3):\n\
                  `Verified` requires green DoD checks, while partial runs settle as\n\
                  `CompletedWithCaveat` and can auto-spawn a Verifier subagent.",
        commands: "Chat: `/agents` · `/ps` · `/resources` · CLI: `selfware runs list`",
        live_action_hint: "Checks local tracked background resources and active workspace state",
    },
    WalkthroughStep {
        number: 5,
        id: "phi_time_project_policy",
        title: "Phi Time & Project Management Tracker + `[phi.policy]`",
        summary: "Track milestones with 4-state honest progress (`Verified`, `Caveated`, `InFlight`,\n\
                  `Blocked`), measured compute/human-wait/self-heal seconds, empirical ETA, and\n\
                  `50%`/`80%` timebox checkpoints with `PhiPresence` focus cadence.",
        commands: "Chat: `/project status` · `/phi policy show` · CLI: `selfware phi project status`",
        live_action_hint: "Inspects workspace `.selfware/phi_projects.json` tracker state if present",
    },
    WalkthroughStep {
        number: 6,
        id: "web_panel_sovereign_mesh",
        title: "Web Control Panel (`/panel`) & Sovereign Device Mesh",
        summary: "Launch the local loopback Web Control Panel (`/panel`) to tune KV precision,\n\
                  inspect the 50-state machine, steer Phi subagents, and approve JIT prompts —\n\
                  or pair mobile devices over LAN/USB with Ed25519 + TOTP.",
        commands: "CLI: `selfware self-evolve` (open `/panel`) · `selfware mobile pair --qr`",
        live_action_hint: "Shows local Web Panel URL & Sovereign Mesh readiness",
    },
];

/// Outcome summary of running the interactive 6-step walkthrough.
#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
pub struct WalkthroughOutcome {
    pub steps_viewed: Vec<usize>,
    pub live_checks_run: Vec<usize>,
    pub skipped: bool,
    pub completed: bool,
}

/// Execute a safe, zero-network local live preview for step `1..=6`.
pub fn run_step_live_preview(step_number: usize, workspace_dir: &Path) -> String {
    match step_number {
        1 => {
            let hw = probe_hardware();
            let (disk_mb, disk_measured) = detect_available_disk_measured(&boot_dir());
            let scorecard = build_host_upgrade_scorecard(
                &hw,
                disk_measured.then_some(disk_mb),
                disk_measured,
                false,
            );
            let fit_count = scorecard.candidates.iter().filter(|c| c.fits_memory).count();
            format!(
                "[Live Step 1] CPU={} ({} cores) · usable_ram={} MiB · disk={} MiB (reserve={} MiB) · {}/{} cohort models fit in RAM",
                hw.cpu_brand,
                hw.cpu_cores,
                scorecard.usable_memory_mb.unwrap_or(0),
                scorecard.disk_available_mb.unwrap_or(0),
                STANDARD_DISK_RESERVE_MB,
                fit_count,
                scorecard.candidates.len()
            )
        }
        2 => {
            let mem = measure_memory_snapshot();
            let bdir = boot_dir();
            let base_cached = bdir.join(MODEL_FILE_NAME).is_file();
            let v6_cached = Path::new("models/boot-assistant-ft/functiongemma-270m-boot-rlvr-v6.1-q8_0.gguf").is_file()
                || workspace_dir
                    .join("models/boot-assistant-ft/functiongemma-270m-boot-rlvr-v6.1-q8_0.gguf")
                    .is_file();
            format!(
                "[Live Step 2] selfware_rss={} MiB (monitor target <=300 MiB) · fg270m_base_cached={} · fg270m_v6_1_q8_cached={}",
                mem.selfware_rss_mb, base_cached, v6_cached
            )
        }
        3 => {
            let has_cargo = workspace_dir.join("Cargo.toml").is_file();
            let has_git = workspace_dir.join(".git").exists();
            let has_pkg = workspace_dir.join("package.json").is_file();
            format!(
                "[Live Step 3] workspace=`{}` · manifests(Cargo={}, package.json={}, .git={}) · hard-denied secrets remain locked",
                workspace_dir.display(),
                has_cargo,
                has_pkg,
                has_git
            )
        }
        4 => {
            let active_resources = crate::resources::ResourceRegistry::global()
                .snapshot()
                .resources
                .into_iter()
                .filter(|r| !r.state.is_released())
                .count();
            format!(
                "[Live Step 4] Active tracked resources in registry={active_resources} · Caveated runs never mask as Verified"
            )
        }
        5 => {
            let store_path = workspace_dir.join(".selfware/phi_projects.json");
            let proj_count = if store_path.is_file() {
                crate::phi::project_tracker::ProjectTracker::load_from_path(&store_path)
                    .map(|t| t.projects.len())
                    .unwrap_or(0)
            } else {
                0
            };
            format!(
                "[Live Step 5] tracker_store_exists={} · tracked_projects={proj_count} · default checkpoints=[50%, 80%]",
                store_path.is_file()
            )
        }
        6 => "[Live Step 6] Web Panel URL: http://127.0.0.1:7777/panel (via `selfware self-evolve`) · Sovereign Mesh: `selfware mobile pair --qr`"
            .to_string(),
        _ => "Unknown walkthrough step (expected 1..=6).".to_string(),
    }
}

/// Interactive 6-step walkthrough over [`BootIo`] (testable via `ScriptedIo`).
///
/// Controls:
/// - `Enter` / `n` / `next`: advance to next step
/// - `t` / `try`: run live read-only step preview
/// - `1`..`6`: jump directly to step `1..6`
/// - `s` / `q` / `skip` / `quit`: skip/exit walkthrough
pub fn run_interactive_walkthrough_io(
    io: &mut dyn BootIo,
    workspace_dir: &Path,
) -> Result<WalkthroughOutcome> {
    io.say("");
    io.say("======================================================================");
    io.say("  Selfware 6-Step Interactive Walkthrough (<90s)");
    io.say("  Controls: [Enter/n]=Next · [t]=Try live · [1-6]=Jump · [s/q]=Skip");
    io.say("======================================================================");

    let mut idx = 0usize;
    let mut steps_viewed = Vec::new();
    let mut live_checks_run = Vec::new();

    while idx < WALKTHROUGH_STEPS.len() {
        let step = &WALKTHROUGH_STEPS[idx];
        if !steps_viewed.contains(&step.number) {
            steps_viewed.push(step.number);
        }

        io.say("");
        io.say(&format!(
            "  [{}/{}] {}",
            step.number,
            WALKTHROUGH_STEPS.len(),
            step.title
        ));
        io.say("  --------------------------------------------------------------------");
        for line in step.summary.lines() {
            io.say(&format!("  {line}"));
        }
        io.say(&format!("  Commands -> {}", step.commands));
        io.say(&format!("  Live     -> {}", step.live_action_hint));

        loop {
            let raw = io.ask("  [Enter=Next | t=Try live | 1-6=Jump | s/q=Skip]: ")?;
            let cmd = raw.trim().to_ascii_lowercase();
            match cmd.as_str() {
                "" | "n" | "next" => {
                    idx += 1;
                    break;
                }
                "s" | "q" | "skip" | "quit" | "exit" => {
                    io.say("  Walkthrough skipped. Run `/tour` or `selfware tour` anytime.");
                    return Ok(WalkthroughOutcome {
                        steps_viewed,
                        live_checks_run,
                        skipped: true,
                        completed: false,
                    });
                }
                "t" | "try" | "try live" | "live" => {
                    let preview = run_step_live_preview(step.number, workspace_dir);
                    io.say(&format!("  {preview}"));
                    if !live_checks_run.contains(&step.number) {
                        live_checks_run.push(step.number);
                    }
                    continue;
                }
                _ => {
                    let jump_str = cmd.strip_prefix("jump ").unwrap_or(&cmd).trim();
                    if let Ok(target) = jump_str.parse::<usize>() {
                        if (1..=WALKTHROUGH_STEPS.len()).contains(&target) {
                            idx = target - 1;
                            break;
                        }
                    }
                    io.say("  Enter=Next, `t`=Try live, `1`..`6`=Jump, or `s`/`q`=Skip.");
                }
            }
        }
    }

    io.say("");
    io.say("  Walkthrough complete! Use `/tour` inside chat or open `/panel` in `selfware self-evolve`.");
    Ok(WalkthroughOutcome {
        steps_viewed,
        live_checks_run,
        skipped: false,
        completed: true,
    })
}

/// Format all 6 walkthrough steps (or a single `1..=6` step) as clean text.
pub fn format_walkthrough_text(step_filter: Option<usize>, workspace_dir: &Path) -> String {
    let steps: Vec<&WalkthroughStep> = match step_filter {
        Some(n) => WALKTHROUGH_STEPS.iter().filter(|s| s.number == n).collect(),
        None => WALKTHROUGH_STEPS.iter().collect(),
    };
    if steps.is_empty() {
        return "Usage: `/tour` (all 6 steps) or `/tour <1..6>` (also `/walkthrough`).".to_string();
    }

    let mut out = String::new();
    out.push_str("Selfware 6-Step Interactive Walkthrough (<90s)\n");
    out.push_str("----------------------------------------------------------------------\n");
    for (i, step) in steps.iter().enumerate() {
        if i > 0 {
            out.push('\n');
        }
        out.push_str(&format!(
            "  [{}/{}] {}\n",
            step.number,
            WALKTHROUGH_STEPS.len(),
            step.title
        ));
        for line in step.summary.lines() {
            out.push_str(&format!("    {line}\n"));
        }
        out.push_str(&format!("    Commands -> {}\n", step.commands));
    }
    if step_filter.is_some() {
        if let Some(s) = steps.first() {
            out.push('\n');
            out.push_str(&format!(
                "  {}\n",
                run_step_live_preview(s.number, workspace_dir)
            ));
        }
    }
    out.trim_end().to_string()
}

/// JSON payload for `selfware tour --json`.
pub fn format_walkthrough_json(
    step_filter: Option<usize>,
    workspace_dir: &Path,
) -> serde_json::Value {
    let steps: Vec<&WalkthroughStep> = match step_filter {
        Some(n) => WALKTHROUGH_STEPS.iter().filter(|s| s.number == n).collect(),
        None => WALKTHROUGH_STEPS.iter().collect(),
    };
    serde_json::json!({
        "schema_version": 1,
        "workspace_dir": workspace_dir.display().to_string(),
        "total_steps": WALKTHROUGH_STEPS.len(),
        "steps": steps,
    })
}

/// First-encounter `"Did you know?"` micro-explanation categories (`SPEC.md` §5A).
#[derive(Debug, Clone, Copy, PartialEq, Eq, Hash, Serialize, Deserialize)]
#[serde(rename_all = "snake_case")]
pub enum MicroTipKind {
    OfflineFallback,
    JitWorkdirAssist,
    CompletedWithCaveat,
    PhiProjectPolicy,
}

impl MicroTipKind {
    pub const fn tip_text(self) -> &'static str {
        match self {
            Self::OfflineFallback => {
                "Did you know? Selfware switched to local FunctionGemma 270M (0 outbound bytes). Run `/restore-primary` when online, or `/tour 2` to learn more."
            }
            Self::JitWorkdirAssist => {
                "Did you know? Use `/undo` anytime to revert both file edits and working-dir/config updates; `.git`, `.env`, and credential paths remain hard-locked (`/tour 3`)."
            }
            Self::CompletedWithCaveat => {
                "Did you know? `CompletedWithCaveat` marks partial/unverified work honestly instead of greenwashing; run `/agents` or spawn a Verifier to reach `Verified` (`/tour 4`)."
            }
            Self::PhiProjectPolicy => {
                "Did you know? Phi tracks `Verified` vs `Caveated` progress, measured compute/wait time, and `50%/80%` timeboxes via `/project` & `/phi policy` (`/tour 5`)."
            }
        }
    }
}

/// Session-bounded registry ensuring each `"Did you know?"` micro-explanation
/// fires at most once per session and never in `--quiet`, `--json`, or headless CI.
#[derive(Debug, Clone, Default)]
pub struct MicroTipRegistry {
    shown: HashSet<MicroTipKind>,
}

impl MicroTipRegistry {
    pub fn new() -> Self {
        Self::default()
    }

    #[allow(dead_code)]
    pub fn has_shown(&self, kind: MicroTipKind) -> bool {
        self.shown.contains(&kind)
    }

    pub fn mark_shown(&mut self, kind: MicroTipKind) {
        self.shown.insert(kind);
    }

    /// Return the 1-line micro-explanation if this is the first encounter in the
    /// session and `suppress` (`quiet` / `json` / `headless`) is `false`.
    pub fn maybe_emit(&mut self, kind: MicroTipKind, suppress: bool) -> Option<&'static str> {
        if suppress || self.shown.contains(&kind) {
            return None;
        }
        self.shown.insert(kind);
        Some(kind.tip_text())
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::boot::wizard::ScriptedIo;

    #[test]
    fn walkthrough_has_six_steps_and_supports_next_try_jump_skip_over_scripted_io() {
        assert_eq!(WALKTHROUGH_STEPS.len(), 6);
        let tmp = tempfile::tempdir().unwrap();
        std::fs::write(tmp.path().join("Cargo.toml"), "[package]\nname=\"demo\"\n").unwrap();

        // 1. Try live on step 1, Next to 2, Jump to 5, Try live on 5, Next to 6, Next completes.
        let mut io = ScriptedIo::new(["t", "", "5", "t", "", ""]);
        let outcome = run_interactive_walkthrough_io(&mut io, tmp.path()).unwrap();
        assert!(outcome.completed);
        assert!(!outcome.skipped);
        assert_eq!(outcome.steps_viewed, vec![1, 2, 5, 6]);
        assert_eq!(outcome.live_checks_run, vec![1, 5]);
        let transcript = io.said.join("\n");
        assert!(transcript.contains("Hardware Fit Scorecard"));
        assert!(transcript.contains("Phi Time & Project Management"));
        assert!(transcript.contains("[Live Step 1]"));
        assert!(transcript.contains("[Live Step 5]"));

        // 2. Skip immediately on step 1 with `s`.
        let mut skip_io = ScriptedIo::new(["s"]);
        let skip_out = run_interactive_walkthrough_io(&mut skip_io, tmp.path()).unwrap();
        assert!(skip_out.skipped);
        assert!(!skip_out.completed);
        assert_eq!(skip_out.steps_viewed, vec![1]);
    }

    #[test]
    fn micro_tip_registry_emits_once_per_session_and_respects_suppression() {
        let mut reg = MicroTipRegistry::new();

        // Suppressed in quiet / json / headless mode without burning the latch.
        assert!(reg
            .maybe_emit(MicroTipKind::OfflineFallback, true)
            .is_none());
        assert!(!reg.has_shown(MicroTipKind::OfflineFallback));

        // First interactive encounter emits tip, second encounter returns None.
        let first = reg
            .maybe_emit(MicroTipKind::OfflineFallback, false)
            .expect("first encounter emits tip");
        assert!(first.contains("Did you know?"));
        assert!(first.contains("/restore-primary"));
        assert!(reg.has_shown(MicroTipKind::OfflineFallback));
        assert!(reg
            .maybe_emit(MicroTipKind::OfflineFallback, false)
            .is_none());

        // Independent tips fire independently.
        assert!(reg
            .maybe_emit(MicroTipKind::CompletedWithCaveat, false)
            .is_some());
        assert!(reg
            .maybe_emit(MicroTipKind::PhiProjectPolicy, false)
            .is_some());
        assert!(reg
            .maybe_emit(MicroTipKind::JitWorkdirAssist, false)
            .is_some());
    }
}
