use anyhow::Result;
use colored::*;
use regex::Regex;
use sha2::{Digest, Sha256};

use super::*;

/// Stable snapshot of the workspace used by one context operation. The
/// workspace-root handle can be changed when an agent enters or leaves a
/// worktree, so resolve every path against the root that was active when the
/// operation began.
struct ContextWorkspace {
    path: std::path::PathBuf,
    explicit: bool,
}

impl ContextWorkspace {
    fn capture() -> Self {
        let root = crate::tools::workspace_root::current();
        Self {
            path: root.path(),
            explicit: root.is_explicit(),
        }
    }

    /// Preserve legacy relative labels when the root follows the process
    /// cwd, but pin relative paths to an explicit base/worktree before any
    /// async or blocking I/O can lose the task-local root.
    fn anchor(&self, path: &std::path::Path) -> std::path::PathBuf {
        if path.is_absolute() || !self.explicit {
            path.to_path_buf()
        } else {
            self.path.join(path)
        }
    }

    fn walk_root(&self) -> std::path::PathBuf {
        if self.explicit {
            self.path.clone()
        } else {
            std::path::PathBuf::from(".")
        }
    }
}

/// Prune directories that are never project source before a repository-wide
/// walk descends into them. In particular, private coding-agent state may
/// contain transcripts, caches, credentials, and nested worktree clones.
fn retain_public_context_entry(entry: &walkdir::DirEntry) -> bool {
    crate::evolve::graph::retain_repository_entry(entry)
}

fn context_path_label(path: &std::path::Path) -> String {
    crate::safety::source_context::quote_untrusted_label(&path.to_string_lossy())
}

pub(super) fn context_file_header(path: &std::path::Path) -> String {
    format!(
        "\n// ═══════════════════════════════════════════\n// FILE: {}\n// ═══════════════════════════════════════════\n",
        context_path_label(path)
    )
}

fn context_file_message_name(path: &std::path::Path) -> String {
    let digest = Sha256::digest(path.to_string_lossy().as_bytes());
    let short_hash = hex::encode(&digest[..16]);
    format!("selfware_ctx_{short_hash}")
}

fn context_file_message(path: &std::path::Path, content: String) -> Message {
    let mut message = Message::user(content);
    message.name = Some(context_file_message_name(path));
    message
}

pub(super) fn is_context_file_message(message: &Message, path: &std::path::Path) -> bool {
    let expected_name = context_file_message_name(path);
    message.role == "user"
        && (message.name.as_deref() == Some(expected_name.as_str())
            // Compatibility for context messages created before they carried
            // an internal identity. A successful refresh migrates them.
            || (message.name.is_none()
                && message.content.text().starts_with(&context_file_header(path))))
}

fn context_file_message_indices(messages: &[Message], path: &std::path::Path) -> Vec<usize> {
    messages
        .iter()
        .enumerate()
        .filter_map(|(index, message)| is_context_file_message(message, path).then_some(index))
        .collect()
}

fn context_file_message_indices_for_paths(
    messages: &[Message],
    paths: &[&std::path::Path],
) -> Vec<usize> {
    messages
        .iter()
        .enumerate()
        .filter_map(|(index, message)| {
            paths
                .iter()
                .any(|path| is_context_file_message(message, path))
                .then_some(index)
        })
        .collect()
}

#[derive(Debug, Default)]
pub(crate) struct CollectedContextPaths {
    pub paths: Vec<std::path::PathBuf>,
    pub walk_errors: usize,
    pub spawn_failed: bool,
}

#[derive(Debug, Default)]
struct DirectoryWalkResult {
    entries: Vec<std::path::PathBuf>,
    cap_omitted_files: usize,
    depth_omitted_files: usize,
    walk_errors: usize,
    count_capped: bool,
    spawn_failed: bool,
}

async fn collect_context_paths(
    walk_root: std::path::PathBuf,
    extensions: Vec<String>,
) -> CollectedContextPaths {
    match crate::tools::workspace_root::spawn_blocking(move || {
        let mut out = Vec::new();
        let mut walk_errors = 0usize;
        for entry_res in walkdir::WalkDir::new(walk_root)
            .follow_links(false)
            .into_iter()
            .filter_entry(retain_public_context_entry)
        {
            let entry = match entry_res {
                Ok(entry) => entry,
                Err(_) => {
                    walk_errors += 1;
                    continue;
                }
            };
            if !entry.file_type().is_file() {
                continue;
            }
            let path = entry.path().to_path_buf();
            let extension = path
                .extension()
                .and_then(|value| value.to_str())
                .unwrap_or("");
            if extensions.iter().any(|expected| expected == extension) {
                out.push(path);
            }
        }
        CollectedContextPaths {
            paths: out,
            walk_errors,
            spawn_failed: false,
        }
    })
    .await
    {
        Ok(collected) => collected,
        Err(error) => {
            tracing::warn!(%error, "Context walk blocking task failed to join");
            CollectedContextPaths {
                paths: Vec::new(),
                walk_errors: 0,
                spawn_failed: true,
            }
        }
    }
}

/// Walked context bytes stay on the descriptor checked for `nlink == 1`.
/// A later `read_to_string` of the pathname can follow a swapped hard link.
async fn read_walked_context_file(path: &std::path::Path) -> Option<String> {
    let path = path.to_path_buf();
    crate::tools::workspace_root::spawn_blocking(move || {
        if crate::safety::source_context::path_contains_private_discovery_state(&path) {
            return None;
        }
        crate::evolve::graph::read_broad_discovery_utf8(&path).ok()
    })
    .await
    .ok()
    .flatten()
}

