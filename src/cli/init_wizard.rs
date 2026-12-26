//! Interactive setup wizard and template-based config generation.

use anyhow::{Context, Result};

use crate::ui::style::Glyphs;

/// Print helper that respects the global `--quiet` flag.
macro_rules! wizard_print {
    () => {
        if !crate::output::is_quiet() {
            print!("\n");
        }
    };
    ($($arg:tt)*) => {
        if !crate::output::is_quiet() {
            print!($($arg)*);
            print!("\n");
        }
    };
}

#[allow(dead_code)]
pub(crate) fn run_init_wizard(template: Option<String>, scaffold: bool) -> Result<()> {
    let _ = run_init_wizard_or_guide(template, scaffold)?;
    Ok(())
}

/// Run the synchronous `init` wizard; returns `Ok(true)` if the user selected
/// `[0]` to hand off into the async pure-Rust small-model interactive guide.
pub(crate) fn run_init_wizard_or_guide(template: Option<String>, scaffold: bool) -> Result<bool> {
    run_init_wizard_or_guide_for_path(template, scaffold, None)
}

pub(crate) fn run_init_wizard_or_guide_for_path(
    template: Option<String>,
    scaffold: bool,
    explicit_config_path: Option<&std::path::Path>,
) -> Result<bool> {
    use std::io::{self, BufRead, IsTerminal, Write};
    use std::path::PathBuf;

    // If a template is provided, skip the interactive wizard
    if let Some(ref tmpl) = template {
        write_template_config_for_path(tmpl, explicit_config_path)?;
        return Ok(false);
    }

    // The wizard reads every answer from stdin; without a terminal each
    // read_line hits EOF and silently selects the default, persisting an
    // all-defaults localhost config (shadowing any working global config)
    // that the user never asked for. Refuse instead — mirrors the headless
    // fail-fast guards on the chat/run entry paths.
    ensure_interactive_stdin(std::io::stdin().is_terminal())?;

    let mut overwrite_confirmed = false;
    if scaffold {
        let config_path = explicit_config_path
            .map(std::path::Path::to_path_buf)
            .unwrap_or_else(|| {
                std::env::current_dir()
                    .unwrap_or_else(|_| PathBuf::from("."))
                    .join("selfware.toml")
            });
        if !confirm_overwrite_if_exists(&config_path)? {
            return Ok(false);
        }
        overwrite_confirmed = true;
        run_scaffold_interview()?;
    }

    wizard_print!();
    wizard_print!(
        "{} Welcome to Selfware! Let's set up your workspace.",
        Glyphs::seedling()
    );
    wizard_print!();

    // Detect project type
    let project_type = if std::path::Path::new("Cargo.toml").exists() {
        "Rust (Cargo.toml)"
    } else if std::path::Path::new("package.json").exists() {
        "Node.js (package.json)"
    } else if std::path::Path::new("pyproject.toml").exists()
        || std::path::Path::new("setup.py").exists()
    {
        "Python (pyproject.toml)"
    } else if std::path::Path::new("go.mod").exists() {
        "Go (go.mod)"
    } else {
        "Unknown"
    };
    wizard_print!("  Detecting project type... Found: {}", project_type);
    wizard_print!();

    // Step 1: Endpoint
    wizard_print!("Step 1/4: API Endpoint & Small Models");
    wizard_print!("  Where should Selfware connect?");
    wizard_print!(
        "  [0] Guided Small-Model Setup & Interactive Tour (pure-Rust local GGUF engine — default)"
    );
    wizard_print!("  [1] Local Server (http://127.0.0.1:1234/v1) - LM Studio, Ollama, vLLM (requires live server)");
    wizard_print!("  [2] OpenAI-compatible API (https://api.openai.com/v1)");
    wizard_print!("  [3] Custom endpoint");
    print!("  > ");
    io::stdout().flush()?;
    let mut choice = String::new();
    io::stdin().lock().read_line(&mut choice)?;
    let trimmed_choice = choice.trim();
    let custom_url = if trimmed_choice == "3" {
        const MAX_ENDPOINT_ATTEMPTS: usize = 3;
        let mut validated = None;
        for attempt in 1..=MAX_ENDPOINT_ATTEMPTS {
            print!("  Enter endpoint URL: ");
            io::stdout().flush()?;
            let mut url = String::new();
            let read = io::stdin().lock().read_line(&mut url)?;
            if read == 0 {
                return Err(crate::errors::SelfwareError::Config(
                    "Unexpected EOF while reading custom endpoint URL in `selfware init`."
                        .to_string(),
                )
                .into());
            }
            match validate_wizard_endpoint(&url) {
                Ok(clean) => {
                    validated = Some(clean);
                    break;
                }
                Err(e) => {
                    if attempt == MAX_ENDPOINT_ATTEMPTS {
                        return Err(e);
                    }
                    wizard_print!("  {} {e}", Glyphs::frost());
                }
            }
        }
        validated
    } else {
        None
    };
    let port_1234_live = if trimmed_choice == "1" {
        probe_endpoint_tcp(
            "http://127.0.0.1:1234/v1",
            std::time::Duration::from_millis(800),
        )
    } else {
        false
    };
    let endpoint = match resolve_wizard_endpoint_choice(
        trimmed_choice,
        custom_url.as_deref(),
        port_1234_live,
    )? {
        WizardEndpointResolution::LaunchGuide => {
            if trimmed_choice == "1" {
                wizard_print!(
                        "  {} No live server detected on http://127.0.0.1:1234/v1 — launching pure-Rust Guided Small-Model Setup instead of writing a dead endpoint.",
                        Glyphs::sprout()
                    );
            }
            return Ok(true);
        }
        WizardEndpointResolution::Endpoint(url) => url,
    };
    wizard_print!();

    // Step 2: Model
    wizard_print!("Step 2/4: Model");
    let default_model = if endpoint.contains("openai") {
        "gpt-4"
    } else {
        "qwen3-coder"
    };
    print!("  Which model should Selfware use? [{}]: ", default_model);
    io::stdout().flush()?;
    let mut model = String::new();
    io::stdin().lock().read_line(&mut model)?;
    let model = if model.trim().is_empty() {
        default_model.to_string()
    } else {
        model.trim().to_string()
    };
    wizard_print!();

    // Step 2.5: API key (optional) — stored in the OS keyring, never the config.
    wizard_print!("Step: API Key (optional)");
    wizard_print!("  If your endpoint needs an API key (e.g. OpenRouter), paste it now.");
    wizard_print!("  It is stored in your OS keyring — NOT written to the config file.");
    wizard_print!("  Leave blank to skip (you can set SELFWARE_API_KEY later).");
    print!("  > ");
    io::stdout().flush()?;
    let mut api_key = String::new();
    io::stdin().lock().read_line(&mut api_key)?;
    let api_key = api_key.trim();
    if !api_key.is_empty() {
        match crate::config::save_api_key_to_keyring(&endpoint, api_key) {
            Ok(()) => wizard_print!("  {} API key saved to your OS keyring.", Glyphs::bloom()),
            Err(e) => wizard_print!(
                "  {} Could not save to keyring ({}). Set SELFWARE_API_KEY=<key> in your environment instead.",
                Glyphs::frost(),
                e
            ),
        }
    }
    wizard_print!();

    // Step 3: Allowed paths (scoped to project directories — never home-wide `~/**`)
    wizard_print!("Step 3/4: Allowed Paths");
    wizard_print!("  Which project directories can Selfware access?");
    wizard_print!("  [1] Current directory only (.) [default]");
    wizard_print!("  [2] Custom project paths (comma-separated)");
    print!("  > ");
    io::stdout().flush()?;
    let mut path_choice = String::new();
    io::stdin().lock().read_line(&mut path_choice)?;
    let cwd = std::env::current_dir().unwrap_or_else(|_| PathBuf::from("."));
    let custom_paths = if path_choice.trim() == "2" {
        print!("  Enter project paths (comma-separated): ");
        io::stdout().flush()?;
        let mut paths = String::new();
        io::stdin().lock().read_line(&mut paths)?;
        Some(paths)
    } else {
        None
    };
    let allowed_paths =
        resolve_wizard_allowed_paths(path_choice.trim(), custom_paths.as_deref(), &cwd)?;
    wizard_print!();

    // Step 4: Execution mode
    wizard_print!("Step 4/4: Execution Mode");
    wizard_print!("  How should Selfware handle file changes?");
    wizard_print!("  [1] Normal - Ask before every edit (safest)");
    wizard_print!("  [2] AutoEdit - Auto-approve file edits, confirm commands");
    wizard_print!("  [3] YOLO - Auto-approve everything (use with caution!)");
    print!("  > ");
    io::stdout().flush()?;
    let mut mode_choice = String::new();
    io::stdin().lock().read_line(&mut mode_choice)?;
    let mode = match mode_choice.trim() {
        "2" => "autoedit",
        "3" => "yolo",
        _ => "normal",
    };
    wizard_print!();

    // Write config
    write_config_file_with_confirm(
        &endpoint,
        &model,
        mode,
        &allowed_paths,
        overwrite_confirmed,
        explicit_config_path,
    )?;
    Ok(false)
}

