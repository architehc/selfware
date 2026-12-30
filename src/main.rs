use std::process::ExitCode;

/// Grace period after shutdown signal before force-exiting (seconds). An idle
/// REPL's SIGTERM drains the session within this grace minus
/// `teardown::SIGNAL_EXIT_MARGIN` (10 s is also `docker stop`'s default
/// SIGTERM→SIGKILL timeout, so the drain must fit inside it rather than
/// extend it).
const SHUTDOWN_GRACE_SECS: u64 = 10;

/// Stack size for the thread the CLI actually runs on. Building the clap
/// command tree (`Cli::parse`) and polling the large `cli::run()` dispatch
/// each need hundreds of KB of frames in debug builds, which fits in the
/// 8MB Linux/macOS main-thread stack but overflows Windows' 1MB default.
/// Run the real entry point on a dedicated thread with a rustc-style
/// large stack so every subcommand works there.
const MAIN_STACK_SIZE: usize = 16 * 1024 * 1024;

fn main() -> ExitCode {
    // Clear the Linux dumpable bit and mark inherited descriptors >= 3
    // close-on-exec before spawning any threads or child processes so
    // sanitized children cannot read `/proc/$PPID/environ` or inherit leaked
    // parent IPC pipes (e.g. CI runner channels or IDE host sockets).
    selfware::safety::process_env::protect_process_env();
    selfware::safety::process_env::cloexec_inherited_fds();
    // SIGPIPE is deliberately left at Rust's default (ignored). Resetting it
    // to SIG_DFL made ANY write to a closed pipe fatal — including pipes to
    // child processes (MCP stdio servers, LSP servers, the PTY shell, the
    // Playwright bridge), killing selfware with no checkpoint. Only a closed
    // stdout/stderr should end the process; the hook below makes that a quiet
    // exit 141 instead of a panic.
    selfware::output::install_closed_pipe_exit_hook();
    // Pre-latch process-wide `--offline` zero-egress enforcement before spawning
    // any background threads, telemetry exporters, or runtime sockets.
    if raw_args_request_offline(std::env::args_os().skip(1))
        || selfware::boot::offline_fallback::is_process_offline_mode()
    {
        selfware::boot::offline_fallback::set_process_offline_mode(true);
    }
    std::thread::Builder::new()
        .name("main".into())
        .stack_size(MAIN_STACK_SIZE)
        .spawn(async_main)
        .expect("failed to spawn main thread")
        .join()
        .unwrap_or_else(|payload| std::panic::resume_unwind(payload))
}

fn raw_args_request_offline<I, S>(args: I) -> bool
where
    I: IntoIterator<Item = S>,
    S: AsRef<std::ffi::OsStr>,
{
    for arg in args {
        let os = arg.as_ref();
        if os == "--" {
            break;
        }
        if os == "--offline" {
            return true;
        }
    }
    false
}