fn replace_context_file_messages(
    messages: &mut Vec<Message>,
    existing_indices: &[usize],
    replacement: Message,
) {
    if let Some((&first, duplicates)) = existing_indices.split_first() {
        messages[first] = replacement;
        for &index in duplicates.iter().rev() {
            messages.remove(index);
        }
    } else {
        messages.push(replacement);
    }
}

fn messages_at_indices_tokens(messages: &[Message], indices: &[usize]) -> usize {
    indices
        .iter()
        .map(|&index| {
            crate::token_count::estimate_messages_tokens(std::slice::from_ref(&messages[index]))
        })
        .sum()
}

impl Agent {
    fn migrate_context_file_path(&mut self, previous: &str, resolved: &std::path::Path) {
        let resolved = resolved.to_string_lossy().into_owned();
        if previous == resolved {
            return;
        }

        for tracked in &mut self.file_tracker.context_files {
            if tracked == previous {
                *tracked = resolved.clone();
            }
        }

        // A checkpoint may contain both the old relative spelling and the
        // resolved spelling. Keep one tracker entry after migrating it.
        let mut kept_resolved = false;
        self.file_tracker.context_files.retain(|tracked| {
            if tracked != &resolved {
                return true;
            }
            if kept_resolved {
                false
            } else {
                kept_resolved = true;
                true
            }
        });
    }

    /// Remove every generated context message and tracker entry for one
    /// canonical file identity. This keeps a successful delete from leaving
    /// old source text in the model conversation.
    pub(super) fn remove_context_file(&mut self, path: &str) {
        let key = self.file_tracker.key(path);
        let tracked_paths = self
            .file_tracker
            .context_files
            .iter()
            .filter(|tracked| self.file_tracker.key(tracked) == key)
            .map(std::path::PathBuf::from)
            .collect::<Vec<_>>();
        self.messages.retain(|message| {
            !tracked_paths
                .iter()
                .any(|tracked| is_context_file_message(message, tracked))
        });
        self.file_tracker.remove_deleted(path);
    }

    fn remove_resolved_context_file(&mut self, tracked: &str, resolved: &std::path::Path) {
        let tracked_key = self.file_tracker.key(tracked);
        let resolved_string = resolved.to_string_lossy();
        let resolved_key = self.file_tracker.key(resolved_string.as_ref());
        let mut identities = self
            .file_tracker
            .context_files
            .iter()
            .filter(|candidate| {
                let key = self.file_tracker.key(candidate);
                key == tracked_key || key == resolved_key
            })
            .map(std::path::PathBuf::from)
            .collect::<Vec<_>>();
        identities.push(std::path::PathBuf::from(tracked));
        identities.push(resolved.to_path_buf());
        self.messages.retain(|message| {
            !identities
                .iter()
                .any(|identity| is_context_file_message(message, identity))
        });
        self.file_tracker.remove_deleted(tracked);
        if resolved_string.as_ref() != tracked {
            self.file_tracker.remove_deleted(resolved_string.as_ref());
        }
    }
}

impl Agent {
    /// Refresh any stale files that are in context
    /// Returns the number of files refreshed
    pub(super) async fn refresh_stale_context_files(&mut self) -> usize {
        if self.file_tracker.stale_files.is_empty() {
            return 0;
        }

        // Find which stale files are in our context
        let stale_in_context: Vec<String> = self
            .file_tracker
            .context_files
            .iter()
            .filter(|f| self.file_tracker.is_stale(f))
            .cloned()
            .collect();

        if stale_in_context.is_empty() {
            self.file_tracker.stale_files.clear();
            return 0;
        }

        let workspace = ContextWorkspace::capture();
        let mut refreshed = 0;
        let mut refreshed_paths = Vec::new();
        let budget = self.max_context_tokens;
        let mut current = crate::token_count::estimate_messages_tokens(&self.messages);
        for path_str in &stale_in_context {
            let tracked_path = std::path::Path::new(path_str);
            let path = workspace.anchor(tracked_path);
            if let Err(error) = self.validate_context_path(&path) {
                warn!("Skipping unsafe context file {path_str}: {error}");
                continue;
            }
            match crate::tools::file::read_to_string_capped_async(
                &path,
                crate::tools::file::MAX_SOURCE_READ_SIZE,
            )
            .await
            {
                Ok(content) => {
                    let raw = format!("{}{}", context_file_header(&path), content);
                    let new_content = self.sanitize_context_data(&path, &raw);
                    let new_message = context_file_message(&path, new_content);

                    // Find and replace the existing message for this file.
                    let existing_indices = context_file_message_indices_for_paths(
                        &self.messages,
                        &[tracked_path, &path],
                    );
                    if !existing_indices.is_empty() {
                        let old = messages_at_indices_tokens(&self.messages, &existing_indices);
                        let replacement = crate::token_count::estimate_messages_tokens(
                            std::slice::from_ref(&new_message),
                        );
                        let projected = current.saturating_sub(old).saturating_add(replacement);
                        if budget > 0 && projected > budget && projected > current {
                            warn!(
                                path = %path.display(),
                                projected,
                                budget,
                                "Skipping stale context refresh that would exceed measured budget"
                            );
                            continue;
                        }
                        current = projected;
                        replace_context_file_messages(
                            &mut self.messages,
                            &existing_indices,
                            new_message,
                        );
                        self.migrate_context_file_path(path_str, &path);
                        refreshed += 1;
                        refreshed_paths
                            .push((path_str.clone(), path.to_string_lossy().into_owned()));
                    }
                }
                Err(error)
                    if error
                        .downcast_ref::<std::io::Error>()
                        .is_some_and(|io_err| io_err.kind() == std::io::ErrorKind::NotFound) =>
                {
                    self.remove_resolved_context_file(path_str, &path);
                    current = crate::token_count::estimate_messages_tokens(&self.messages);
                }
                Err(error) => {
                    warn!(path = %path.display(), %error, "Could not refresh context file")
                }
            }
        }

        // Clear the stale set for refreshed files
        for (tracked, resolved) in &refreshed_paths {
            self.file_tracker.clear_stale(tracked);
            self.file_tracker.clear_stale(resolved);
        }

        refreshed
    }