/// Resolution of Step 1 in `selfware init`: either hand off to the pure-Rust
/// `selfware guide` engine or use a verified/explicit remote endpoint URL.
#[derive(Debug, Clone, PartialEq, Eq)]
pub(crate) enum WizardEndpointResolution {
    LaunchGuide,
    Endpoint(String),
}

pub(crate) fn validate_wizard_endpoint(raw_endpoint: &str) -> Result<String> {
    let trimmed = raw_endpoint.trim();
    if trimmed.is_empty() {
        return Err(crate::errors::SelfwareError::Config(
            "Custom endpoint URL must not be empty.".to_string(),
        )
        .into());
    }
    if trimmed.chars().any(char::is_control) {
        return Err(crate::errors::SelfwareError::Config(
            "Endpoint URL must not contain control characters.".to_string(),
        )
        .into());
    }
    if !trimmed.starts_with("http://") && !trimmed.starts_with("https://") {
        return Err(crate::errors::SelfwareError::Config(format!(
            "Endpoint URL must start with `http://` or `https://`, got `{}`.",
            crate::config::redact_endpoint(trimmed)
        ))
        .into());
    }
    let after_scheme = trimmed
        .strip_prefix("https://")
        .or_else(|| trimmed.strip_prefix("http://"))
        .unwrap_or("");
    if after_scheme.is_empty() || after_scheme.starts_with('/') {
        return Err(crate::errors::SelfwareError::Config(format!(
            "Endpoint URL has no host: `{}`.",
            crate::config::redact_endpoint(trimmed)
        ))
        .into());
    }
    let authority = after_scheme.split(['/', '?', '#']).next().unwrap_or("");
    let parsed = url::Url::parse(trimmed).map_err(|_| {
        anyhow::Error::new(crate::errors::SelfwareError::Config(format!(
            "Endpoint URL is malformed or has no host: `{}`.",
            crate::config::redact_endpoint(trimmed)
        )))
    })?;
    if !matches!(parsed.scheme(), "http" | "https")
        || parsed.host_str().is_none_or(|h| h.trim().is_empty())
    {
        return Err(crate::errors::SelfwareError::Config(format!(
            "Endpoint URL has no host: `{}`.",
            crate::config::redact_endpoint(trimmed)
        ))
        .into());
    }
    if crate::config::endpoint_has_userinfo(trimmed)
        || !parsed.username().is_empty()
        || parsed.password().is_some()
        || authority.contains('@')
    {
        return Err(crate::errors::SelfwareError::Config(format!(
            "Refusing endpoint `{}`: embedded URL credentials (`user:pass@host`) are not allowed. \
             Put credentials in `SELFWARE_API_KEY` or the OS keyring (`selfware config set-key`) instead of URL userinfo.",
            crate::config::redact_endpoint(trimmed)
        ))
        .into());
    }
    Ok(trimmed.to_string())
}

