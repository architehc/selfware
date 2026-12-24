//! Interactive 6-step user-education walkthrough (`<90s`) and first-encounter
//! `"Did you know?"` micro-explanation tracker (`docs/getting-started.md`, `docs/interactive-commands.md`).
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
use crate::engine::hardware_probe::{probe_hardware, HardwareProfile};
use crate::ui::theme::{
    sanitize_for_ascii, strip_ansi_if_no_color, wrap_preserving_words_for_width,
    TerminalAccessibilityProfile,
};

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
        title: "Always-On FunctionGemma-270M Monitor & Explicit Offline Fallback",
        summary: "FunctionGemma 270M uses 273 MiB GGUF weights (~520-624 MiB RAM with KV & scratch;\n\
                  idle `boot --monitor` runs lightweight without loaded weights). With `--offline`\n\
                  (0 outbound bytes air-gap), `--allow-offline-fallback`, or your explicit recovery\n\
                  approval (never silent background failover without consent), Selfware runs local\n\
                  loopback `NativeGemma3Engine` (non-air-gapped failover keeps optional primary\n\
                  health probes) and restores via `/restore-primary`.",
        commands: "CLI: `selfware --offline` · `selfware --allow-offline-fallback` · `selfware boot --monitor` · Chat: `/restore-primary`",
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

/// Sanitize a static walkthrough UI-chrome fragment according to `profile` (`NO_COLOR` + `ASCII`).
///
/// Use ONLY for built-in tour chrome/copy (headers, dividers, control legends, static step prose)
/// — never for user workspace paths, filenames, or file contents (use [`apply_profile_content_text`]).
fn apply_profile_chrome_text(text: &str, profile: &TerminalAccessibilityProfile) -> String {
    let stripped = strip_ansi_if_no_color(text, profile.no_color);
    if profile.ascii_only {
        sanitize_for_ascii(&stripped)
    } else {
        stripped
    }
}

/// Prepare dynamic workspace/file/host content according to `profile`: strips ANSI escape
/// sequences under `no_color` and escapes terminal control characters while preserving all
/// UTF-8 codepoints byte-for-byte even when `profile.ascii_only` is active.
fn apply_profile_content_text(text: &str, profile: &TerminalAccessibilityProfile) -> String {
    let stripped = strip_ansi_if_no_color(text, profile.no_color);
    crate::output::live::escape_controls(&stripped)
}

/// Reflow a multi-line static walkthrough chrome paragraph into wrapped lines fitting `profile.columns`.
fn format_tour_lines(
    indent: &str,
    raw_text: &str,
    profile: &TerminalAccessibilityProfile,
) -> Vec<String> {
    let collapsed = raw_text
        .lines()
        .map(str::trim)
        .filter(|l| !l.is_empty())
        .collect::<Vec<_>>()
        .join(" ");
    let prepared = apply_profile_chrome_text(&format!("{indent}{collapsed}"), profile);
    wrap_preserving_words_for_width(&prepared, profile.columns.max(20))
}

/// Reflow a live preview / workspace-content line into wrapped lines fitting `profile.columns`
/// while preserving UTF-8 workspace paths, filenames, and user content byte-for-byte.
fn format_tour_content_lines(
    indent: &str,
    content_text: &str,
    profile: &TerminalAccessibilityProfile,
) -> Vec<String> {
    let collapsed = content_text
        .lines()
        .map(str::trim)
        .filter(|l| !l.is_empty())
        .collect::<Vec<_>>()
        .join(" ");
    let prepared = apply_profile_content_text(&format!("{indent}{collapsed}"), profile);
    wrap_preserving_words_for_width(&prepared, profile.columns.max(20))
}

/// Clamp divider column width to `profile.columns.clamp(32, 72)` while never exceeding
/// `profile.columns` even on extreme `< 32`-column terminals.
fn tour_divider_width(profile: &TerminalAccessibilityProfile) -> usize {
    profile.columns.clamp(32, 72).min(profile.columns.max(20))
}

/// Build an interactive prompt string guaranteed to fit within `profile.columns`
/// and respect `profile.ascii_only` / `profile.no_color`.
fn build_tour_prompt(profile: &TerminalAccessibilityProfile) -> String {
    let cols = profile.columns.max(20);
    let raw = if cols >= 66 {
        "  [Enter/n=Next | p=Back | t=Try | 1-6=Jump | ?=Help | q=Quit]: "
    } else if cols >= 46 {
        "  [n=Next|p=Back|t=Try|1-6|?=Help|q=Quit]: "
    } else if cols >= 34 {
        "  [Enter/n|p=Back|t=Try|1-6|?|q]: "
    } else {
        " [n/p/t/1-6/?/q]: "
    };
    let clean = apply_profile_chrome_text(raw, profile);
    crate::ui::components::truncate_to_display_width(&clean, cols)
}

fn emit_tour_lines(
    io: &mut dyn BootIo,
    indent: &str,
    text: &str,
    profile: &TerminalAccessibilityProfile,
) {
    for line in format_tour_lines(indent, text, profile) {
        io.say(&line);
    }
}

fn emit_tour_content_lines(
    io: &mut dyn BootIo,
    indent: &str,
    content_text: &str,
    profile: &TerminalAccessibilityProfile,
) {
    for line in format_tour_content_lines(indent, content_text, profile) {
        io.say(&line);
    }
}

/// Structured, honesty-checked Step 1 hardware & disk fit evaluation (`AGENTS.md` Rules 3 & 4).
#[derive(Debug, Clone, PartialEq, Eq, Serialize)]
pub struct Step1HardwareFitSummary {
    pub cpu_brand: String,
    pub cpu_cores: usize,
    pub simulated: bool,
    pub ram_measured: bool,
    pub disk_measured: bool,
    pub usable_memory_mb: Option<u64>,
    pub disk_available_mb: Option<u64>,
    pub standard_disk_reserve_mb: u64,
    pub fit_verified: bool,
    pub fitting_models_count: Option<usize>,
    pub total_cohort_models: usize,
    pub fit_status: String,
}

fn is_hardware_memory_measured(hw: &HardwareProfile) -> bool {
    if !hw.ram_available_measured || hw.ram_available_mb == 0 {
        return false;
    }
    if let Some(gpu) = hw.primary_gpu() {
        if !gpu.unified_memory && gpu.vram_total_mb > 0 && hw.preferred_backend().is_gpu() {
            return gpu.vram_free_measured && gpu.usable_discrete_vram_mb() > 0;
        }
        if gpu.unified_memory {
            let has_working_set =
                hw.metal_working_set_mb.filter(|&m| m > 0).is_some() || gpu.vram_free_measured;
            return has_working_set && hw.effective_accelerator_memory_mb() > 0;
        }
    }
    true
}