    /// Clear all context (messages and memory)
    pub(super) fn clear_context(&mut self) {
        self.messages.retain(|m| m.role == "system");
        // Same bug class as /clear: retaining by role keeps the system
        // messages but leaves the previous task's focus overlay on
        // messages[0] plus current_task_context / last_assistant_response
        // / failure-mode counters, which would leak the old task into the
        // next answer. Reset that per-task state explicitly.
        if let Some(first) = self.messages.iter_mut().find(|m| m.role == "system") {
            let clean = super::task_runner::strip_focus_overlay(first.content.text());
            first.content = crate::api::types::MessageContent::from_text(clean);
        }
        self.current_task_context.clear();
        self.last_assistant_response.clear();
        self.reset_failure_mode_counters();
        self.memory.clear();
        self.file_tracker.context_files.clear();
        self.file_tracker.stale_files.clear();
        self.clear_task_state_memory();
    }

    /// Load files matching pattern into context
    pub(super) async fn load_files_to_context(&mut self, pattern: &str) -> Result<usize> {
        let (loaded, _summary) = self.load_files_to_context_with_summary(pattern).await?;
        Ok(loaded)
    }

    pub(super) async fn load_files_to_context_with_summary(
        &mut self,
        pattern: &str,
    ) -> Result<(usize, String)> {
        let mut loaded = 0;
        let mut loaded_tokens = 0usize;
        let extensions: Vec<&str> = if pattern == "." || pattern == "*" {
            vec!["rs", "toml", "md", "ts", "tsx", "js", "jsx", "py", "go"]
        } else {
            pattern
                .split(',')
                .map(|s| s.trim().trim_start_matches('.'))
                .collect()
        };

        println!();
        println!(
            "{} Loading files with extensions: {}",
            "📂".bright_cyan(),
            extensions.join(", ").bright_yellow()
        );
        println!();

        // Capture the active root before spawning: Tokio task-locals do not
        // automatically cross a blocking-task boundary.
        let workspace = ContextWorkspace::capture();
        let extensions_owned = extensions.iter().map(|value| value.to_string()).collect();
        let collected = collect_context_paths(workspace.walk_root(), extensions_owned).await;

        // Count the payload that is already in the conversation, then admit
        // each file using the shared tokenizer.  File-size fractions are not
        // a safe projection for code and previously let /ctx load exceed the
        // configured model window.
        let budget = self.max_context_tokens;
        let mut current_tokens = crate::token_count::estimate_messages_tokens(&self.messages);
        let mut skipped_for_budget = 0usize;
        let mut skipped_for_limit = 0usize;

        for path in collected.paths {
            let path_str = path.display().to_string();
            let already_tracked = self.file_tracker.context_files.contains(&path_str);
            if !already_tracked
                && self.file_tracker.context_files.len() >= MAX_TRACKED_CONTEXT_FILES
            {
                skipped_for_limit += 1;
                tracing::warn!(
                    path = %path.display(),
                    limit = MAX_TRACKED_CONTEXT_FILES,
                    "/ctx load skipped file because the tracked-file limit was reached"
                );
                continue;
            }
            if let Err(error) = self.validate_context_path(&path) {
                warn!("Skipping unsafe context file {}: {error}", path.display());
                continue;
            }
            if let Some(content) = read_walked_context_file(&path).await {
                let raw = format!("{}{}", context_file_header(&path), content);
                let full_content = self.sanitize_context_data(&path, &raw);
                let message = context_file_message(&path, full_content);
                let file_tokens =
                    crate::token_count::estimate_messages_tokens(std::slice::from_ref(&message));
                let existing_indices = context_file_message_indices(&self.messages, &path);
                let old_tokens = messages_at_indices_tokens(&self.messages, &existing_indices);
                let projected = current_tokens
                    .saturating_sub(old_tokens)
                    .saturating_add(file_tokens);
                if budget > 0 && projected > budget && projected > current_tokens {
                    skipped_for_budget += 1;
                    tracing::warn!(
                        path = %path.display(),
                        file_tokens,
                        projected,
                        budget,
                        "/ctx load skipped file that would exceed the measured context budget"
                    );
                    continue;
                }
                current_tokens = projected;
                loaded_tokens = loaded_tokens.saturating_add(file_tokens);

                // Add to context files tracking (bounded to prevent memory exhaustion)
                if !already_tracked {
                    self.file_tracker.context_files.push(path_str.clone());
                }

                // Install one tracked message for this path, migrating and
                // deduplicating messages created by older /ctx loads.
                replace_context_file_messages(&mut self.messages, &existing_indices, message);

                let k_tokens = file_tokens as f64 / 1000.0;
                println!(
                    "  {} {} ({:.1}k tokens)",
                    "✓".bright_green(),
                    path_str.bright_white(),
                    k_tokens
                );
                loaded += 1;
            }
        }

        let window = self.memory.context_window();
        let summary_line = format_ctx_load_summary(
            loaded,
            loaded_tokens,
            current_tokens,
            window,
            skipped_for_budget,
            skipped_for_limit,
            collected.walk_errors,
            collected.spawn_failed,
        );
        println!();
        println!("  {} {}", "📊".bright_cyan(), summary_line);
        println!();
        Ok((loaded, summary_line))
    }