pub(crate) fn resolve_wizard_endpoint_choice(
    choice: &str,
    custom_url: Option<&str>,
    port_1234_live: bool,
) -> Result<WizardEndpointResolution> {
    match choice.trim().to_ascii_lowercase().as_str() {
        "" | "0" | "g" | "guide" => Ok(WizardEndpointResolution::LaunchGuide),
        "1" => {
            if port_1234_live {
                Ok(WizardEndpointResolution::Endpoint(
                    "http://127.0.0.1:1234/v1".to_string(),
                ))
            } else {
                Ok(WizardEndpointResolution::LaunchGuide)
            }
        }
        "2" => Ok(WizardEndpointResolution::Endpoint(
            "https://api.openai.com/v1".to_string(),
        )),
        "3" => {
            let url = validate_wizard_endpoint(custom_url.unwrap_or(""))?;
            Ok(WizardEndpointResolution::Endpoint(url))
        }
        _ => Ok(WizardEndpointResolution::LaunchGuide),
    }
}

pub(crate) fn default_local_template_endpoint_and_model(port_1234_live: bool) -> (String, String) {
    if port_1234_live {
        (
            "http://127.0.0.1:1234/v1".to_string(),
            "qwen3-coder".to_string(),
        )
    } else {
        (
            format!("http://127.0.0.1:{}/v1", crate::boot::model::SERVER_PORT),
            crate::boot::model::SHIPPED_BOOT_MODEL_ID.to_string(),
        )
    }
}

pub(crate) fn resolve_wizard_allowed_paths(
    choice: &str,
    custom_csv: Option<&str>,
    cwd: &std::path::Path,
) -> Result<String> {
    match choice.trim() {
        "2" => {
            let raw_csv = custom_csv.unwrap_or("").trim();
            let mut entries = Vec::new();
            let home_glob = dirs::home_dir().map(|h| dir_allow_entry(&h));
            for part in raw_csv.split(',').map(str::trim).filter(|p| !p.is_empty()) {
                if matches!(part, "~" | "~/" | "~/**" | "/" | "/**" | "*" | "**")
                    || part.starts_with("$HOME")
                    || part.starts_with("${HOME}")
                {
                    anyhow::bail!(
                        "Refusing blanket home-wide or root allowlist path `{part}` — specify concrete project directories."
                    );
                }
                let formatted = custom_allow_entry(part);
                if let Some(reason) =
                    crate::safety::functiongemma_guardrail::is_disallowed_allowlist_target(
                        &formatted,
                    )
                {
                    anyhow::bail!(
                        "Refusing disallowed allowlist path `{part}` ({reason}) — specify concrete project directories."
                    );
                }
                if home_glob.as_deref() == Some(formatted.as_str()) {
                    anyhow::bail!(
                        "Refusing home-wide allowlist path `{part}` — specify concrete project directories."
                    );
                }
                entries.push(formatted);
            }
            if entries.is_empty() {
                Ok(allowed_paths_toml([dir_allow_entry(cwd)]))
            } else {
                Ok(allowed_paths_toml(entries))
            }
        }
        _ => Ok(allowed_paths_toml([dir_allow_entry(cwd)])),
    }
}

/// Refuse to run the interactive wizard without a terminal on stdin: every
/// `read_line` would hit EOF and silently select the default answer,
/// persisting an all-defaults localhost config the user never asked for.
fn ensure_interactive_stdin(is_terminal: bool) -> Result<()> {
    if !is_terminal {
        anyhow::bail!(
            "`selfware init` is an interactive wizard and needs a terminal on stdin. \
             For a non-interactive setup use `selfware init --template <rust|python|node|minimal>`, \
             or re-run in a terminal."
        );
    }
    Ok(())
}

/// Quote `s` as a TOML basic-string literal. Backslashes, double quotes, and
/// control characters are escaped, so Windows paths (`C:\Users\...`) don't
/// produce invalid TOML escape sequences (`\U`, `\s`) in the generated config.
pub(crate) fn toml_quote(s: &str) -> String {
    use std::fmt::Write as _;
    let mut out = String::with_capacity(s.len() + 2);
    out.push('"');
    for c in s.chars() {
        match c {
            '\\' => out.push_str("\\\\"),
            '"' => out.push_str("\\\""),
            c if (c as u32) < 0x20 || c as u32 == 0x7f => {
                let _ = write!(out, "\\u{:04X}", c as u32);
            }
            c => out.push(c),
        }
    }
    out.push('"');
    out
}

/// Allow-list entry for a concrete directory: `<dir>/**`. The path validator
/// matches allow-list entries as exact globs, so a bare directory would match
/// only the directory itself and DENY every file inside it — the descendant
/// glob is what actually grants the project the user picked.
fn dir_allow_entry(dir: &std::path::Path) -> String {
    format!("{}/**", dir.display())
}