/// Evaluate Step 1 hardware fit without ever printing `"0/N models fit"` when RAM or disk is
/// unmeasured or comes from a simulated hardware profile (`CohortFitVerdict::SimulatedUnverified`).
pub(crate) fn evaluate_step1_hardware_fit(
    hw: &HardwareProfile,
    disk_mb: Option<u64>,
    disk_measured: bool,
) -> Step1HardwareFitSummary {
    let effective_disk_measured = !hw.simulated && disk_measured && disk_mb.is_some();
    let scorecard = build_host_upgrade_scorecard(
        hw,
        if hw.simulated {
            hw.disk_available_mb.or(disk_mb)
        } else {
            effective_disk_measured.then_some(disk_mb.unwrap_or(0))
        },
        effective_disk_measured,
        false,
    );
    let raw_ram_present = is_hardware_memory_measured(hw) && scorecard.usable_memory_mb.is_some();
    let effective_ram_measured = !hw.simulated && raw_ram_present;
    let sim_disk_mb = hw.disk_available_mb.or(disk_mb);
    let raw_disk_present = sim_disk_mb.is_some();
    let total_cohort_models = scorecard.candidates.len();

    let (fit_verified, fitting_models_count, fit_status) = if hw.simulated {
        let reason = match (raw_ram_present, raw_disk_present) {
            (false, false) => "simulated profile; RAM and disk unmeasured",
            (false, true) => "simulated profile; RAM unmeasured",
            (true, false) => "simulated profile; disk unmeasured",
            (true, true) => "simulated profile; RAM and disk unverified on live host",
        };
        (false, None, format!("fit unverified ({reason})"))
    } else if !effective_ram_measured && !effective_disk_measured {
        (
            false,
            None,
            "fit unverified (RAM and disk unmeasured)".to_string(),
        )
    } else if !effective_ram_measured {
        (false, None, "fit unverified (RAM unmeasured)".to_string())
    } else if !effective_disk_measured {
        (false, None, "fit unverified (disk unmeasured)".to_string())
    } else {
        let ram_fit_count = scorecard
            .candidates
            .iter()
            .filter(|c| c.fits_memory)
            .count();
        let fit_count = scorecard
            .candidates
            .iter()
            .filter(|c| c.fits_memory && c.fits_standard_disk)
            .count();
        let status = if fit_count < ram_fit_count {
            format!(
                "{fit_count}/{total_cohort_models} cohort models fit ({ram_fit_count}/{total_cohort_models} fit RAM, disk below reserve)"
            )
        } else {
            format!("{fit_count}/{total_cohort_models} cohort models fit")
        };
        (true, Some(fit_count), status)
    };

    Step1HardwareFitSummary {
        cpu_brand: hw.cpu_brand.clone(),
        cpu_cores: hw.cpu_cores,
        simulated: hw.simulated,
        ram_measured: effective_ram_measured,
        disk_measured: effective_disk_measured,
        usable_memory_mb: if effective_ram_measured || (hw.simulated && raw_ram_present) {
            scorecard.usable_memory_mb
        } else {
            None
        },
        disk_available_mb: if effective_disk_measured {
            scorecard.disk_available_mb
        } else if hw.simulated {
            sim_disk_mb
        } else {
            None
        },
        standard_disk_reserve_mb: STANDARD_DISK_RESERVE_MB,
        fit_verified,
        fitting_models_count,
        total_cohort_models,
        fit_status,
    }
}

fn format_step1_hardware_fit_from_summary(
    summary: &Step1HardwareFitSummary,
    profile: &TerminalAccessibilityProfile,
) -> String {
    let sep = if profile.ascii_only { "*" } else { "·" };
    let ram_label = match (
        summary.ram_measured,
        summary.simulated,
        summary.usable_memory_mb,
    ) {
        (true, false, Some(mb)) => format!("{mb} MiB"),
        (false, true, Some(mb)) => format!("{mb} MiB (simulated)"),
        _ => "unmeasured".to_string(),
    };
    let disk_label = match (
        summary.disk_measured,
        summary.simulated,
        summary.disk_available_mb,
    ) {
        (true, false, Some(mb)) => {
            format!(
                "{mb} MiB (reserve={} MiB)",
                summary.standard_disk_reserve_mb
            )
        }
        (false, true, Some(mb)) => format!(
            "{mb} MiB (simulated, reserve={} MiB)",
            summary.standard_disk_reserve_mb
        ),
        _ => format!(
            "unmeasured (reserve={} MiB)",
            summary.standard_disk_reserve_mb
        ),
    };
    let raw = format!(
        "[Live Step 1] CPU={} ({} cores) {sep} usable_ram={} {sep} disk={} {sep} {}",
        summary.cpu_brand, summary.cpu_cores, ram_label, disk_label, summary.fit_status
    );
    apply_profile_content_text(&raw, profile)
}

#[cfg(test)]
pub(crate) fn format_step1_hardware_fit_preview(
    hw: &HardwareProfile,
    disk_mb: Option<u64>,
    disk_measured: bool,
    profile: &TerminalAccessibilityProfile,
) -> String {
    let summary = evaluate_step1_hardware_fit(hw, disk_mb, disk_measured);
    format_step1_hardware_fit_from_summary(&summary, profile)
}

fn probe_step1_hardware_fit() -> Step1HardwareFitSummary {
    let hw = probe_hardware();
    let (disk_mb, disk_measured) = if hw.simulated {
        (hw.disk_available_mb, false)
    } else {
        let (mb, measured) = detect_available_disk_measured(&boot_dir());
        (measured.then_some(mb), measured)
    };
    evaluate_step1_hardware_fit(&hw, disk_mb, disk_measured)
}

fn is_regular_non_symlink_file(path: &Path) -> bool {
    std::fs::symlink_metadata(path).is_ok_and(|meta| {
        !crate::boot::model::metadata_is_symlink_or_reparse(&meta) && meta.file_type().is_file()
    })
}

pub(crate) fn is_verified_fg270m_base_cached(boot_dir: &Path) -> bool {
    let base_path = boot_dir.join(MODEL_FILE_NAME);
    crate::boot::model::find_boot_model_spec(crate::boot::model::SHIPPED_BOOT_MODEL_ID)
        .is_some_and(|spec| crate::boot::model::verify_catalog_model_file_cached(&base_path, spec))
        && crate::engine::inspect_gguf_file(&base_path).is_ok_and(|pf| pf.tensor_count > 0)
}

pub(crate) const FG270M_V5_PROMOTED_Q8_0_FILENAME: &str = "functiongemma-270m-boot-rlvr-q8_0.gguf";
pub(crate) const FG270M_V5_PROMOTED_Q8_0_MODEL_ID: &str = "functiongemma-270m-boot-rlvr-q8_0";
/// Pinned SHA-256 digest of the promoted v5 RLVR FunctionGemma 270M Q8_0 GGUF
/// recorded in `models/boot-assistant-ft/functiongemma_release_manifest.json`.
pub(crate) const FG270M_V5_PROMOTED_Q8_0_SHA256: &str =
    "d61d9c96021cf519ce7dcf8468d3a5d68fe26b6a1f06911ab7d7116445ec6788";

pub(crate) fn is_verified_fg270m_promoted_cached(
    workspace_dir: &Path,
    boot_dir: &Path,
    cwd_rel_override: Option<&Path>,
) -> bool {
    is_verified_fg270m_promoted_cached_with_sha256(
        workspace_dir,
        boot_dir,
        cwd_rel_override,
        FG270M_V5_PROMOTED_Q8_0_SHA256,
    )
}

pub(crate) fn is_verified_fg270m_promoted_cached_with_sha256(
    workspace_dir: &Path,
    boot_dir: &Path,
    cwd_rel_override: Option<&Path>,
    expected_sha256: &str,
) -> bool {
    let expected_norm = expected_sha256.trim();
    if !crate::boot::model::is_valid_sha256_hex(expected_norm) {
        return false;
    }
    let rel = format!("models/boot-assistant-ft/{FG270M_V5_PROMOTED_Q8_0_FILENAME}");
    let cwd_candidate = match cwd_rel_override {
        Some(base) => base.join(&rel),
        None => Path::new(&rel).to_path_buf(),
    };
    [
        cwd_candidate,
        workspace_dir.join(&rel),
        boot_dir.join(FG270M_V5_PROMOTED_Q8_0_FILENAME),
    ]
    .iter()
    .any(|cand| {
        if crate::boot::model::validate_custom_boot_gemma3_gguf(cand).is_err() {
            return false;
        }
        if let Some(parent) = cand.parent().filter(|p| !p.as_os_str().is_empty()) {
            match crate::boot::offline_fallback::FunctionGemmaReleaseManifest::load_from_dir(parent)
            {
                Ok(Some(manifest)) => {
                    if let Some(entry) =
                        manifest.entry_for_filename(FG270M_V5_PROMOTED_Q8_0_FILENAME)
                    {
                        if !entry.promotion_state.is_eligible_for_default_selection() {
                            return false;
                        }
                        if entry
                            .sha256
                            .as_deref()
                            .is_some_and(|m_sha| !m_sha.trim().eq_ignore_ascii_case(expected_norm))
                        {
                            return false;
                        }
                    }
                }
                Ok(None) => {}
                Err(_) => return false,
            }
        }
        crate::boot::hf_hub::verify_planned_gguf_cached_in_dir(
            cand,
            FG270M_V5_PROMOTED_Q8_0_MODEL_ID,
            expected_norm,
            None,
        )
    })
}