#[tokio::main]
async fn async_main() -> ExitCode {
    // Spawn a signal handler that sets the global shutdown flag.
    // Components (task runner, REPL, TUI) already check for ctrl_c or
    // can poll `selfware::is_shutdown_requested()` to wind down.
    // After the grace period, force-exit to avoid hanging on stuck I/O.
    tokio::spawn(async {
        let mut signals = ShutdownSignals::new();

        // First signal: ask every component to wind down and start a bounded
        // grace timer.
        let reason = signals.recv().await;
        selfware::request_shutdown_with_reason(reason);
        match reason {
            selfware::ShutdownReason::SignalTerminate => {
                if !selfware::output::is_tui_active() {
                    eprintln!("\nReceived SIGTERM, winding down...");
                }
                if let selfware::FirstSignalAction::DrainSessionThenExit { code } =
                    selfware::first_signal_action(reason, selfware::is_repl_waiting_for_input())
                {
                    // An idle REPL never returns to `main`'s session drain:
                    // drain here (MCP servers, kept processes, containers),
                    // bounded to fit inside the grace the signaller gives
                    // us. A second signal cuts it short — the reaper finds
                    // whatever was left.
                    let budget = selfware::resources::teardown::signal_drain_budget(
                        std::time::Duration::from_secs(SHUTDOWN_GRACE_SECS),
                    );
                    let mut forced_second = false;
                    let mut drain_note = None;
                    tokio::select! {
                        line = selfware::resources::teardown::end_process_session_within(budget) => {
                            drain_note = line;
                        }
                        _ = signals.recv() => {
                            forced_second = true;
                        }
                    }
                    selfware::output::restore_terminal_before_exit();
                    if let Some(line) = drain_note {
                        eprintln!("{line}");
                    }
                    if forced_second {
                        eprintln!("\nSecond signal received, forcing immediate exit.");
                    }
                    std::process::exit(code);
                }
            }
            _ => {
                if !selfware::output::is_tui_active() {
                    eprintln!(
                        "\nReceived shutdown signal, winding down... \
                         (press Ctrl-C again to force quit)"
                    );
                }
            }
        }

        // Race the grace period against a SECOND signal. An impatient operator
        // pressing Ctrl-C again should exit immediately instead of waiting out
        // the full grace period (the previous handler ignored further signals,
        // so an active run could hang for the whole window).
        tokio::select! {
            second = signals.recv() => {
                let code = match second {
                    selfware::ShutdownReason::SignalTerminate => 143, // 128 + SIGTERM
                    _ => 130, // 128 + SIGINT
                };
                selfware::boot::model::shutdown_background_boot_server();
                selfware::output::restore_terminal_before_exit();
                eprintln!("\nSecond signal received, forcing immediate exit.");
                std::process::exit(code);
            }
            _ = tokio::time::sleep(std::time::Duration::from_secs(SHUTDOWN_GRACE_SECS)) => {
                let code = match reason {
                    selfware::ShutdownReason::SignalTerminate => 143,
                    selfware::ShutdownReason::UserInterrupt => 130,
                    selfware::ShutdownReason::Timeout => 1,
                };
                selfware::boot::model::shutdown_background_boot_server();
                selfware::output::restore_terminal_before_exit();
                eprintln!("Shutdown grace period expired, forcing exit.");
                std::process::exit(code);
            }
        }
    });

    // Optional localhost health endpoint for container probes.
    selfware::supervision::health::maybe_start_health_endpoint();

    // Let cli::run() complete naturally.  The task runner, interactive
    // REPL, and TUI all have their own signal handling and will wind
    // down when a signal arrives — we no longer race them with
    // tokio::select! which would drop the future mid-flight.
    let result = selfware::cli::run().await;

    // Session end on every non-forced exit (headless runs, subcommands, a
    // REPL/TUI that returned an error): drain what this process still owns.
    // The REPL and TUI already drained on their own way out, so this finds
    // nothing there. stderr, so structured stdout stays pure JSON.
    if let Some(line) = selfware::resources::teardown::end_process_session().await {
        eprintln!("{line}");
    }

    selfware::shutdown_tracing();

    if let Err(e) = &result {
        // Printed once: a run the CLI already reported (`✗ Task failed`, or
        // an interrupt with its resume hint) is not repeated here, and a
        // user interrupt is not labelled an error.
        if let Some(line) = selfware::cli::process_exit_message(e, selfware::failure_reported()) {
            eprintln!("{line}");
        }
    }
    // Same mapping the structured result's `exit_status` uses.
    ExitCode::from(selfware::errors::process_exit_code(
        &result,
        selfware::shutdown_reason(),
    ))
}

/// A re-armable source of shutdown signals. Unlike a bare `tokio::signal::ctrl_c()`
/// future (which must be recreated per await), `recv()` can be awaited any number
/// of times, so the caller can distinguish the first shutdown request from a
/// second "force quit" press.
#[cfg(unix)]
struct ShutdownSignals {
    sigint: tokio::signal::unix::Signal,
    sigterm: tokio::signal::unix::Signal,
}

#[cfg(unix)]
impl ShutdownSignals {
    fn new() -> Self {
        use tokio::signal::unix::{signal, SignalKind};
        Self {
            sigint: signal(SignalKind::interrupt()).expect("failed to register SIGINT handler"),
            sigterm: signal(SignalKind::terminate()).expect("failed to register SIGTERM handler"),
        }
    }

    async fn recv(&mut self) -> selfware::ShutdownReason {
        tokio::select! {
            _ = self.sigint.recv() => selfware::ShutdownReason::UserInterrupt,
            _ = self.sigterm.recv() => selfware::ShutdownReason::SignalTerminate,
        }
    }
}

#[cfg(not(unix))]
struct ShutdownSignals;

#[cfg(not(unix))]
impl ShutdownSignals {
    fn new() -> Self {
        Self
    }

    async fn recv(&mut self) -> selfware::ShutdownReason {
        // ctrl_c() yields a fresh future each call, so it is naturally re-armable.
        let _ = tokio::signal::ctrl_c().await;
        selfware::ShutdownReason::UserInterrupt
    }
}
