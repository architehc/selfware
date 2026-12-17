//! Run Task Example
//!
//! This example demonstrates running a specific coding task with Selfware.
//! It shows how to:
//! 1. Configure the agent programmatically
//! 2. Run a task that involves file operations
//! 3. Use checkpointing for task persistence
//!
//! # Running this example
//!
//! ```bash
//! # Ensure your LLM backend is running
//! cargo run --example run_task
//! ```
//!
//! # What this example does
//!
//! The agent will create a simple Rust function, demonstrating:
//! - File creation with `file_write` tool
//! - Code verification with `cargo_check` tool
//! - Test execution with `cargo_test` tool (if tests are created)

use std::path::{Path, PathBuf};

use anyhow::{Context, Result};
use selfware::agent::Agent;
use selfware::config::{AgentConfig, Config, ExecutionMode, SafetyConfig};

struct IsolatedTaskWorkspace {
    original_cwd: PathBuf,
    /// Dropped AFTER `original_cwd` is restored so Windows/Unix never deletes the active CWD.
    temp_dir: tempfile::TempDir,
    canonical_path: PathBuf,
}

impl IsolatedTaskWorkspace {
    fn enter() -> Result<Self> {
        let original_cwd =
            std::env::current_dir().context("failed to read caller working directory")?;
        let temp_dir =
            tempfile::tempdir().context("failed to create isolated task temporary directory")?;
        let canonical_path = temp_dir
            .path()
            .canonicalize()
            .unwrap_or_else(|_| temp_dir.path().to_path_buf());
        std::env::set_current_dir(&canonical_path).with_context(|| {
            format!(
                "failed to enter isolated task directory {}",
                canonical_path.display()
            )
        })?;
        Ok(Self {
            original_cwd,
            temp_dir,
            canonical_path,
        })
    }

    fn path(&self) -> &Path {
        &self.canonical_path
    }

    fn allowed_glob(&self) -> String {
        format!("{}/**", self.canonical_path.display())
    }
}

impl Drop for IsolatedTaskWorkspace {
    fn drop(&mut self) {
        let _ = std::env::set_current_dir(&self.original_cwd);
        // `self.temp_dir` drops immediately after `drop()` completes, cleaning up
        // only the isolated temporary workspace and never touching `original_cwd`.
        let _ = self.temp_dir.path();
    }
}

fn build_example_config(workspace: &IsolatedTaskWorkspace) -> Config {
    Config {
        // LLM endpoint - change this to your backend
        endpoint: std::env::var("SELFWARE_ENDPOINT")
            .unwrap_or_else(|_| "http://localhost:8000/v1".to_string()),

        // Model name
        model: std::env::var("SELFWARE_MODEL")
            .unwrap_or_else(|_| "Qwen/Qwen3-Coder-Next-FP8".to_string()),

        // Token limits
        max_tokens: 65536,
        context_length: 131072,
        temperature: 0.7,

        // API key (if required by your backend)
        api_key: std::env::var("SELFWARE_API_KEY")
            .ok()
            .map(selfware::config::RedactedString::new),

        // Safety configuration scoped strictly to the isolated TempDir
        safety: SafetyConfig {
            allowed_paths: vec![workspace.allowed_glob()],
            // Prevent access to sensitive files
            denied_paths: vec!["**/.env".to_string(), "**/secrets/**".to_string()],
            // Protect main branches from direct pushes
            protected_branches: vec!["main".to_string(), "master".to_string()],
            // Tools that require explicit confirmation in normal mode
            require_confirmation: vec![
                "git_push".to_string(),
                "file_delete".to_string(),
                "shell_exec".to_string(),
            ],
            strict_permissions: false,
            permissions: vec![],
            trust_gate_tool_results: true,
        },

        // Agent behavior
        agent: AgentConfig {
            // Maximum iterations before stopping
            max_iterations: 50,
            // Timeout per LLM request (5 minutes for slow models)
            step_timeout_secs: 300,
            // Total token budget for the session
            token_budget: 500000,
            // Use XML-based tool parsing (works with all backends)
            native_function_calling: false,
            // Enable streaming for real-time output
            streaming: true,
            ..Default::default()
        },

        // Use YOLO mode inside the isolated TempDir so verification tools can run
        // in non-interactive environments without touching the caller's working tree.
        execution_mode: ExecutionMode::Yolo,

        resources: selfware::config::ResourcesConfig::default(),
        yolo: Default::default(),
        ui: Default::default(),
        continuous_work: Default::default(),
        retry: Default::default(),
        concurrency: Default::default(),
        evolution: Default::default(),
        models: Default::default(),
        context_mode: Default::default(),
        context_fit_ratio: Default::default(),
        compact_mode: false,
        verbose_mode: false,
        show_tokens: false,
        extra_body: None,
        qa: Default::default(),
        mcp: Default::default(),
        hooks: Vec::new(),
        computer: Default::default(),
        review: Default::default(),
        phi: Default::default(),
        cache: Default::default(),
        plan_mode: false,
        debug: Default::default(),
        matched_profile: None,
        matched_profile_applied: Vec::new(),
        workloads: Default::default(),
        workload_overrides: Vec::new(),
        sources: Default::default(),
    }
}