/// Execute a safe, zero-network local live preview for step `1..=6` honoring `profile`
/// (converting only decorative chrome separators under `ascii_only` while preserving
/// UTF-8 workspace paths, filenames, and hardware identifiers byte-for-byte).
pub fn run_step_live_preview_with_profile(
    step_number: usize,
    workspace_dir: &Path,
    profile: &TerminalAccessibilityProfile,
) -> String {
    if step_number == 1 {
        let summary = probe_step1_hardware_fit();
        return format_step1_hardware_fit_from_summary(&summary, profile);
    }
    let sep = if profile.ascii_only { "*" } else { "·" };
    let raw = match step_number {
        2 => {
            let mem = measure_memory_snapshot();
            let rss_label = if mem.selfware_rss_mb > 0 {
                format!("{} MiB", mem.selfware_rss_mb)
            } else {
                "unmeasured".to_string()
            };
            let bdir = boot_dir();
            let base_cached = is_verified_fg270m_base_cached(&bdir);
            let v5_promoted_cached = is_verified_fg270m_promoted_cached(workspace_dir, &bdir, None);
            format!(
                "[Live Step 2] selfware_rss={} (fg270m: 273 MiB GGUF weights, ~520-624 MiB RAM with KV & scratch; idle monitor runs without loaded weights) {sep} fg270m_base_cached={} {sep} fg270m_v5_promoted_q8_cached={}",
                rss_label, base_cached, v5_promoted_cached
            )
        }
        3 => {
            let has_cargo = is_regular_non_symlink_file(&workspace_dir.join("Cargo.toml"));
            let has_git = workspace_dir.join(".git").symlink_metadata().is_ok_and(|m| {
                !crate::boot::model::metadata_is_symlink_or_reparse(&m)
            });
            let has_pkg = is_regular_non_symlink_file(&workspace_dir.join("package.json"));
            format!(
                "[Live Step 3] workspace=`{}` {sep} manifests(Cargo={}, package.json={}, .git={}) {sep} hard-denied secrets remain locked",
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
                "[Live Step 4] Active tracked resources in registry={active_resources} {sep} Caveated runs never mask as Verified"
            )
        }
        5 => {
            let store_path = workspace_dir.join(".selfware/phi_projects.json");
            let store_regular = is_regular_non_symlink_file(&store_path);
            let proj_count = if store_regular {
                crate::phi::project_tracker::ProjectTracker::load_from_path(&store_path)
                    .map(|t| t.projects.len())
                    .unwrap_or(0)
            } else {
                0
            };
            format!(
                "[Live Step 5] tracker_store_exists={} {sep} tracked_projects={proj_count} {sep} default checkpoints=[50%, 80%]",
                store_regular
            )
        }
        6 => format!(
            "[Live Step 6] Web Panel URL: http://127.0.0.1:7777/panel (via `selfware self-evolve`) {sep} Sovereign Mesh: `selfware mobile pair --qr`"
        ),
        _ => "Unknown walkthrough step (expected 1..=6).".to_string(),
    };
    apply_profile_content_text(&raw, profile)
}

/// Execute a safe, zero-network local live preview for step `1..=6`.
#[allow(dead_code)]
pub fn run_step_live_preview(step_number: usize, workspace_dir: &Path) -> String {
    run_step_live_preview_with_profile(
        step_number,
        workspace_dir,
        &TerminalAccessibilityProfile::detect(),
    )
}

/// Interactive 6-step walkthrough over [`BootIo`] with an explicit
/// [`TerminalAccessibilityProfile`] (width-aware, `NO_COLOR`, ASCII, keyboard-only).
///
/// Keyboard controls:
/// - `Enter` / `n` / `next` / `]` / `j`: Next step
/// - `p` / `prev` / `previous` / `b` / `back` / `[` / `k`: Previous step (clamped at Step 1)
/// - `t` / `try` / `try live` / `live`: Run live read-only step preview
/// - `1`..`6` or `jump 1`..`jump 6`: Jump directly to step
/// - `?` / `h` / `help`: Print compact keyboard controls legend wrapped to `profile.columns`
/// - `s` / `q` / `skip` / `quit` / `exit` / `\x1b` (ESC): Exit walkthrough cleanly
pub fn run_interactive_walkthrough_io_with_profile(
    io: &mut dyn BootIo,
    workspace_dir: &Path,
    profile: &TerminalAccessibilityProfile,
) -> Result<WalkthroughOutcome> {
    let div_w = tour_divider_width(profile);
    let eq_div = "=".repeat(div_w);
    let sub_div = format!("  {}", "-".repeat(div_w.saturating_sub(2)));

    io.say("");
    io.say(&eq_div);
    emit_tour_lines(
        io,
        "  ",
        "Selfware 6-Step Interactive Walkthrough (<90s)",
        profile,
    );
    emit_tour_lines(
        io,
        "  ",
        "Controls: [Enter/n/j/]]=Next · [p/b/k/[]=Back · [t]=Try live · [1-6]=Jump · [?]=Help · [s/q/Esc]=Quit",
        profile,
    );
    io.say(&eq_div);

    let prompt = build_tour_prompt(profile);
    let mut idx = 0usize;
    let mut steps_viewed = Vec::new();
    let mut live_checks_run = Vec::new();

    while idx < WALKTHROUGH_STEPS.len() {
        let step = &WALKTHROUGH_STEPS[idx];
        if !steps_viewed.contains(&step.number) {
            steps_viewed.push(step.number);
        }

        io.say("");
        emit_tour_lines(
            io,
            "  ",
            &format!(
                "[{}/{}] {}",
                step.number,
                WALKTHROUGH_STEPS.len(),
                step.title
            ),
            profile,
        );
        io.say(&sub_div);
        emit_tour_lines(io, "  ", step.summary, profile);
        emit_tour_lines(io, "  ", &format!("Commands -> {}", step.commands), profile);
        emit_tour_lines(
            io,
            "  ",
            &format!("Live -> {}", step.live_action_hint),
            profile,
        );

        loop {
            let raw = io.ask(&prompt)?;
            let is_esc_line = raw.contains('\x1b')
                && raw
                    .trim_matches(|c: char| c.is_whitespace() || c == '\x1b')
                    .is_empty();
            let cmd = raw.trim().to_ascii_lowercase();
            if is_esc_line
                || matches!(
                    cmd.as_str(),
                    "s" | "q" | "skip" | "quit" | "exit" | "\x1b" | "esc" | "escape"
                )
            {
                emit_tour_lines(
                    io,
                    "  ",
                    "Walkthrough skipped. Run `/tour` or `selfware tour` anytime.",
                    profile,
                );
                return Ok(WalkthroughOutcome {
                    steps_viewed,
                    live_checks_run,
                    skipped: true,
                    completed: false,
                });
            }

            match cmd.as_str() {
                "" | "n" | "next" | "]" | "j" => {
                    idx += 1;
                    break;
                }
                "p" | "prev" | "previous" | "b" | "back" | "[" | "k" => {
                    if idx == 0 {
                        emit_tour_lines(
                            io,
                            "  ",
                            &format!("Already at step 1/{}.", WALKTHROUGH_STEPS.len()),
                            profile,
                        );
                        continue;
                    }
                    idx -= 1;
                    break;
                }
                "t" | "try" | "try live" | "live" => {
                    let preview =
                        run_step_live_preview_with_profile(step.number, workspace_dir, profile);
                    emit_tour_content_lines(io, "  ", &preview, profile);
                    if !live_checks_run.contains(&step.number) {
                        live_checks_run.push(step.number);
                    }
                    continue;
                }
                "?" | "h" | "help" => {
                    emit_tour_lines(
                        io,
                        "  ",
                        "Keyboard controls: Enter/n/j/] = Next step · p/b/k/[ = Previous step · t/live = Run live check · 1-6 (or jump 1-6) = Jump to step · ?/h = Help · s/q/Esc = Exit tour.",
                        profile,
                    );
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
                    emit_tour_lines(
                        io,
                        "  ",
                        "Enter/n=Next, p=Back, t=Try live, 1..6=Jump, ?=Help, or s/q/Esc=Quit.",
                        profile,
                    );
                }
            }
        }
    }

    io.say("");
    emit_tour_lines(
        io,
        "  ",
        "Walkthrough complete! Use `/tour` inside chat or open `/panel` in `selfware self-evolve`.",
        profile,
    );
    Ok(WalkthroughOutcome {
        steps_viewed,
        live_checks_run,
        skipped: false,
        completed: true,
    })
}