    /// Reload previously loaded context files
    pub(super) async fn reload_context(&mut self) -> Result<usize> {
        let files = self.file_tracker.context_files.clone();
        if files.is_empty() {
            println!(
                "{} No files previously loaded. Use '/ctx load <pattern>' first.",
                "⚠️".bright_yellow()
            );
            return Ok(0);
        }

        let workspace = ContextWorkspace::capture();
        let mut loaded = 0;
        let budget = self.max_context_tokens;
        let mut current = crate::token_count::estimate_messages_tokens(&self.messages);
        let mut refreshed_paths = Vec::new();
        for path_str in &files {
            let tracked_path = std::path::Path::new(path_str);
            let path = workspace.anchor(tracked_path);
            if let Err(error) = self.validate_context_path(&path) {
                warn!("Skipping unsafe context file {path_str}: {error}");
                continue;
            }
            match crate::tools::file::read_to_string_capped_async(
                &path,
                crate::tools::file::MAX_SOURCE_READ_SIZE,
            )
            .await
            {
                Ok(content) => {
                    let raw = format!("{}{}", context_file_header(&path), content);
                    let full_content = self.sanitize_context_data(&path, &raw);
                    let new_message = context_file_message(&path, full_content);
                    let file_tokens = crate::token_count::estimate_messages_tokens(
                        std::slice::from_ref(&new_message),
                    );
                    let existing_indices = context_file_message_indices_for_paths(
                        &self.messages,
                        &[tracked_path, &path],
                    );
                    let old_tokens = messages_at_indices_tokens(&self.messages, &existing_indices);
                    let projected = current
                        .saturating_sub(old_tokens)
                        .saturating_add(file_tokens);
                    if budget > 0 && projected > budget && projected > current {
                        warn!(
                            path = %path.display(),
                            projected,
                            budget,
                            "Skipping context reload that would exceed measured budget"
                        );
                        continue;
                    }
                    current = projected;
                    replace_context_file_messages(
                        &mut self.messages,
                        &existing_indices,
                        new_message,
                    );
                    self.migrate_context_file_path(path_str, &path);
                    refreshed_paths.push((path_str.clone(), path.to_string_lossy().into_owned()));
                    println!(
                        "  {} {}",
                        "✓".bright_green(),
                        path.display().to_string().bright_white()
                    );
                    loaded += 1;
                }
                Err(error)
                    if error
                        .downcast_ref::<std::io::Error>()
                        .is_some_and(|io_err| io_err.kind() == std::io::ErrorKind::NotFound) =>
                {
                    self.remove_resolved_context_file(path_str, &path);
                    current = crate::token_count::estimate_messages_tokens(&self.messages);
                }
                Err(error) => {
                    warn!(path = %path.display(), %error, "Could not reload context file")
                }
            }
        }

        // Failed, unsafe, or over-budget reads remain stale so a later reload
        // can retry them without claiming that their old content was refreshed.
        for (tracked, resolved) in &refreshed_paths {
            self.file_tracker.clear_stale(tracked);
            self.file_tracker.clear_stale(resolved);
        }

        Ok(loaded)
    }

    /// Copy all source files to clipboard
    pub(super) async fn copy_sources_to_clipboard(&self) -> Result<usize> {
        let output = self.source_context_for_copy().await;
        let size = output.len();

        crate::util::copy_to_clipboard(&output).await?;

        Ok(size)
    }

    /// Build the exact payload used by `/ctx copy`. Kept separate from the
    /// clipboard side effect so root selection and source filtering can be
    /// regression-tested without depending on a desktop clipboard service.
    pub(super) async fn source_context_for_copy(&self) -> String {
        let workspace = ContextWorkspace::capture();
        let extensions = vec!["rs".to_string(), "toml".to_string()];
        let collected = collect_context_paths(workspace.walk_root(), extensions).await;
        let mut output = String::new();

        for path in collected.paths {
            if let Err(error) = self.validate_context_path(&path) {
                warn!("Skipping unsafe context file {}: {error}", path.display());
                continue;
            }
            if let Some(content) = read_walked_context_file(&path).await {
                let raw = format!("{}{}\n", context_file_header(&path), content);
                output.push_str(&self.sanitize_context_data(&path, &raw));
            }
        }

        if collected.spawn_failed {
            output.push_str("\n// [partial source copy: directory listing task failed]\n");
        } else if collected.walk_errors > 0 {
            output.push_str(&format!(
                "\n// [partial source copy: {} walk error(s) omitted unreadable entries]\n",
                collected.walk_errors
            ));
        }

        output
    }