/// User-supplied custom path → allow-list entry. Entries that already carry
/// glob metacharacters are left alone; plain directories get the descendant
/// glob (`/**`) appended, for the same reason as [`dir_allow_entry`].
fn custom_allow_entry(raw: &str) -> String {
    let trimmed = raw.trim();
    if trimmed.contains(['*', '?', '[']) {
        return trimmed.to_string();
    }
    // Strip trailing separators so we don't emit `foo//**`, but never turn a
    // Windows drive root (`C:\`) into a relative-looking `C:/**`.
    let base = trimmed.trim_end_matches(['/', '\\']);
    if base.len() == 2 && base.ends_with(':') {
        format!("{}**", trimmed)
    } else {
        format!("{}/**", base)
    }
}

/// Render allow-list entries as a TOML array literal with each entry quoted
/// via [`toml_quote`].
fn allowed_paths_toml<I, S>(entries: I) -> String
where
    I: IntoIterator<Item = S>,
    S: AsRef<str>,
{
    let quoted: Vec<String> = entries
        .into_iter()
        .map(|e| toml_quote(e.as_ref()))
        .collect();
    format!("[{}]", quoted.join(", "))
}

fn scaffold_from_interview_context(
    ctx: &crate::interview::InterviewContext,
    cwd: &std::path::Path,
) -> Result<Vec<String>> {
    let files = crate::templates::scaffold_from_context(ctx, cwd).with_context(|| {
        format!(
            "Failed to scaffold project from interview in '{}'",
            cwd.display()
        )
    })?;
    wizard_print!("  {} Scaffolded {} files:", Glyphs::bloom(), files.len());
    for f in &files {
        wizard_print!("    {}", f);
    }
    Ok(files)
}

/// Ask structured questions about the project to build, then scaffold it into
/// the current directory via the interview-driven template engine.
fn run_scaffold_interview() -> Result<()> {
    use std::io::IsTerminal;

    ensure_interactive_stdin(std::io::stdin().is_terminal())?;
    let cwd = std::env::current_dir().unwrap_or_else(|_| std::path::PathBuf::from("."));
    let ctx = crate::interview::run_interview("Scaffold a new project", &cwd)?;
    let _ = scaffold_from_interview_context(&ctx, &cwd)?;
    Ok(())
}

fn write_template_config_for_path(
    template: &str,
    explicit_config_path: Option<&std::path::Path>,
) -> Result<()> {
    let cwd = std::env::current_dir().unwrap_or_else(|_| std::path::PathBuf::from("."));
    let stdin = std::io::stdin();
    let mut lock = stdin.lock();
    write_template_config_in_dir_with_config_path(template, &cwd, explicit_config_path, &mut lock)
}

#[cfg(test)]
fn write_template_config_in_dir(
    template: &str,
    cwd: &std::path::Path,
    reader: &mut dyn std::io::BufRead,
) -> Result<()> {
    write_template_config_in_dir_with_config_path(template, cwd, None, reader)
}

pub(crate) fn write_template_config_in_dir_with_config_path(
    template: &str,
    cwd: &std::path::Path,
    explicit_config_path: Option<&std::path::Path>,
    reader: &mut dyn std::io::BufRead,
) -> Result<()> {
    // Validate template name first before prompting or touching the filesystem
    match template {
        "rust" | "python" | "node" | "nodejs" | "typescript" | "minimal" => {}
        other => {
            anyhow::bail!(
                "Unknown template '{}'. Available templates: rust, python, node, nodejs, typescript, minimal",
                other
            );
        }
    }

    // Confirm overwrite of existing selfware.toml BEFORE scaffolding any template files
    let config_path = explicit_config_path
        .map(std::path::Path::to_path_buf)
        .unwrap_or_else(|| cwd.join("selfware.toml"));
    if !confirm_overwrite_with_reader(&config_path, reader)? {
        return Ok(());
    }

    // Scaffold project files for known language templates
    match template {
        "rust" | "python" | "node" | "nodejs" | "typescript" => {
            wizard_print!("  {} Using '{}' template...", Glyphs::gear(), template);

            let lang_key = match template {
                "node" | "nodejs" | "typescript" => "nodejs",
                other => other,
            };

            let project_name = cwd
                .file_name()
                .and_then(|n| n.to_str())
                .unwrap_or("my-project")
                .to_string();

            let engine = crate::templates::TemplateEngine::new();
            let opts = crate::templates::ScaffoldOptions {
                description: format!("A {} project scaffolded by Selfware", template),
                framework: None,
                with_ci: true,
                with_tests: true,
                qa_profile: "standard".into(),
            };

            let files = engine
                .scaffold_project(lang_key, &project_name, cwd, &opts)
                .with_context(|| {
                    format!(
                        "Failed to scaffold '{}' template in '{}'",
                        template,
                        cwd.display()
                    )
                })?;
            wizard_print!("  {} Scaffolded {} files:", Glyphs::bloom(), files.len());
            for f in &files {
                wizard_print!("    {}", f);
            }
        }
        "minimal" => {
            wizard_print!("  {} Using 'minimal' template...", Glyphs::gear());
        }
        _ => unreachable!("template validated above"),
    }

    let port_1234_live = probe_endpoint_tcp(
        "http://127.0.0.1:1234/v1",
        std::time::Duration::from_millis(500),
    );
    let (endpoint, model) = default_local_template_endpoint_and_model(port_1234_live);
    let (mode, allowed_paths) = match template {
        "rust" | "python" | "node" | "nodejs" | "typescript" => {
            ("normal", allowed_paths_toml([dir_allow_entry(cwd)]))
        }
        _ => ("normal", "[\"./**\"]".to_string()),
    };

    write_config_file_in_dir_with_config_path(
        cwd,
        explicit_config_path,
        &endpoint,
        &model,
        mode,
        &allowed_paths,
        true,
        reader,
    )
}