/// Interactive 6-step walkthrough over [`BootIo`] (testable via `ScriptedIo`).
pub fn run_interactive_walkthrough_io(
    io: &mut dyn BootIo,
    workspace_dir: &Path,
) -> Result<WalkthroughOutcome> {
    run_interactive_walkthrough_io_with_profile(
        io,
        workspace_dir,
        &TerminalAccessibilityProfile::detect(),
    )
}

/// Format all 6 walkthrough steps (or a single `1..=6` step) honoring `profile`
/// (`columns` wrapping, `ascii_only`, and `no_color`).
pub fn format_walkthrough_text_with_profile(
    step_filter: Option<usize>,
    workspace_dir: &Path,
    profile: &TerminalAccessibilityProfile,
) -> String {
    let steps: Vec<&WalkthroughStep> = match step_filter {
        Some(n) => WALKTHROUGH_STEPS.iter().filter(|s| s.number == n).collect(),
        None => WALKTHROUGH_STEPS.iter().collect(),
    };
    if steps.is_empty() {
        return format_tour_lines(
            "",
            "Usage: `/tour` (all 6 steps) or `/tour <1..6>` (also `/walkthrough`).",
            profile,
        )
        .join("\n");
    }

    let div_w = tour_divider_width(profile);
    let mut lines: Vec<String> = Vec::new();
    lines.extend(format_tour_lines(
        "",
        "Selfware 6-Step Interactive Walkthrough (<90s)",
        profile,
    ));
    lines.push("-".repeat(div_w));

    for (i, step) in steps.iter().enumerate() {
        if i > 0 {
            lines.push(String::new());
        }
        lines.extend(format_tour_lines(
            "  ",
            &format!(
                "[{}/{}] {}",
                step.number,
                WALKTHROUGH_STEPS.len(),
                step.title
            ),
            profile,
        ));
        lines.extend(format_tour_lines("    ", step.summary, profile));
        lines.extend(format_tour_lines(
            "    ",
            &format!("Commands -> {}", step.commands),
            profile,
        ));
    }

    if step_filter.is_some() {
        if let Some(s) = steps.first() {
            lines.push(String::new());
            let preview = run_step_live_preview_with_profile(s.number, workspace_dir, profile);
            lines.extend(format_tour_content_lines("  ", &preview, profile));
        }
    }

    lines.join("\n").trim_end().to_string()
}

/// Format all 6 walkthrough steps (or a single `1..=6` step) as clean text.
pub fn format_walkthrough_text(step_filter: Option<usize>, workspace_dir: &Path) -> String {
    format_walkthrough_text_with_profile(
        step_filter,
        workspace_dir,
        &TerminalAccessibilityProfile::detect(),
    )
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
    let mut payload = serde_json::json!({
        "schema_version": 1,
        "workspace_dir": workspace_dir.display().to_string(),
        "total_steps": WALKTHROUGH_STEPS.len(),
        "steps": steps,
    });
    if let Some(s) = step_filter.and_then(|_| steps.first().copied()) {
        let profile = TerminalAccessibilityProfile::detect();
        if s.number == 1 {
            let summary = probe_step1_hardware_fit();
            let preview = format_step1_hardware_fit_from_summary(&summary, &profile);
            payload["live_preview"] = serde_json::json!(preview);
            payload["step1_hardware_fit"] =
                serde_json::to_value(&summary).unwrap_or(serde_json::Value::Null);
        } else {
            payload["live_preview"] = serde_json::json!(run_step_live_preview_with_profile(
                s.number,
                workspace_dir,
                &profile
            ));
        }
    }
    payload
}