    /// Expand @file references in input (e.g., "@src/main.rs" becomes file content)
    /// Also supports @directory/ to include a directory tree (max depth 3)
    /// Returns the expanded input and the list of files that were included
    pub(super) async fn expand_file_references(&self, input: &str) -> (String, Vec<String>) {
        use std::sync::LazyLock;

        static FILE_REF_RE: LazyLock<Regex> = LazyLock::new(|| {
            // Allow backslash, colon, and tilde so Windows paths like C:\Users\...\file.txt are matched
            Regex::new(r"@([a-zA-Z0-9_./\\\:\~\-]+(?:\.[a-zA-Z0-9]+)?/?)")
                .expect("Invalid file reference regex")
        });

        let mut expanded = input.to_string();
        let mut included_files = Vec::new();
        let workspace = ContextWorkspace::capture();
        let used_tokens = self
            .estimate_messages_tokens()
            .saturating_add(crate::token_count::estimate_content_tokens(input))
            .saturating_add(256);
        let mut remaining_tokens = self.max_context_tokens.saturating_sub(used_tokens);
        let default_confinement =
            self.config.safety.allowed_paths == crate::config::default_allowed_paths();

        for caps in FILE_REF_RE.captures_iter(input) {
            if remaining_tokens == 0 {
                break;
            }
            let Some(full_match) = caps.get(0).map(|m| m.as_str()) else {
                continue;
            };
            let Some(file_path) = caps.get(1).map(|m| m.as_str()) else {
                continue;
            };
            let path = workspace.anchor(std::path::Path::new(file_path));

            if default_confinement {
                if let Ok(sym_meta) = std::fs::symlink_metadata(&path) {
                    if sym_meta.file_type().is_symlink() {
                        let Ok(canon_target) = std::fs::canonicalize(&path) else {
                            continue;
                        };
                        let canon_root = workspace
                            .path
                            .canonicalize()
                            .unwrap_or_else(|_| workspace.path.clone());
                        if !canon_target.starts_with(&canon_root) {
                            continue;
                        }
                    }
                }
            }

            // Directory references are reads too.  Validate the root before
            // metadata or traversal so @/etc/ cannot bypass the same policy
            // enforced for an individual @file.
            if self.validate_context_path(&path).is_err() {
                continue;
            }

            let is_dir = tokio::fs::metadata(&path)
                .await
                .map(|m| m.is_dir())
                .unwrap_or(false);
            if is_dir {
                // Directory reference: include a bounded tree listing (max depth 3,
                // max 1,000 files), counting any omitted deeper or overflow files and
                // walk/join errors so the block never claims to be the complete tree.
                let walk_path = path.clone();
                let walk = match crate::tools::workspace_root::spawn_blocking(move || {
                    let mut entries = Vec::new();
                    let mut cap_omitted_files = 0usize;
                    let mut depth_omitted_files = 0usize;
                    let mut walk_errors = 0usize;
                    let mut visited = 0usize;
                    let mut count_capped = false;
                    for entry_res in walkdir::WalkDir::new(walk_path)
                        .follow_links(false)
                        .into_iter()
                        .filter_entry(retain_public_context_entry)
                    {
                        visited += 1;
                        if visited > 20_000 {
                            count_capped = true;
                            break;
                        }
                        let entry = match entry_res {
                            Ok(entry) => entry,
                            Err(_) => {
                                walk_errors += 1;
                                continue;
                            }
                        };
                        if !entry.file_type().is_file() {
                            continue;
                        }
                        if entry.depth() > 3 {
                            depth_omitted_files += 1;
                            continue;
                        }
                        if entries.len() >= 1_000 {
                            cap_omitted_files += 1;
                            continue;
                        }
                        entries.push(entry.path().to_path_buf());
                    }
                    DirectoryWalkResult {
                        entries,
                        cap_omitted_files,
                        depth_omitted_files,
                        walk_errors,
                        count_capped,
                        spawn_failed: false,
                    }
                })
                .await
                {
                    Ok(res) => res,
                    Err(error) => {
                        tracing::warn!(
                            %error,
                            path = %path.display(),
                            "Directory listing blocking task failed to join"
                        );
                        DirectoryWalkResult {
                            spawn_failed: true,
                            ..DirectoryWalkResult::default()
                        }
                    }
                };
                let mut dir_content =
                    format!("Directory tree for {}:\n", context_path_label(&path));
                let mut file_count = 0usize;
                for entry_path in walk.entries {
                    if self.validate_context_path(&entry_path).is_err() {
                        continue;
                    }
                    dir_content.push_str("  ");
                    dir_content.push_str(&context_path_label(&entry_path));
                    dir_content.push('\n');
                    file_count += 1;
                }
                let dir_content = crate::cli::escape_attached_file_body(
                    &self.sanitize_context_data(&path, &dir_content),
                );
                let Some((next_expanded, charged_tokens, (shown_lines, tok_truncated))) =
                    fit_replacement_within_expanded_budget(
                        &expanded,
                        full_match,
                        remaining_tokens,
                        |budget| {
                            fit_directory_listing_with_errors_to_tokens(
                                &dir_content,
                                walk.cap_omitted_files,
                                walk.depth_omitted_files,
                                walk.count_capped,
                                walk.walk_errors,
                                walk.spawn_failed,
                                budget,
                            )
                            .map(|(blk, tok, sl, trunc)| (blk, tok, (sl, trunc)))
                        },
                    )
                else {
                    continue;
                };
                let total_omitted = walk
                    .cap_omitted_files
                    .saturating_add(walk.depth_omitted_files);
                let shown_files = if tok_truncated {
                    shown_lines.saturating_sub(1).min(file_count)
                } else {
                    file_count
                };
                let omitted_for_label =
                    total_omitted.saturating_add(file_count.saturating_sub(shown_files));
                remaining_tokens = remaining_tokens.saturating_sub(charged_tokens);
                expanded = next_expanded;
                let label_entry = format_directory_reference_label(
                    file_path,
                    file_count,
                    shown_files,
                    omitted_for_label,
                    total_omitted,
                    walk.count_capped,
                    tok_truncated,
                    walk.walk_errors,
                    walk.spawn_failed,
                );
                included_files.push(label_entry);
            } else {
                let Ok(content) = crate::tools::file::read_to_string_capped_async(
                    &path,
                    crate::tools::file::MAX_SOURCE_READ_SIZE,
                )
                .await
                else {
                    continue;
                };
                let byte_len = content.len();
                let sanitized = self.sanitize_context_data(&path, content.trim());
                let escaped = crate::cli::escape_attached_file_body(&sanitized);
                let safe_attr_path = path
                    .to_string_lossy()
                    .replace('&', "&amp;")
                    .replace('"', "&quot;")
                    .replace('<', "&lt;")
                    .replace('>', "&gt;")
                    .replace(['\r', '\n'], " ");
                let path_label = context_path_label(&path);
                let size_label = Self::format_file_size(byte_len);
                let Some((next_expanded, charged_tokens, ())) =
                    fit_replacement_within_expanded_budget(
                        &expanded,
                        full_match,
                        remaining_tokens,
                        |budget| {
                            fit_attached_file_block_to_tokens(
                                &path_label,
                                &size_label,
                                &safe_attr_path,
                                &escaped,
                                budget,
                            )
                            .map(|(blk, tok)| (blk, tok, ()))
                        },
                    )
                else {
                    continue;
                };
                remaining_tokens = remaining_tokens.saturating_sub(charged_tokens);
                expanded = next_expanded;
                included_files.push(file_path.to_string());
            }
        }

        (expanded, included_files)
    }