#[tokio::main]
async fn main() -> Result<()> {
    println!("=== Selfware Run Task Example ===\n");

    let workspace = IsolatedTaskWorkspace::enter()?;
    let config = build_example_config(&workspace);

    println!("Configuration:");
    println!("  Endpoint: {}", config.endpoint);
    println!("  Model: {}", config.model);
    println!("  Mode: {:?}", config.execution_mode);
    println!("  Isolated workspace: {}", workspace.path().display());
    println!("  Max iterations: {}", config.agent.max_iterations);
    println!();

    // Create the agent with our isolated configuration
    let mut agent = Agent::new(config).await?;

    // Define the task (executed inside the isolated TempDir)
    let task = r#"
        Create a simple Rust module that implements a basic calculator.
        The module should:
        1. Create a file called 'calculator.rs' in the current directory
        2. Implement add, subtract, multiply, and divide functions
        3. Include proper error handling for division by zero
        4. Add documentation comments for each function

        After creating the file, verify it compiles correctly.
    "#;

    println!("Running task:\n{}\n", task.trim());
    println!("--- Agent Output ---\n");

    let start = std::time::Instant::now();
    let task_result = agent.run_task(task).await;
    let duration = start.elapsed();

    // Restore caller CWD and drop the isolated TempDir cleanly (never deleting files
    // in the caller's original working directory).
    drop(workspace);

    task_result?;

    println!("\n--- Task Complete ---");
    println!("Duration: {:.2}s", duration.as_secs_f64());

    Ok(())
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn isolated_workspace_never_deletes_caller_calculator_rs() {
        let caller_dir = tempfile::tempdir().expect("caller tempdir");
        let caller_canonical = caller_dir
            .path()
            .canonicalize()
            .unwrap_or_else(|_| caller_dir.path().to_path_buf());
        let preexisting_calc = caller_canonical.join("calculator.rs");
        std::fs::write(
            &preexisting_calc,
            "// user's precious work\npub fn keep() {}\n",
        )
        .expect("write preexisting calculator.rs");

        let prior_process_cwd = std::env::current_dir().expect("process cwd");
        std::env::set_current_dir(&caller_canonical).expect("enter caller dir");

        let isolated_path = {
            let ws = IsolatedTaskWorkspace::enter().expect("enter isolated workspace");
            let ws_path = ws.path().to_path_buf();
            assert_ne!(ws_path, caller_canonical);

            let cfg = build_example_config(&ws);
            assert_eq!(
                cfg.safety.allowed_paths,
                vec![format!("{}/**", ws_path.display())]
            );

            // Simulate the agent writing `calculator.rs` inside the isolated workspace.
            std::fs::write(ws_path.join("calculator.rs"), "pub fn generated() {}\n")
                .expect("write generated calculator.rs");
            ws_path
        };

        // Restored back to caller CWD; isolated workspace removed; user's calculator.rs intact.
        let restored_cwd = std::env::current_dir()
            .expect("restored cwd")
            .canonicalize()
            .unwrap();
        std::env::set_current_dir(&prior_process_cwd).expect("restore test runner cwd");

        assert_eq!(restored_cwd, caller_canonical);
        assert!(!isolated_path.exists());
        assert_eq!(
            std::fs::read_to_string(&preexisting_calc).expect("user calculator.rs must survive"),
            "// user's precious work\npub fn keep() {}\n"
        );
    }
}