/// Build the generated `selfware.toml` body. Execution mode is deliberately
/// NOT written as a live key — it's `#[serde(skip)]` (runtime-only, so a repo
/// config can't silently enable auto-approval), so emitting it would be a dead
/// key that misleads the user. A comment documents how to select it per run.
fn build_config_content(endpoint: &str, model: &str, allowed_paths: &str) -> String {
    let redacted_endpoint = crate::config::redact_endpoint(endpoint);
    format!(
        r#"# Selfware Configuration
# Generated by `selfware init`

endpoint = {}
model = {}

# Token limits. `context_length` MUST match your server's real context window
# (vLLM --max-model-len, LM Studio's context slider, Ollama num_ctx); raise it
# when your model serves more. `max_tokens` is the per-response output budget
# and must fit inside context_length with room to spare for conversation.
# Leaving these unset is NOT safe for models selfware doesn't recognize: the
# context window falls back to a conservative 32k while max_tokens defaults
# to 64k, which doesn't fit.
context_length = 32768
max_tokens = 8192

# Execution mode is chosen per RUN, not stored here — a config file (this one
# lives in the repo) must never be able to silently enable auto-approval.
# Start Selfware in your chosen mode with a flag or env var:
#   Normal (ask first): selfware
#   AutoEdit:           selfware -m auto-edit   (or SELFWARE_MODE=auto-edit)
#   YOLO (auto all):    selfware -y             (or SELFWARE_MODE=yolo)

[safety]
allowed_paths = {}

[agent]
# token_budget defaults to 60% of context_length — set explicitly to override
# token_budget = 19660
"#,
        toml_quote(&redacted_endpoint),
        toml_quote(model),
        allowed_paths
    )
}

/// Probe whether something is listening on the endpoint's host:port.
/// TCP-connect only — no HTTP, no async — so it is safe to call from the
/// sync wizard. A `false` result means "nothing answered in time", i.e. the
/// endpoint is almost certainly dead; it does not prove the URL path is
/// right, only that a server is (not) there.
fn probe_endpoint_tcp(endpoint: &str, timeout: std::time::Duration) -> bool {
    use std::net::{TcpStream, ToSocketAddrs};

    let Ok(url) = url::Url::parse(endpoint) else {
        return false;
    };
    let Some(host) = url.host_str() else {
        return false;
    };
    let resolver_host = crate::tools::net_policy::host_for_socket_resolution(host);
    let Some(port) = url.port_or_known_default() else {
        return false;
    };
    let Ok(mut addrs) = (resolver_host, port).to_socket_addrs() else {
        return false;
    };
    addrs.any(|addr| TcpStream::connect_timeout(&addr, timeout).is_ok())
}

fn confirm_overwrite_with_reader(
    config_path: &std::path::Path,
    reader: &mut dyn std::io::BufRead,
) -> Result<bool> {
    if std::fs::symlink_metadata(config_path).is_ok_and(|m| m.file_type().is_symlink()) {
        anyhow::bail!(
            "Refusing to overwrite configuration through symlink {}",
            config_path.display()
        );
    }
    if !config_path.exists() {
        return Ok(true);
    }
    use std::io::Write;

    wizard_print!(
        "  {} Configuration already exists at {}",
        Glyphs::frost(),
        config_path.display()
    );
    print!("  Overwrite? [y/N]: ");
    std::io::stdout().flush()?;
    let mut answer = String::new();
    reader.read_line(&mut answer)?;
    if !answer.trim().eq_ignore_ascii_case("y") {
        wizard_print!("  Aborted. Existing configuration preserved.");
        return Ok(false);
    }
    Ok(true)
}

fn confirm_overwrite_if_exists(config_path: &std::path::Path) -> Result<bool> {
    if std::fs::symlink_metadata(config_path).is_ok_and(|m| m.file_type().is_symlink()) {
        anyhow::bail!(
            "Refusing to overwrite configuration through symlink {}",
            config_path.display()
        );
    }
    if !config_path.exists() {
        return Ok(true);
    }
    let stdin = std::io::stdin();
    let mut lock = stdin.lock();
    confirm_overwrite_with_reader(config_path, &mut lock)
}

fn write_config_file_with_confirm(
    endpoint: &str,
    model: &str,
    mode: &str,
    allowed_paths: &str,
    overwrite_confirmed: bool,
    explicit_config_path: Option<&std::path::Path>,
) -> Result<()> {
    let cwd = std::env::current_dir().unwrap_or_else(|_| std::path::PathBuf::from("."));
    let stdin = std::io::stdin();
    let mut lock = stdin.lock();
    write_config_file_in_dir_with_config_path(
        &cwd,
        explicit_config_path,
        endpoint,
        model,
        mode,
        allowed_paths,
        overwrite_confirmed,
        &mut lock,
    )
}

#[cfg(test)]
fn write_config_file_in_dir(
    cwd: &std::path::Path,
    endpoint: &str,
    model: &str,
    mode: &str,
    allowed_paths: &str,
    overwrite_confirmed: bool,
    reader: &mut dyn std::io::BufRead,
) -> Result<()> {
    write_config_file_in_dir_with_config_path(
        cwd,
        None,
        endpoint,
        model,
        mode,
        allowed_paths,
        overwrite_confirmed,
        reader,
    )
}