    /// Format file size for display
    pub(super) fn format_file_size(bytes: usize) -> String {
        if bytes >= 1024 * 1024 {
            format!("{:.1}MB", bytes as f64 / (1024.0 * 1024.0))
        } else if bytes >= 1024 {
            format!("{:.1}KB", bytes as f64 / 1024.0)
        } else {
            format!("{}B", bytes)
        }
    }

    /// Compress context to reduce token usage
    pub(super) async fn compress_context(&mut self) -> Result<usize> {
        let before = self.compressor.estimate_tokens(&self.messages);

        if !self.compressor.should_compress(&self.messages) {
            if !crate::output::should_suppress_output() {
                println!(
                    "{} Context is within limits, no compression needed",
                    "ℹ️".bright_cyan()
                );
            }
            return Ok(0);
        }

        if !crate::output::should_suppress_output() {
            println!("{} Compressing context...", "🗜️".bright_cyan());
        }

        let before_messages = self.messages.len();
        let (compressed, _usage) = self
            .compressor
            .compress_with_task(&self.client, &self.messages, self.current_task_text())
            .await?;
        self.messages = compressed;
        self.ensure_task_anchor_present();
        // Account the summarizer LLM call against the budget.
        // Delta-add (never total = input + output): after a resume, `total`
        // carries the restored prior-run budget whose input/output split was
        // not persisted.
        self.sync_api_usage();

        let after = self.compressor.estimate_tokens(&self.messages);
        self.log_context_compression_event(super::session_log::ContextCompressionLogDetails {
            strategy: "summary",
            success: after < before,
            before_messages,
            after_messages: self.messages.len(),
            before_tokens: before,
            after_tokens: after,
            threshold: self.compressor.compression_threshold(),
            error: None,
        });
        let saved = before.saturating_sub(after);
        let pct = if before > 0 {
            saved as f64 / before as f64 * 100.0
        } else {
            0.0
        };

        if !crate::output::should_suppress_output() {
            println!(
                "{} Compressed: {} → {} tokens ({:.1}% reduction)",
                "✓".bright_green(),
                before.to_string().bright_yellow(),
                after.to_string().bright_green(),
                pct
            );
        }

        Ok(saved)
    }
}

/// Re-fit a candidate `@file` or `@directory/` block whenever inserting it into
/// `expanded` flips surrounding prose or unexpanded `@path` tails into
/// `is_code_shaped == true` (incurring the `1.10x` code-calibration margin on
/// non-replaced text) or crosses BPE subword boundaries (`AGENTS.md` Rule 4).
fn fit_replacement_within_expanded_budget<T, F>(
    expanded: &str,
    full_match: &str,
    remaining_tokens: usize,
    mut fit_fn: F,
) -> Option<(String, usize, T)>
where
    F: FnMut(usize) -> Option<(String, usize, T)>,
{
    use crate::token_count::estimate_content_tokens;

    if remaining_tokens == 0 {
        return None;
    }
    let (before_match, after_match) = expanded.split_once(full_match)?;
    let without_match = format!("{before_match}{after_match}");
    let non_match_tokens = estimate_content_tokens(&without_match);
    let before_tokens = if before_match.is_empty() {
        0
    } else {
        estimate_content_tokens(before_match)
    };
    let after_tokens = if after_match.is_empty() {
        0
    } else {
        estimate_content_tokens(after_match)
    };
    let allowed_expanded = non_match_tokens.saturating_add(remaining_tokens);
    let allowed_with_before = before_tokens.saturating_add(remaining_tokens);
    let allowed_with_after = after_tokens.saturating_add(remaining_tokens);

    let mut budget = remaining_tokens;
    while budget > 0 {
        let (block, block_tokens, meta) = fit_fn(budget)?;
        let candidate_expanded = format!("{before_match}{block}{after_match}");
        let expanded_tokens = estimate_content_tokens(&candidate_expanded);
        let with_before_tokens = if before_match.is_empty() {
            block_tokens
        } else {
            estimate_content_tokens(&format!("{before_match}{block}"))
        };
        let with_after_tokens = if after_match.is_empty() {
            block_tokens
        } else {
            estimate_content_tokens(&format!("{block}{after_match}"))
        };

        let over_full = expanded_tokens.saturating_sub(allowed_expanded);
        let over_before = with_before_tokens.saturating_sub(allowed_with_before);
        let over_after = with_after_tokens.saturating_sub(allowed_with_after);
        let overshoot = over_full.max(over_before).max(over_after);
        if overshoot == 0 {
            let charged = block_tokens
                .max(expanded_tokens.saturating_sub(non_match_tokens))
                .max(with_before_tokens.saturating_sub(before_tokens))
                .max(with_after_tokens.saturating_sub(after_tokens));
            return Some((candidate_expanded, charged, meta));
        }
        budget = block_tokens.min(budget).saturating_sub(overshoot.max(1));
    }
    None
}