/// First-encounter `"Did you know?"` micro-explanation categories (`docs/interactive-commands.md`).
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
                "Did you know? With explicit offline fallback (`--offline` for 0-outbound-byte air-gap, `--allow-offline-fallback`, or approved recovery), Selfware runs local loopback FunctionGemma 270M (273 MiB GGUF weights, ~520 MiB+ RAM with KV & scratch). Run `/restore-primary` when online, or `/tour 2` to learn more."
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

    /// Profile-formatted micro-explanation wrapped to `profile.columns` and honoring
    /// `profile.ascii_only` / `profile.no_color`.
    #[allow(dead_code)]
    pub fn maybe_emit_for_profile(
        &mut self,
        kind: MicroTipKind,
        suppress: bool,
        profile: &TerminalAccessibilityProfile,
    ) -> Option<String> {
        let raw = self.maybe_emit(kind, suppress)?;
        Some(format_tour_lines("", raw, profile).join("\n"))
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::boot::wizard::ScriptedIo;
    use std::collections::VecDeque;

    #[derive(Default)]
    struct CapturingTourIo {
        answers: VecDeque<String>,
        said: Vec<String>,
        asked: Vec<String>,
    }

    impl CapturingTourIo {
        fn new(answers: impl IntoIterator<Item = impl Into<String>>) -> Self {
            Self {
                answers: answers.into_iter().map(Into::into).collect(),
                said: Vec::new(),
                asked: Vec::new(),
            }
        }
    }

    impl BootIo for CapturingTourIo {
        fn say(&mut self, message: &str) {
            self.said.push(message.to_string());
        }

        fn ask(&mut self, prompt: &str) -> Result<String> {
            self.asked.push(prompt.to_string());
            Ok(self.answers.pop_front().unwrap_or_default())
        }
    }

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

        let default_preview = run_step_live_preview(3, tmp.path());
        assert!(default_preview.contains("[Live Step 3]"));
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

        let mut narrow_reg = MicroTipRegistry::new();
        let narrow_ascii = TerminalAccessibilityProfile::for_test(true, true, true, 40);
        let wrapped_tip = narrow_reg
            .maybe_emit_for_profile(MicroTipKind::OfflineFallback, false, &narrow_ascii)
            .expect("profile-formatted tip");
        assert!(wrapped_tip.is_ascii());
        for line in wrapped_tip.lines() {
            assert!(crate::ui::components::visible_width(line) <= 40);
        }
    }

    #[test]
    fn step_2_truthfully_describes_explicit_offline_fallback_without_silent_failover_claims() {
        assert_eq!(WALKTHROUGH_STEPS.len(), 6);
        let step2 = &WALKTHROUGH_STEPS[1];
        assert_eq!(step2.number, 2);
        assert!(step2.summary.contains("--offline"));
        assert!(step2.summary.contains("--allow-offline-fallback"));
        assert!(step2
            .summary
            .contains("never silent background failover without consent"));
        assert!(!step2.summary.contains("auto-fails over"));
        assert!(step2.summary.contains("273 MiB GGUF weights"));
        assert!(step2.summary.contains("~520-624 MiB RAM"));
        assert!(!step2.summary.contains("<= 300 MiB"));
        assert!(!step2.summary.contains("<=300 MiB"));

        let tmp = tempfile::tempdir().unwrap();
        let live2 = run_step_live_preview(2, tmp.path());
        assert!(live2.contains("273 MiB GGUF weights"));
        assert!(!live2.contains("<=300 MiB"));
    }

    #[test]
    fn tour_ascii_and_no_color_journeys_emit_pure_7bit_ascii_and_zero_ansi_escapes() {
        let tmp = tempfile::tempdir().unwrap();
        let ascii_ws = tmp.path().join("ascii_workspace");
        std::fs::create_dir_all(&ascii_ws).unwrap();

        let ascii_profile = TerminalAccessibilityProfile::for_test(true, true, true, 60);
        let full_text = format_walkthrough_text_with_profile(None, &ascii_ws, &ascii_profile);
        assert!(
            full_text.is_ascii(),
            "full walkthrough chrome text must be strictly 7-bit ASCII: {full_text:?}"
        );
        assert!(!full_text.contains("\x1b["));

        let host_cpu = probe_hardware().cpu_brand;
        for step_num in 1..=WALKTHROUGH_STEPS.len() {
            let single =
                format_walkthrough_text_with_profile(Some(step_num), &ascii_ws, &ascii_profile);
            let single_chrome = single.replace(&host_cpu, "CPU");
            assert!(
                single_chrome.is_ascii(),
                "step {step_num} formatted chrome must be strictly 7-bit ASCII: {single:?}"
            );
            assert!(!single.contains('\x1b'));
            let live = run_step_live_preview_with_profile(step_num, &ascii_ws, &ascii_profile);
            let live_chrome = live.replace(&host_cpu, "CPU");
            assert!(
                live_chrome.is_ascii(),
                "step {step_num} live preview chrome must be strictly 7-bit ASCII: {live:?}"
            );
            assert!(!live.contains('\x1b'));
        }

        let mut io = CapturingTourIo::new(["?", "t", "n", "t", "n", "t", "\x1b"]);
        let outcome =
            run_interactive_walkthrough_io_with_profile(&mut io, &ascii_ws, &ascii_profile)
                .unwrap();
        assert!(outcome.skipped);
        for line in io.said.iter().chain(io.asked.iter()) {
            let line_chrome = line.replace(&host_cpu, "CPU");
            assert!(
                line_chrome.is_ascii(),
                "interactive chrome/prompt must be 100% 7-bit ASCII: {line:?}"
            );
            assert!(
                !line.contains('\x1b'),
                "interactive output/prompt must contain 0 ANSI escapes: {line:?}"
            );
        }
    }

    #[test]
    fn tour_ascii_preserves_unicode_workspace_paths_and_filenames_byte_for_byte() {
        let tmp = tempfile::tempdir().unwrap();
        let unicode_ws = tmp.path().join("🦊_café_仓库").join("日本語_проект");
        std::fs::create_dir_all(&unicode_ws).unwrap();
        let sample_file = unicode_ws.join("café_日本語.rs");
        std::fs::write(&sample_file, "fn check(x: i32, y: i32) -> bool { x ≤ y }\n").unwrap();
        std::fs::write(unicode_ws.join("Cargo.toml"), "[package]\nname=\"demo\"\n").unwrap();

        let ascii_wide = TerminalAccessibilityProfile::for_test(true, true, true, 220);
        let ws_str = unicode_ws.display().to_string();

        let live3 = run_step_live_preview_with_profile(3, &unicode_ws, &ascii_wide);
        assert!(
            live3.contains(&ws_str),
            "Step 3 live preview under ascii_only must preserve Unicode workspace path byte-for-byte: {live3:?}"
        );
        assert!(
            !live3.contains('·'),
            "Step 3 live preview under ascii_only must convert chrome `·` separators to ASCII `*`: {live3:?}"
        );
        let live3_chrome = live3.replace(&ws_str, "WS");
        assert!(
            live3_chrome.is_ascii(),
            "all Step 3 chrome outside workspace path must be pure 7-bit ASCII: {live3_chrome:?}"
        );

        let formatted_step3 =
            format_walkthrough_text_with_profile(Some(3), &unicode_ws, &ascii_wide);
        assert!(
            formatted_step3.contains(&ws_str),
            "format_walkthrough_text_with_profile under ascii_only must preserve Unicode workspace path byte-for-byte: {formatted_step3:?}"
        );
        let formatted_chrome = formatted_step3.replace(&ws_str, "WS");
        assert!(
            formatted_chrome.is_ascii(),
            "walkthrough chrome outside workspace path must be pure 7-bit ASCII: {formatted_chrome:?}"
        );

        let mut io = CapturingTourIo::new(["3", "t", "q"]);
        let outcome =
            run_interactive_walkthrough_io_with_profile(&mut io, &unicode_ws, &ascii_wide).unwrap();
        assert!(outcome.skipped);
        let joined = io.said.join("\n");
        assert!(
            joined.contains(&ws_str),
            "interactive walkthrough under ascii_only must preserve Unicode workspace path byte-for-byte:\n{joined}"
        );
        assert_eq!(
            std::fs::read_to_string(&sample_file).unwrap(),
            "fn check(x: i32, y: i32) -> bool { x ≤ y }\n"
        );
    }

    #[test]
    fn tour_narrow_terminal_journey_wraps_every_line_and_prompt_within_40_and_50_columns() {
        let tmp = tempfile::tempdir().unwrap();
        let cjk_ws = tmp.path().join("窄终端验证目录_narrow_tour_workspace");
        std::fs::create_dir_all(&cjk_ws).unwrap();

        for cols in [40usize, 50usize] {
            let profile = TerminalAccessibilityProfile::for_test(true, false, true, cols);

            let rendered_all = format_walkthrough_text_with_profile(None, &cjk_ws, &profile);
            for line in rendered_all.lines() {
                let w = crate::ui::components::visible_width(line);
                assert!(
                    w <= cols,
                    "format_walkthrough_text line width {w} exceeded {cols} cols: {line:?}"
                );
            }

            for step_num in 1..=6 {
                let rendered_step =
                    format_walkthrough_text_with_profile(Some(step_num), &cjk_ws, &profile);
                for line in rendered_step.lines() {
                    let w = crate::ui::components::visible_width(line);
                    assert!(
                        w <= cols,
                        "step {step_num} line width {w} exceeded {cols} cols: {line:?}"
                    );
                }
            }

            let mut io = CapturingTourIo::new(["?", "p", "t", "n", "t", "jump 6", "t", "q"]);
            let outcome =
                run_interactive_walkthrough_io_with_profile(&mut io, &cjk_ws, &profile).unwrap();
            assert!(outcome.skipped);
            for line in &io.said {
                let w = crate::ui::components::visible_width(line);
                assert!(
                    w <= cols,
                    "interactive said line width {w} exceeded {cols} cols: {line:?}"
                );
            }
            for prompt in &io.asked {
                let w = crate::ui::components::visible_width(prompt);
                assert!(
                    w <= cols,
                    "interactive prompt width {w} exceeded {cols} cols: {prompt:?}"
                );
            }
        }
    }

    #[test]
    fn tour_keyboard_only_journey_supports_back_clamp_vim_keys_brackets_jump_help_and_esc() {
        let tmp = tempfile::tempdir().unwrap();
        let profile = TerminalAccessibilityProfile::for_test(true, true, true, 72);

        // Sequence:
        // Step 1: "p" -> clamped ("Already at step 1/6."), "?" -> help legend, "j" -> Step 2
        // Step 2: "]" -> Step 3
        // Step 3: "k" -> back to Step 2
        // Step 2: "[" -> back to Step 1
        // Step 1: "jump 4" -> Step 4
        // Step 4: "back" -> Step 3
        // Step 3: "6" -> Step 6, "live" -> live check 6, "\x1b" -> exit cleanly on ESC!
        let mut io = CapturingTourIo::new([
            "p", "?", "j", "]", "k", "[", "jump 4", "back", "6", "live", "\x1b",
        ]);
        let outcome =
            run_interactive_walkthrough_io_with_profile(&mut io, tmp.path(), &profile).unwrap();
        assert!(outcome.skipped);
        assert!(!outcome.completed);
        assert_eq!(outcome.steps_viewed, vec![1, 2, 3, 4, 6]);
        assert_eq!(outcome.live_checks_run, vec![6]);

        let transcript = io.said.join("\n");
        assert!(
            transcript.contains("Already at step 1/6."),
            "must report clean clamp at step 1: {transcript}"
        );
        assert!(
            transcript.contains("Keyboard controls:"),
            "must print keyboard controls legend on `?`: {transcript}"
        );
        assert!(transcript.contains("[Live Step 6]"));
    }

    fn measured_cpu_hw(
        ram_total_mb: u64,
        ram_available_mb: u64,
        ram_measured: bool,
    ) -> HardwareProfile {
        let mut hw = HardwareProfile::from_json_str(&format!(
            r#"{{"os":"linux","arch":"x86_64","cpu_brand":"Test Xeon","cpu_cores":8,"cpu_isa":"X86Avx2Fma","ram_total_mb":{ram_total_mb},"ram_available_mb":{ram_available_mb},"ram_available_measured":{ram_measured},"gpus":[]}}"#
        ))
        .unwrap();
        hw.simulated = false;
        hw
    }

    #[test]
    fn step_1_never_claims_zero_models_fit_when_ram_or_disk_is_unmeasured_or_simulated() {
        let profile = TerminalAccessibilityProfile::for_test(true, false, true, 120);
        let ascii_narrow = TerminalAccessibilityProfile::for_test(true, true, true, 40);

        // 1. CPU host with RAM unmeasured + disk measured: MUST say "fit unverified (RAM unmeasured)", NEVER "0/6 models fit".
        let hw_ram_unmeasured = measured_cpu_hw(32_768, 16_384, false);
        let sum_ram_unmeasured =
            evaluate_step1_hardware_fit(&hw_ram_unmeasured, Some(50_000), true);
        assert!(!sum_ram_unmeasured.fit_verified);
        assert!(!sum_ram_unmeasured.ram_measured);
        assert!(sum_ram_unmeasured.disk_measured);
        assert_eq!(sum_ram_unmeasured.fitting_models_count, None);
        assert_eq!(
            sum_ram_unmeasured.fit_status,
            "fit unverified (RAM unmeasured)"
        );
        let txt_ram_unmeasured =
            format_step1_hardware_fit_preview(&hw_ram_unmeasured, Some(50_000), true, &profile);
        assert!(txt_ram_unmeasured.contains("usable_ram=unmeasured"));
        assert!(txt_ram_unmeasured.contains("disk=50000 MiB (reserve=4096 MiB)"));
        assert!(txt_ram_unmeasured.contains("fit unverified (RAM unmeasured)"));
        assert!(
            !txt_ram_unmeasured.contains("models fit") && !txt_ram_unmeasured.contains("0/"),
            "must never claim 0/N models fit when RAM is unmeasured: {txt_ram_unmeasured}"
        );

        // 2. Discrete GPU with unmeasured free VRAM (`vram_free_measured: false`) + disk measured.
        let mut hw_dgpu_unmeasured = HardwareProfile::from_json_str(
            r#"{"os":"linux","arch":"x86_64","cpu_brand":"Test Threadripper","cpu_cores":16,"cpu_isa":"X86Avx2Fma","ram_total_mb":65536,"ram_available_mb":48000,"ram_available_measured":true,"gpus":[{"vendor":"Nvidia","name":"RTX 4090","vram_total_mb":24576,"vram_free_mb":24576,"vram_free_measured":false,"unified_memory":false}]}"#,
        )
        .unwrap();
        hw_dgpu_unmeasured.simulated = false;
        let txt_dgpu_unmeasured =
            format_step1_hardware_fit_preview(&hw_dgpu_unmeasured, Some(80_000), true, &profile);
        assert!(txt_dgpu_unmeasured.contains("usable_ram=unmeasured"));
        assert!(txt_dgpu_unmeasured.contains("fit unverified (RAM unmeasured)"));
        assert!(!txt_dgpu_unmeasured.contains("models fit"));

        // 3. Apple Metal unified GPU with unmeasured working-set/free memory + disk measured.
        let mut hw_unified_unmeasured = HardwareProfile::from_json_str(
            r#"{"os":"macos","arch":"aarch64","cpu_brand":"Apple M3","cpu_cores":8,"cpu_isa":"Arm64NeonDotProd","ram_total_mb":16384,"ram_available_mb":0,"ram_available_measured":false,"gpus":[{"vendor":"Apple","name":"Apple M3","vram_total_mb":16384,"vram_free_mb":0,"vram_free_measured":false,"unified_memory":true}]}"#,
        )
        .unwrap();
        hw_unified_unmeasured.simulated = false;
        let txt_unified_unmeasured =
            format_step1_hardware_fit_preview(&hw_unified_unmeasured, Some(60_000), true, &profile);
        assert!(txt_unified_unmeasured.contains("usable_ram=unmeasured"));
        assert!(txt_unified_unmeasured.contains("fit unverified (RAM unmeasured)"));
        assert!(!txt_unified_unmeasured.contains("models fit"));

        // 4. RAM measured + disk unmeasured: MUST say "fit unverified (disk unmeasured)", NEVER "0/N" or "K/N models fit".
        let hw_ram_ok = measured_cpu_hw(32_768, 16_384, true);
        let sum_disk_unmeasured = evaluate_step1_hardware_fit(&hw_ram_ok, None, false);
        assert!(!sum_disk_unmeasured.fit_verified);
        assert!(sum_disk_unmeasured.ram_measured);
        assert!(!sum_disk_unmeasured.disk_measured);
        assert_eq!(sum_disk_unmeasured.fitting_models_count, None);
        assert_eq!(
            sum_disk_unmeasured.fit_status,
            "fit unverified (disk unmeasured)"
        );
        let txt_disk_unmeasured =
            format_step1_hardware_fit_preview(&hw_ram_ok, None, false, &profile);
        assert!(txt_disk_unmeasured.contains("usable_ram=16384 MiB"));
        assert!(txt_disk_unmeasured.contains("disk=unmeasured (reserve=4096 MiB)"));
        assert!(txt_disk_unmeasured.contains("fit unverified (disk unmeasured)"));
        assert!(!txt_disk_unmeasured.contains("models fit"));

        // 5. Both RAM and disk unmeasured: MUST say "fit unverified (RAM and disk unmeasured)".
        let sum_both_unmeasured = evaluate_step1_hardware_fit(&hw_ram_unmeasured, None, false);
        assert!(!sum_both_unmeasured.fit_verified);
        assert_eq!(sum_both_unmeasured.fitting_models_count, None);
        assert_eq!(
            sum_both_unmeasured.fit_status,
            "fit unverified (RAM and disk unmeasured)"
        );
        let txt_both_unmeasured =
            format_step1_hardware_fit_preview(&hw_ram_unmeasured, None, false, &profile);
        assert!(txt_both_unmeasured.contains("usable_ram=unmeasured"));
        assert!(txt_both_unmeasured.contains("disk=unmeasured (reserve=4096 MiB)"));
        assert!(txt_both_unmeasured.contains("fit unverified (RAM and disk unmeasured)"));
        assert!(!txt_both_unmeasured.contains("models fit") && !txt_both_unmeasured.contains("0/"));

        // Narrow 40-column ASCII check on unmeasured output.
        let ascii_preview =
            format_step1_hardware_fit_preview(&hw_ram_unmeasured, None, false, &ascii_narrow);
        assert!(ascii_preview.is_ascii());
        for line in format_tour_content_lines("  ", &ascii_preview, &ascii_narrow) {
            assert!(
                crate::ui::components::visible_width(&line) <= 40,
                "{line:?}"
            );
        }

        // 6. Simulated hardware profiles (`hw.simulated == true`, e.g. `SELFWARE_SIMULATE_HARDWARE_JSON`):
        //    Even with simulated RAM/disk numbers, MUST render simulated-unverified, NEVER "models fit".
        let hw_sim_full = HardwareProfile::from_json_str(
            r#"{"os":"linux","arch":"x86_64","cpu_brand":"Sim Box","cpu_cores":8,"cpu_isa":"X86Avx2Fma","ram_total_mb":32768,"ram_available_mb":24576,"ram_available_measured":true,"disk_available_mb":60000,"gpus":[]}"#,
        )
        .unwrap();
        assert!(hw_sim_full.simulated);
        let sum_sim_full = evaluate_step1_hardware_fit(&hw_sim_full, Some(60_000), false);
        assert!(!sum_sim_full.fit_verified);
        assert_eq!(sum_sim_full.fitting_models_count, None);
        assert!(sum_sim_full
            .fit_status
            .starts_with("fit unverified (simulated profile;"));
        let txt_sim_full =
            format_step1_hardware_fit_preview(&hw_sim_full, Some(60_000), false, &profile);
        assert!(txt_sim_full.contains("usable_ram=24576 MiB (simulated)"));
        assert!(txt_sim_full.contains("disk=60000 MiB (simulated, reserve=4096 MiB)"));
        assert!(!txt_sim_full.contains("models fit"));

        let hw_sim_empty = HardwareProfile::from_json_str(
            r#"{"os":"linux","arch":"x86_64","cpu_brand":"Sim Sparse","cpu_cores":4,"cpu_isa":"X86Avx2Fma","ram_total_mb":8192,"ram_available_mb":0,"ram_available_measured":false,"gpus":[]}"#,
        )
        .unwrap();
        let txt_sim_empty = format_step1_hardware_fit_preview(&hw_sim_empty, None, false, &profile);
        assert!(
            txt_sim_empty.contains("fit unverified (simulated profile; RAM and disk unmeasured)"),
            "{txt_sim_empty}"
        );
        assert!(!txt_sim_empty.contains("models fit"));
    }

    #[test]
    fn step_1_reports_exact_measured_hardware_fit_counts_when_ram_and_disk_are_measured() {
        let profile = TerminalAccessibilityProfile::for_test(true, false, true, 120);

        // 1. Flagship measured workstation (Apple M2 Max, 64 GiB working-set, 232 GiB measured disk): all 6 cohort models fit.
        let mut hw_m2_max = HardwareProfile::from_json_str(
            r#"{"os":"macos","arch":"aarch64","cpu_brand":"Apple M2 Max","cpu_cores":12,"cpu_isa":"Arm64NeonDotProd","ram_total_mb":98304,"ram_available_mb":72000,"ram_available_measured":true,"metal_working_set_mb":65536,"gpus":[{"vendor":"Apple","name":"Apple M2 Max","vram_total_mb":98304,"vram_free_mb":65536,"vram_free_measured":true,"unified_memory":true,"arch_tag":"apple-m2-max"}]}"#,
        )
        .unwrap();
        hw_m2_max.simulated = false;
        let sum_m2 = evaluate_step1_hardware_fit(&hw_m2_max, Some(232_857), true);
        assert!(sum_m2.fit_verified);
        assert!(sum_m2.ram_measured && sum_m2.disk_measured);
        assert_eq!(sum_m2.total_cohort_models, 6);
        assert_eq!(sum_m2.fitting_models_count, Some(6));
        let txt_m2 = format_step1_hardware_fit_preview(&hw_m2_max, Some(232_857), true, &profile);
        assert!(txt_m2.contains("usable_ram=65536 MiB"));
        assert!(txt_m2.contains("disk=232857 MiB (reserve=4096 MiB)"));
        assert!(txt_m2.contains("6/6 cohort models fit"));

        // 2. Mid-range measured host (8 GiB usable RAM, 50 GiB measured disk): subset of cohort models fit.
        let hw_8g = measured_cpu_hw(16_384, 8_192, true);
        let expected_scorecard = build_host_upgrade_scorecard(&hw_8g, Some(50_000), true, false);
        let expected_fits = expected_scorecard
            .candidates
            .iter()
            .filter(|c| c.fits_memory && c.fits_standard_disk)
            .count();
        assert!(expected_fits > 0 && expected_fits < 6);
        let sum_8g = evaluate_step1_hardware_fit(&hw_8g, Some(50_000), true);
        assert!(sum_8g.fit_verified);
        assert_eq!(sum_8g.fitting_models_count, Some(expected_fits));
        let txt_8g = format_step1_hardware_fit_preview(&hw_8g, Some(50_000), true, &profile);
        assert!(txt_8g.contains(&format!("{expected_fits}/6 cohort models fit")));

        // 3. Measured RAM-sufficient host with measured low disk (< 4,096 MiB reserve):
        //    reports 0/6 fit with explicit disk-reserve explanation.
        let hw_16g = measured_cpu_hw(32_768, 16_384, true);
        let sum_low_disk = evaluate_step1_hardware_fit(&hw_16g, Some(2_048), true);
        assert!(sum_low_disk.fit_verified);
        assert_eq!(sum_low_disk.fitting_models_count, Some(0));
        assert!(sum_low_disk.fit_status.contains("0/6 cohort models fit"));
        assert!(sum_low_disk.fit_status.contains("disk below reserve"));

        // 4. Genuinely measured exhausted RAM host (256 MiB measured usable RAM, 50 GiB measured disk):
        //    honest measured 0/6 fit.
        let hw_tiny = measured_cpu_hw(512, 256, true);
        let sum_tiny = evaluate_step1_hardware_fit(&hw_tiny, Some(50_000), true);
        assert!(sum_tiny.fit_verified);
        assert_eq!(sum_tiny.fitting_models_count, Some(0));
        assert_eq!(sum_tiny.fit_status, "0/6 cohort models fit");

        // 5. `format_walkthrough_json(Some(1), ...)` includes structured `step1_hardware_fit` while `None` stays lightweight.
        let tmp = tempfile::tempdir().unwrap();
        let all_json = format_walkthrough_json(None, tmp.path());
        assert!(all_json.get("step1_hardware_fit").is_none());
        let step1_json = format_walkthrough_json(Some(1), tmp.path());
        assert!(step1_json["live_preview"]
            .as_str()
            .unwrap_or("")
            .contains("[Live Step 1]"));
        assert!(
            step1_json["step1_hardware_fit"]["total_cohort_models"]
                .as_u64()
                .unwrap_or(0)
                >= 1
        );
        assert!(step1_json["step1_hardware_fit"]["fit_verified"].is_boolean());
    }

    #[test]
    fn step_1_never_claims_models_fit_from_discrete_or_unified_vram_when_host_ram_is_unmeasured() {
        let profile = TerminalAccessibilityProfile::for_test(true, false, true, 120);

        // 1. Discrete GPU with measured 20 GiB free VRAM (`vram_free_measured: true`)
        //    AND unmeasured host RAM (`ram_available_measured: false`, `ram_available_mb: 0`).
        let mut hw_dgpu_host_ram_unmeasured = HardwareProfile::from_json_str(
            r#"{"os":"linux","arch":"x86_64","cpu_brand":"Test Threadripper","cpu_cores":16,"cpu_isa":"X86Avx2Fma","ram_total_mb":65536,"ram_available_mb":0,"ram_available_measured":false,"gpus":[{"vendor":"Nvidia","name":"RTX 4090","vram_total_mb":24576,"vram_free_mb":20480,"vram_free_measured":true,"unified_memory":false}]}"#,
        )
        .unwrap();
        hw_dgpu_host_ram_unmeasured.simulated = false;

        let sum_dgpu =
            evaluate_step1_hardware_fit(&hw_dgpu_host_ram_unmeasured, Some(80_000), true);
        assert!(!sum_dgpu.ram_measured);
        assert!(!sum_dgpu.fit_verified);
        assert_eq!(sum_dgpu.fitting_models_count, None);
        assert_eq!(sum_dgpu.usable_memory_mb, None);
        assert_eq!(sum_dgpu.fit_status, "fit unverified (RAM unmeasured)");

        let txt_dgpu = format_step1_hardware_fit_preview(
            &hw_dgpu_host_ram_unmeasured,
            Some(80_000),
            true,
            &profile,
        );
        assert!(txt_dgpu.contains("usable_ram=unmeasured"), "{txt_dgpu}");
        assert!(txt_dgpu.contains("fit unverified"), "{txt_dgpu}");
        assert!(
            !txt_dgpu.contains("cohort models fit"),
            "discrete VRAM without measured host RAM must never render N/M cohort models fit: {txt_dgpu}"
        );

        // 2. Unified-memory GPU with `vram_free_measured: true` + `metal_working_set_mb`
        //    AND unmeasured host RAM (`ram_available_measured: false`, `ram_available_mb: 0`).
        let mut hw_uma_host_ram_unmeasured = HardwareProfile::from_json_str(
            r#"{"os":"macos","arch":"aarch64","cpu_brand":"Apple M3 Max","cpu_cores":14,"cpu_isa":"Arm64NeonDotProd","ram_total_mb":65536,"ram_available_mb":0,"ram_available_measured":false,"metal_working_set_mb":49152,"gpus":[{"vendor":"Apple","name":"Apple M3 Max","vram_total_mb":65536,"vram_free_mb":49152,"vram_free_measured":true,"unified_memory":true}]}"#,
        )
        .unwrap();
        hw_uma_host_ram_unmeasured.simulated = false;

        let sum_uma = evaluate_step1_hardware_fit(&hw_uma_host_ram_unmeasured, Some(80_000), true);
        assert!(!sum_uma.ram_measured);
        assert!(!sum_uma.fit_verified);
        assert_eq!(sum_uma.fitting_models_count, None);
        assert_eq!(sum_uma.usable_memory_mb, None);
        assert_eq!(sum_uma.fit_status, "fit unverified (RAM unmeasured)");

        let txt_uma = format_step1_hardware_fit_preview(
            &hw_uma_host_ram_unmeasured,
            Some(80_000),
            true,
            &profile,
        );
        assert!(txt_uma.contains("usable_ram=unmeasured"), "{txt_uma}");
        assert!(txt_uma.contains("fit unverified"), "{txt_uma}");
        assert!(!txt_uma.contains("cohort models fit"), "{txt_uma}");
    }

    #[test]
    fn step2_fg270m_cache_checks_reject_zero_byte_corrupt_and_symlinked_files() {
        let tmp = tempfile::tempdir().unwrap();
        let fake_boot = tmp.path().join("boot");
        let fake_ws = tmp.path().join("ws");
        let fake_cwd = tmp.path().join("cwd");
        std::fs::create_dir_all(&fake_boot).unwrap();
        std::fs::create_dir_all(fake_ws.join("models/boot-assistant-ft")).unwrap();
        std::fs::create_dir_all(&fake_cwd).unwrap();

        let base_file = fake_boot.join(MODEL_FILE_NAME);
        let promoted_file =
            fake_ws.join("models/boot-assistant-ft/functiongemma-270m-boot-rlvr-q8_0.gguf");

        // 0. Lock `FG270M_V5_PROMOTED_Q8_0_SHA256` 1:1 against the shipped release manifest.
        let embedded_manifest: crate::boot::offline_fallback::FunctionGemmaReleaseManifest =
            serde_json::from_str(include_str!(
                "../../models/boot-assistant-ft/functiongemma_release_manifest.json"
            ))
            .expect("parse shipped functiongemma_release_manifest.json");
        let manifest_entry = embedded_manifest
            .entry_for_filename(FG270M_V5_PROMOTED_Q8_0_FILENAME)
            .expect("promoted v5 Q8_0 entry in functiongemma_release_manifest.json");
        assert!(manifest_entry
            .promotion_state
            .is_eligible_for_default_selection());
        assert_eq!(
            manifest_entry.sha256.as_deref(),
            Some(FG270M_V5_PROMOTED_Q8_0_SHA256)
        );

        // 1. Absent -> both false.
        assert!(!is_verified_fg270m_base_cached(&fake_boot));
        assert!(!is_verified_fg270m_promoted_cached(
            &fake_ws,
            &fake_boot,
            Some(&fake_cwd)
        ));

        // 2. Zero-byte files -> both false (never reported cached from Path::is_file()).
        std::fs::write(&base_file, b"").unwrap();
        std::fs::write(&promoted_file, b"").unwrap();
        assert!(!is_verified_fg270m_base_cached(&fake_boot));
        assert!(!is_verified_fg270m_promoted_cached(
            &fake_ws,
            &fake_boot,
            Some(&fake_cwd)
        ));

        // 3. Valid GGUF header (`gemma3`, `tensor_count > 0`) whose SHA-256 does NOT match the
        //    pinned digest MUST be rejected by BOTH base and promoted checks (never `true` from
        //    filename + GGUF header alone).
        let valid_gemma_gguf =
            crate::engine::encode_synthetic_gguf_v3(&crate::engine::SyntheticGgufSpec {
                architecture: "gemma3".to_string(),
                name: "fg270m-rlvr-q8".to_string(),
                u32_kvs: vec![
                    ("gemma3.context_length".to_string(), 32768),
                    ("gemma3.block_count".to_string(), 1),
                    ("gemma3.embedding_length".to_string(), 64),
                ],
                bool_kvs: vec![],
                u32_array_kvs: vec![],
                string_array_kvs: vec![],
                tensors: vec![(
                    "token_embd.weight".to_string(),
                    vec![64, 16],
                    crate::engine::GgmlType::Q8_0,
                )],
            });
        std::fs::write(&base_file, &valid_gemma_gguf).unwrap();
        std::fs::write(&promoted_file, &valid_gemma_gguf).unwrap();
        assert!(
            !is_verified_fg270m_base_cached(&fake_boot),
            "base fg270m must verify pinned catalog size + SHA-256, not just GGUF header"
        );
        assert!(
            !is_verified_fg270m_promoted_cached(&fake_ws, &fake_boot, Some(&fake_cwd)),
            "promoted v5 fg270m must verify pinned release-manifest SHA-256, never GGUF header alone"
        );

        // 4. Exact SHA-256 match satisfies `is_verified_fg270m_promoted_cached_with_sha256`,
        //    while a mismatched 64-hex digest is rejected.
        let synth_sha = crate::boot::model::sha256_file(&promoted_file).unwrap();
        assert!(
            is_verified_fg270m_promoted_cached_with_sha256(
                &fake_ws,
                &fake_boot,
                Some(&fake_cwd),
                &synth_sha,
            ),
            "regular valid gemma3 GGUF matching expected 64-hex SHA-256 must pass promoted cache check"
        );
        assert!(
            !is_verified_fg270m_promoted_cached_with_sha256(
                &fake_ws,
                &fake_boot,
                Some(&fake_cwd),
                &"0".repeat(64),
            ),
            "mismatched SHA-256 must fail closed"
        );

        // 5. Symlink pointing to a GGUF WITH the exact expected SHA-256 MUST still be rejected!
        #[cfg(unix)]
        {
            let real_target = tmp.path().join("real_target.gguf");
            std::fs::write(&real_target, &valid_gemma_gguf).unwrap();
            std::fs::remove_file(&promoted_file).unwrap();
            std::os::unix::fs::symlink(&real_target, &promoted_file).unwrap();
            assert!(
                !is_verified_fg270m_promoted_cached_with_sha256(
                    &fake_ws,
                    &fake_boot,
                    Some(&fake_cwd),
                    &synth_sha,
                ),
                "symlinked promoted GGUF must never be reported cached even when target SHA-256 matches"
            );
        }
    }
}