#[allow(clippy::too_many_arguments)]
pub(crate) fn write_config_file_in_dir_with_config_path(
    cwd: &std::path::Path,
    explicit_config_path: Option<&std::path::Path>,
    endpoint: &str,
    model: &str,
    mode: &str,
    allowed_paths: &str,
    overwrite_confirmed: bool,
    reader: &mut dyn std::io::BufRead,
) -> Result<()> {
    // Validate the endpoint BEFORE prompting for overwrite or building/writing
    // `selfware.toml`: embedded URL userinfo (`user:pass@host`) would otherwise
    // be redacted to `REDACTED@host` and rejected by the next `Config::load`.
    let validated_endpoint = validate_wizard_endpoint(endpoint)?;

    // Write the workspace config to the explicit `--config` path when provided,
    // or `./selfware.toml` so the loader finds it before global config.
    let config_path = explicit_config_path
        .map(std::path::Path::to_path_buf)
        .unwrap_or_else(|| cwd.join("selfware.toml"));

    if std::fs::symlink_metadata(&config_path).is_ok_and(|m| m.file_type().is_symlink()) {
        anyhow::bail!(
            "Refusing to write configuration through symlink {}",
            config_path.display()
        );
    }

    // Check if config already exists
    if !overwrite_confirmed && !confirm_overwrite_with_reader(&config_path, reader)? {
        return Ok(());
    }

    let content = build_config_content(&validated_endpoint, model, allowed_paths);

    // Never write a config selfware itself would reject: parse and validate the
    // exact TOML body via `Config::validate_generated_toml` (which applies model
    // profiles, token_budget derivations, context-fit, and `Config::validate`),
    // plus `Config::load`'s URL userinfo rejection, returning a typed
    // `SelfwareError::Config` instead of persisting garbage.
    let parsed_cfg: crate::config::Config = toml::from_str(&content).map_err(|e| {
        crate::errors::SelfwareError::Config(format!(
            "generated config does not match the Config schema: {e}"
        ))
    })?;
    validate_wizard_endpoint(&parsed_cfg.endpoint)?;
    for (profile_name, profile) in &parsed_cfg.models {
        validate_wizard_endpoint(&profile.endpoint).map_err(|e| {
            crate::errors::SelfwareError::Config(format!("models.{profile_name}.endpoint: {e:#}"))
        })?;
    }
    crate::config::Config::validate_generated_toml(&content)
        .map_err(|e| crate::errors::SelfwareError::Config(format!("{e:#}")))?;

    // Probe the endpoint before declaring success — a config pointing at a
    // dead endpoint is the most common first-run failure. TCP-connect only
    // (no HTTP, no async runtime), so this is safe in the sync wizard.
    let endpoint_reachable =
        probe_endpoint_tcp(&validated_endpoint, std::time::Duration::from_secs(2));

    // Atomically write and register trust for the config we just built. It was
    // created by the user in this directory via an explicit `init` — if trust
    // registration fails, `write_validated_config_atomically_with_trust` rolls
    // back `config_path` (and `.prev.bak`) and fails closed instead of leaving
    // an untrusted config whose `[safety]` settings would be stripped silently.
    crate::boot::wizard::write_validated_config_atomically_with_trust(
        &config_path,
        &content,
        false,
        true,
    )?;
    wizard_print!(
        "  {} Configuration saved to {}",
        Glyphs::bloom(),
        config_path.display()
    );
    wizard_print!(
        "  {} Trusted this config — its [safety] settings take effect on the next run.",
        Glyphs::bloom()
    );

    // The new project-local file shadows any global config in this directory —
    // name that explicitly so a working global setup doesn't look "lost".
    if let Some(home_config) = dirs::home_dir().map(|h| h.join(".config/selfware/config.toml")) {
        if home_config.is_file() {
            wizard_print!(
                "  {} Note: {} takes precedence over your global config ({}) in this directory.",
                Glyphs::frost(),
                config_path.display(),
                home_config.display()
            );
        }
    }

    let redacted_endpoint = crate::config::redact_endpoint(endpoint);
    if endpoint_reachable {
        wizard_print!(
            "  {} Endpoint {} is reachable.",
            Glyphs::bloom(),
            redacted_endpoint
        );
    } else {
        wizard_print!();
        wizard_print!(
            "  {} WARNING: could not reach {} — the config was written UNVERIFIED.",
            Glyphs::frost(),
            redacted_endpoint
        );
        wizard_print!(
            "     Start your LLM server (or fix the endpoint), then verify with `selfware llm-doctor`."
        );
    }
    wizard_print!();
    // Echo the run command for the mode the user picked — the mode isn't
    // persisted (see the config comment), so tell them exactly how to get it.
    match mode {
        "yolo" => wizard_print!(
            "  {} You chose YOLO — start it with `selfware -y` (mode isn't saved in config, for safety).",
            Glyphs::sprout()
        ),
        "autoedit" | "auto-edit" | "auto_edit" => wizard_print!(
            "  {} You chose AutoEdit — start it with `selfware -m auto-edit`.",
            Glyphs::sprout()
        ),
        _ => wizard_print!(
            "  {} Run `selfware` to start your workshop!",
            Glyphs::sprout()
        ),
    }

    Ok(())
}

#[cfg(test)]
#[path = "../../tests/unit/cli/init_wizard/init_wizard_test.rs"]
mod tests;

#[cfg(test)]
mod ml02_tests {
    use super::*;