/// Build and fit the complete `<attached-file ...>` block (including the `File:`
/// header, XML attributes, body, and truncation footer) so the entire rendered
/// block measures `<= max_tokens` via `estimate_content_tokens`.
pub(crate) fn fit_attached_file_block_to_tokens(
    path_label: &str,
    size_label: &str,
    safe_attr_path: &str,
    escaped_body: &str,
    max_tokens: usize,
) -> Option<(String, usize)> {
    use crate::token_count::estimate_content_tokens;

    if max_tokens == 0 {
        return None;
    }

    let lines: Vec<&str> = escaped_body.lines().collect();
    let total_lines = lines.len();

    let render = |kept: &str, shown_lines: usize, total_lines: usize, truncated: bool| -> String {
        let attrs = if truncated {
            format!(
                " truncated=\"true\" shown_lines=\"{shown_lines}\" total_lines=\"{total_lines}\""
            )
        } else {
            format!(" shown_lines=\"{shown_lines}\" total_lines=\"{total_lines}\"")
        };
        let trunc_footer = if truncated {
            format!(
                "\n...[truncated: shown {shown_lines} of {total_lines} lines to fit context budget]"
            )
        } else {
            String::new()
        };
        format!(
            "\nFile: {path_label} ({size_label})\n<attached-file path=\"{safe_attr_path}\"{attrs}>\n{kept}{trunc_footer}\n</attached-file>\n",
        )
    };

    let full_block = render(escaped_body, total_lines, total_lines, false);
    let full_tokens = estimate_content_tokens(&full_block);
    if full_tokens <= max_tokens {
        return Some((full_block, full_tokens));
    }

    let effective_total = total_lines.max(1);

    // Binary-search whole lines `1..=lines.len()` first so line structure stays clean.
    if !lines.is_empty() {
        let mut lo = 1usize;
        let mut hi = lines.len();
        let mut best_lines = 0usize;
        while lo <= hi {
            let mid = lo + (hi - lo) / 2;
            let candidate = render(&lines[..mid].join("\n"), mid, effective_total, true);
            if estimate_content_tokens(&candidate) <= max_tokens {
                best_lines = mid;
                lo = mid + 1;
            } else {
                hi = mid - 1;
            }
        }
        if best_lines > 0 {
            let block = render(
                &lines[..best_lines].join("\n"),
                best_lines,
                effective_total,
                true,
            );
            let tokens = estimate_content_tokens(&block);
            return Some((block, tokens));
        }
    }

    // Single oversized line: binary-search UTF-8 chars on line 1.
    let first_line = lines.first().copied().unwrap_or(escaped_body);
    let chars: Vec<char> = first_line.chars().collect();
    if !chars.is_empty() {
        let mut lo = 1usize;
        let mut hi = chars.len();
        let mut best_chars = 0usize;
        while lo <= hi {
            let mid = lo + (hi - lo) / 2;
            let prefix: String = chars[..mid].iter().collect();
            let candidate = render(&prefix, 1, effective_total, true);
            if estimate_content_tokens(&candidate) <= max_tokens {
                best_chars = mid;
                lo = mid + 1;
            } else {
                hi = mid - 1;
            }
        }
        if best_chars > 0 {
            let prefix: String = chars[..best_chars].iter().collect();
            let block = render(&prefix, 1, effective_total, true);
            let tokens = estimate_content_tokens(&block);
            return Some((block, tokens));
        }
    }

    // Check whether the 0-line truncated wrapper itself fits `max_tokens`.
    let zero_block = render("", 0, effective_total, true);
    let zero_tokens = estimate_content_tokens(&zero_block);
    (zero_tokens <= max_tokens).then_some((zero_block, zero_tokens))
}

#[allow(clippy::too_many_arguments)]
pub(crate) fn format_ctx_load_summary(
    loaded: usize,
    loaded_tokens: usize,
    current_tokens: usize,
    window: usize,
    skipped_for_budget: usize,
    skipped_for_limit: usize,
    walk_errors: usize,
    spawn_failed: bool,
) -> String {
    let pct = if window > 0 {
        current_tokens as f64 / window as f64 * 100.0
    } else {
        0.0
    };
    let total_k = loaded_tokens as f64 / 1000.0;
    let window_k = window as f64 / 1000.0;
    if spawn_failed {
        format!(
            "Loaded {loaded} files, {total_k:.0}k measured tokens ({pct:.1}% of {window_k:.0}k context; {skipped_for_budget} skipped for budget, {skipped_for_limit} for file limit; listing failed)"
        )
    } else if walk_errors > 0 {
        format!(
            "Loaded {loaded} files, {total_k:.0}k measured tokens ({pct:.1}% of {window_k:.0}k context; {skipped_for_budget} skipped for budget, {skipped_for_limit} for file limit, {walk_errors} walk error(s))"
        )
    } else {
        format!(
            "Loaded {loaded} files, {total_k:.0}k measured tokens ({pct:.1}% of {window_k:.0}k context; {skipped_for_budget} skipped for budget, {skipped_for_limit} for file limit)"
        )
    }
}