    #[test]
    fn default_endpoint_choice_and_dead_1234_route_to_pure_rust_guide() {
        assert_eq!(
            resolve_wizard_endpoint_choice("", None, false).unwrap(),
            WizardEndpointResolution::LaunchGuide
        );
        assert_eq!(
            resolve_wizard_endpoint_choice("0", None, false).unwrap(),
            WizardEndpointResolution::LaunchGuide
        );
        assert_eq!(
            resolve_wizard_endpoint_choice("1", None, false).unwrap(),
            WizardEndpointResolution::LaunchGuide,
            "unverified :1234 must hand off to pure-Rust guide instead of writing dead :1234"
        );
        assert_eq!(
            resolve_wizard_endpoint_choice("1", None, true).unwrap(),
            WizardEndpointResolution::Endpoint("http://127.0.0.1:1234/v1".to_string())
        );

        let (tmpl_ep, tmpl_model) = default_local_template_endpoint_and_model(false);
        assert_ne!(tmpl_ep, "http://127.0.0.1:1234/v1");
        assert_eq!(
            tmpl_ep,
            format!("http://127.0.0.1:{}/v1", crate::boot::model::SERVER_PORT)
        );
        assert_eq!(tmpl_model, crate::boot::model::SHIPPED_BOOT_MODEL_ID);
    }

    #[test]
    fn allowed_paths_never_default_to_home_and_reject_home_wildcards() {
        let tmp = tempfile::tempdir().unwrap();
        let default_paths = resolve_wizard_allowed_paths("", None, tmp.path()).unwrap();
        assert!(default_paths.contains(&format!("{}/**", tmp.path().display())));
        assert!(!default_paths.contains("~/**"));

        for forbidden in ["~", "~/**", "/", "/**", "**"] {
            assert!(
                resolve_wizard_allowed_paths("2", Some(forbidden), tmp.path()).is_err(),
                "must reject forbidden allowlist target `{forbidden}`"
            );
        }
        if let Some(home) = dirs::home_dir() {
            let home_str = home.to_string_lossy().into_owned();
            assert!(
                resolve_wizard_allowed_paths("2", Some(&home_str), tmp.path()).is_err(),
                "must reject home-wide allowlist target"
            );
        }
        let sub = tmp.path().join("packages/app");
        let custom_ok =
            resolve_wizard_allowed_paths("2", Some(&sub.to_string_lossy()), tmp.path()).unwrap();
        assert!(custom_ok.contains(&format!("{}/**", sub.display())));
    }

    #[test]
    fn template_and_interview_scaffolding_failures_propagate_before_writing_selfware_toml() {
        // 1. `init --template <lang>` when target project files already conflict:
        //    must return Err and NOT write `selfware.toml`.
        for (template, conflicting_file) in [
            ("rust", "Cargo.toml"),
            ("python", "pyproject.toml"),
            ("node", "package.json"),
        ] {
            let root = tempfile::tempdir().unwrap();
            let proj = root.path().join(format!("sample_{template}"));
            std::fs::create_dir_all(&proj).unwrap();
            std::fs::write(proj.join(conflicting_file), "# pre-existing user file\n").unwrap();

            let mut input = std::io::Cursor::new(Vec::<u8>::new());
            let err = write_template_config_in_dir(template, &proj, &mut input)
                .expect_err("scaffolding conflict must propagate Err");
            assert_ne!(crate::errors::get_exit_code(&err), 0);
            assert!(
                format!("{err:#}").contains(&format!("Failed to scaffold '{template}' template")),
                "unexpected error chain: {err:#}"
            );
            assert!(
                !proj.join("selfware.toml").exists(),
                "failed `{template}` template scaffold must not write selfware.toml"
            );
            assert_eq!(
                std::fs::read_to_string(proj.join(conflicting_file)).unwrap(),
                "# pre-existing user file\n"
            );
        }

        // 2. Even if an existing `selfware.toml` is present and the operator confirmed overwrite (`y`),
        //    a subsequent template scaffolding failure must abort BEFORE overwriting `selfware.toml`.
        let root = tempfile::tempdir().unwrap();
        let proj = root.path().join("preserve_existing_cfg");
        std::fs::create_dir_all(&proj).unwrap();
        let existing_cfg = "# original config\nmodel = \"preserve-me\"\n";
        std::fs::write(proj.join("selfware.toml"), existing_cfg).unwrap();
        std::fs::write(proj.join("Cargo.toml"), "[package]\nname = \"existing\"\n").unwrap();

        let mut yes_input = std::io::Cursor::new(b"y\n");
        let err = write_template_config_in_dir("rust", &proj, &mut yes_input)
            .expect_err("scaffolding failure after overwrite confirm must still return Err");
        assert_ne!(crate::errors::get_exit_code(&err), 0);
        assert_eq!(
            std::fs::read_to_string(proj.join("selfware.toml")).unwrap(),
            existing_cfg,
            "existing selfware.toml must remain untouched when template scaffolding fails"
        );

        // 3. Sibling interview-driven `--scaffold` path also propagates scaffolding failures.
        let ctx = crate::interview::InterviewContext {
            language: Some("rust".to_string()),
            framework: None,
            project_type: None,
            testing_preference: None,
            output_dir: None,
            scope: None,
            extra_notes: Vec::new(),
            task: "Build CLI".to_string(),
        };
        let interview_err = scaffold_from_interview_context(&ctx, &proj)
            .expect_err("interview scaffolding conflict must propagate Err");
        assert!(format!("{interview_err:#}").contains("Failed to scaffold project from interview"));
    }

    #[test]
    fn userinfo_and_invalid_endpoints_rejected_before_writing_selfware_toml() {
        for bad_endpoint in [
            "https://user:secret@example.com/v1",
            "http://user@127.0.0.1:8000/v1",
            "http://:secret@127.0.0.1:8000/v1",
            "http://@127.0.0.1:8000/v1",
            "http://REDACTED@127.0.0.1:8000/v1",
            "ftp://example.com/v1",
            "not-a-url",
            "https://",
        ] {
            let choice_err = resolve_wizard_endpoint_choice("3", Some(bad_endpoint), false)
                .expect_err(&format!("choice 3 must reject `{bad_endpoint}`"));
            assert_eq!(
                crate::errors::get_exit_code(&choice_err),
                crate::errors::EXIT_CONFIG_ERROR,
                "expected EXIT_CONFIG_ERROR (2) for `{bad_endpoint}`, got: {choice_err:#}"
            );
            assert!(
                !format!("{choice_err:#}").contains("secret"),
                "error output must never leak userinfo secret for `{bad_endpoint}`: {choice_err:#}"
            );
            if bad_endpoint.contains('@') {
                let msg = format!("{choice_err:#}");
                assert!(
                    msg.contains("SELFWARE_API_KEY") && msg.contains("keyring"),
                    "userinfo rejection must guide user to SELFWARE_API_KEY / keyring: {msg}"
                );
            }

            let dir = tempfile::tempdir().unwrap();
            let mut input = std::io::Cursor::new(Vec::<u8>::new());
            let write_err = write_config_file_in_dir(
                dir.path(),
                bad_endpoint,
                "qwen3-coder",
                "normal",
                "[\"./**\"]",
                true,
                &mut input,
            )
            .expect_err(&format!(
                "write_config_file_in_dir must refuse `{bad_endpoint}`"
            ));
            assert_eq!(
                crate::errors::get_exit_code(&write_err),
                crate::errors::EXIT_CONFIG_ERROR,
                "expected EXIT_CONFIG_ERROR (2) for `{bad_endpoint}`, got: {write_err:#}"
            );
            assert!(
                !dir.path().join("selfware.toml").exists(),
                "`selfware.toml` must NOT be written when endpoint `{bad_endpoint}` is rejected"
            );
        }

        // Valid template write (`minimal` / `rust`) succeeds, writes valid `selfware.toml`,
        // registers trust in isolated HOME, and rolls back if trust registration fails.
        let ok_dir = tempfile::tempdir().unwrap();
        let home_guard = crate::test_support::EnvGuard::capture(&["HOME", "USERPROFILE"]);
        let isolated_home = ok_dir.path().join("isolated_home");
        std::fs::create_dir_all(&isolated_home).unwrap();
        home_guard.set("HOME", &isolated_home);
        home_guard.set("USERPROFILE", &isolated_home);
        let mut ok_input = std::io::Cursor::new(Vec::<u8>::new());
        write_template_config_in_dir("minimal", ok_dir.path(), &mut ok_input)
            .expect("valid minimal template config must succeed");
        let saved_path = ok_dir.path().join("selfware.toml");
        let saved = std::fs::read_to_string(&saved_path).unwrap();
        crate::config::Config::validate_generated_toml(&saved).unwrap();
        assert!(crate::config::trust::is_config_trusted(&saved_path));

        let broken_home = ok_dir.path().join("broken_home");
        std::fs::create_dir_all(broken_home.join(".selfware").join("trusted_repos")).unwrap();
        home_guard.set("HOME", &broken_home);
        home_guard.set("USERPROFILE", &broken_home);
        let fail_proj = ok_dir.path().join("rollback_proj");
        std::fs::create_dir_all(&fail_proj).unwrap();
        let mut fail_input = std::io::Cursor::new(Vec::<u8>::new());
        write_template_config_in_dir("minimal", &fail_proj, &mut fail_input)
            .expect_err("init template must fail closed when trust registration fails");
        assert!(
            !fail_proj.join("selfware.toml").exists(),
            "failed trust registration must roll back selfware.toml in init_wizard"
        );
    }

    #[test]
    fn w40_4_init_template_writes_and_trusts_explicit_nonexistent_config_path() {
        let dir = tempfile::tempdir().unwrap();
        let home_guard = crate::test_support::EnvGuard::capture(&["HOME", "USERPROFILE"]);
        let isolated_home = dir.path().join("home");
        std::fs::create_dir_all(&isolated_home).unwrap();
        home_guard.set("HOME", &isolated_home);
        home_guard.set("USERPROFILE", &isolated_home);

        let workspace = dir.path().join("workspace");
        std::fs::create_dir_all(&workspace).unwrap();
        let custom_cfg = dir.path().join("custom_configs").join("my_selfware.toml");
        assert!(!custom_cfg.exists());

        let mut input = std::io::Cursor::new(Vec::<u8>::new());
        write_template_config_in_dir_with_config_path(
            "minimal",
            &workspace,
            Some(&custom_cfg),
            &mut input,
        )
        .expect("init --template minimal --config <new-path> must create and trust file");

        assert!(
            custom_cfg.is_file(),
            "explicit --config target must be created"
        );
        assert!(
            !workspace.join("selfware.toml").exists(),
            "explicit --config must not also pollute cwd/selfware.toml"
        );
        let body = std::fs::read_to_string(&custom_cfg).unwrap();
        crate::config::Config::validate_generated_toml(&body).unwrap();
        assert!(
            crate::config::trust::is_config_trusted(&custom_cfg),
            "newly created explicit --config file must be registered in workspace trust"
        );
    }
}