#[allow(clippy::too_many_arguments)]
pub(crate) fn format_directory_reference_label(
    file_path: &str,
    file_count: usize,
    shown_files: usize,
    omitted_for_label: usize,
    total_omitted: usize,
    count_capped: bool,
    tok_truncated: bool,
    walk_errors: usize,
    spawn_failed: bool,
) -> String {
    let trimmed = file_path.trim_end_matches('/');
    let plus = if count_capped { "+" } else { "" };
    if spawn_failed {
        format!("{trimmed}/ ({shown_files} files shown; listing failed)")
    } else if walk_errors > 0 {
        if total_omitted > 0 || count_capped || tok_truncated {
            format!(
                "{trimmed}/ ({shown_files} files shown; {omitted_for_label}{plus} omitted, {walk_errors} walk error(s), max_depth=3)"
            )
        } else {
            format!("{trimmed}/ ({shown_files} files shown; {walk_errors} walk error(s), incomplete tree)")
        }
    } else if total_omitted > 0 || count_capped || tok_truncated {
        format!(
            "{trimmed}/ ({shown_files} files shown; {omitted_for_label}{plus} omitted, max_depth=3)"
        )
    } else {
        format!("{trimmed}/ ({file_count} files)")
    }
}

/// Build and fit an `@directory/` listing together with any `\n[truncated: ...]`
/// footer so the combined output measures `<= max_tokens` via `estimate_content_tokens`.
/// Returns `(rendered_block, measured_tokens, shown_lines, tok_truncated)`, or
/// `None` when `max_tokens == 0` or even the minimal truncated block cannot fit.
#[cfg(test)]
pub(crate) fn fit_directory_listing_to_tokens(
    escaped_dir: &str,
    cap_omitted_files: usize,
    depth_omitted_files: usize,
    count_capped: bool,
    max_tokens: usize,
) -> Option<(String, usize, usize, bool)> {
    fit_directory_listing_with_errors_to_tokens(
        escaped_dir,
        cap_omitted_files,
        depth_omitted_files,
        count_capped,
        0,
        false,
        max_tokens,
    )
}

pub(crate) fn fit_directory_listing_with_errors_to_tokens(
    escaped_dir: &str,
    cap_omitted_files: usize,
    depth_omitted_files: usize,
    count_capped: bool,
    walk_errors: usize,
    spawn_failed: bool,
    max_tokens: usize,
) -> Option<(String, usize, usize, bool)> {
    use crate::token_count::estimate_content_tokens;

    if max_tokens == 0 {
        return None;
    }

    let lines: Vec<&str> = escaped_dir.lines().collect();
    let total_lines = lines.len();
    let plus = if count_capped { "+" } else { "" };
    let total_omitted = cap_omitted_files.saturating_add(depth_omitted_files);

    let render = |kept: &str, shown_lines: usize, tok_truncated: bool| -> String {
        let mut out = kept.to_string();
        if total_omitted > 0 || count_capped || tok_truncated || walk_errors > 0 || spawn_failed {
            let mut reasons = Vec::new();
            if spawn_failed {
                reasons.push("listing failed".to_string());
            }
            if tok_truncated {
                reasons.push(format!("shown {shown_lines} of {total_lines} lines"));
            }
            if depth_omitted_files > 0 || count_capped {
                reasons.push(format!(
                    "max_depth=3 ({depth_omitted_files}{plus} deeper files omitted)"
                ));
            }
            if cap_omitted_files > 0 {
                reasons.push(format!(
                    "1000-file cap ({cap_omitted_files}{plus} files omitted)"
                ));
            }
            if walk_errors > 0 {
                reasons.push(format!("{walk_errors} walk error(s)"));
            }
            out.push_str(&format!("\n[truncated: {}]", reasons.join("; ")));
        }
        out
    };

    let full_block = render(escaped_dir, total_lines, false);
    let full_tokens = estimate_content_tokens(&full_block);
    if full_tokens <= max_tokens {
        return Some((full_block, full_tokens, total_lines, false));
    }

    // Binary-search whole lines `1..lines.len()` (`lines[0]` is the
    // `"Directory tree for ...:"` header) with the truncation footer included.
    // Never chop the header mid-line or emit a headerless footer-only block:
    // when even `header + footer` exceeds `max_tokens`, return `None` so the
    // caller skips expanding this `@directory/` reference completely (`E2-1`).
    if lines.len() >= 2 {
        let mut lo = 1usize;
        let mut hi = lines.len() - 1;
        let mut best_lines = 0usize;
        while lo <= hi {
            let mid = lo + (hi - lo) / 2;
            let candidate = render(&lines[..mid].join("\n"), mid, true);
            if estimate_content_tokens(&candidate) <= max_tokens {
                best_lines = mid;
                lo = mid + 1;
            } else {
                hi = mid - 1;
            }
        }
        if best_lines > 0 {
            let block = render(&lines[..best_lines].join("\n"), best_lines, true);
            let tokens = estimate_content_tokens(&block);
            return Some((block, tokens, best_lines, true));
        }
    }

    None
}
