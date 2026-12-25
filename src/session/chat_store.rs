//! Chat Store for Saving and Resuming Conversations
//!
//! Provides persistent storage for chat sessions so users can save,
//! list, resume, and delete named conversations.
//!
//! # Naming (collision discipline)
//!
//! Chat names map to `<name>.json` files. Only names made of alphanumerics,
//! `-` and `_` are writable: any other character (spaces, `.`, non-ASCII,
//! …) would be collapsed by the filesystem sanitization used for lookup and
//! would alias distinct sessions onto one file ("my session" and
//! "my_session" both resolving to `my_session.json`). [`ChatStore::save`]
//! therefore REJECTS such names instead of silently collapsing them, legacy
//! files written by the old sanitizer can still be loaded (by the exact name
//! recorded inside the file), and [`ChatStore::load`] verifies that the
//! loaded file's `SavedChat.name` equals the requested name — so loading one
//! session can never return a different session that merely shares a file.

use anyhow::{Context, Result};
use chrono::{DateTime, Utc};
use serde::{Deserialize, Serialize};
use std::io::Write;
use std::path::{Path, PathBuf};
use uuid::Uuid;

use crate::api::types::{ContentBlock, Message, MessageContent};
use crate::safety::redact::{redact_for_model, RedactionContext};
use crate::session::checkpoint::{replace_atomically, unlink_regular_file_nofollow, FileLock};
use crate::session::encryption::EncryptionManager;
use zeroize::Zeroizing;

fn redact_chat_text_for_model(text: &mut String) {
    let outcome = redact_for_model(text, RedactionContext::Generic);
    if outcome.redacted > 0 && outcome.content != *text {
        *text = outcome.content;
    }
}

fn redact_saved_chat(chat: &mut SavedChat) {
    for msg in &mut chat.messages {
        match &mut msg.content {
            MessageContent::Text(ref mut s) => {
                redact_chat_text_for_model(s);
            }
            MessageContent::Blocks(ref mut blocks) => {
                for block in blocks {
                    match block {
                        ContentBlock::Text { ref mut text } => {
                            redact_chat_text_for_model(text);
                        }
                        ContentBlock::ImageUrl { ref mut image_url } => {
                            redact_chat_text_for_model(&mut image_url.url);
                        }
                    }
                }
            }
        }
        if let Some(ref mut reasoning) = msg.reasoning_content {
            redact_chat_text_for_model(reasoning);
        }
        if let Some(ref mut tool_calls) = msg.tool_calls {
            for call in tool_calls {
                redact_chat_text_for_model(&mut call.function.arguments);
            }
        }
    }
    for prov in &mut chat.session_taint.provenance {
        redact_chat_text_for_model(prov);
    }
}

fn decode_persisted_chat_bytes(
    data: &[u8],
    path: &Path,
    encryption: Option<&EncryptionManager>,
) -> Result<SavedChat> {
    let ext = path.extension().and_then(|e| e.to_str()).unwrap_or("");
    if let Some(enc) = encryption {
        match enc.decrypt(data) {
            Ok(plaintext) => {
                let plaintext = Zeroizing::new(plaintext);
                let json = Zeroizing::new(
                    std::str::from_utf8(&plaintext)
                        .context("Decrypted chat is not valid UTF-8")?
                        .to_string(),
                );
                return Ok(serde_json::from_str(&json)?);
            }
            Err(decrypt_err) => {
                // SM-6: When encryption is enabled, allow transparent loading of
                // pre-existing legacy plaintext `.json` chats (which deserialize
                // cleanly as a valid `SavedChat` JSON object) while failing closed
                // on `.enc` files, wrong-key ciphertext, or tampered/corrupt bytes.
                if ext == "json" {
                    if let Ok(utf8_str) = std::str::from_utf8(data) {
                        if utf8_str.trim_start().starts_with('{') {
                            if let Ok(legacy_chat) = serde_json::from_str::<SavedChat>(utf8_str) {
                                return Ok(legacy_chat);
                            }
                        }
                    }
                }
                return Err(decrypt_err).context(
                    "Decryption failed for chat file. The file may be corrupt or tampered with.",
                );
            }
        }
    }

    if ext == "enc" {
        anyhow::bail!(
            "Encrypted chat file '{}' cannot be loaded while keychain encryption is unavailable",
            path.display()
        );
    }
    let json = std::str::from_utf8(data).context("Chat file is not valid UTF-8")?;
    Ok(serde_json::from_str(json)?)
}

/// A saved chat session
#[derive(Debug, Serialize, Deserialize)]
pub struct SavedChat {
    /// Name of the chat
    pub name: String,
    /// When the chat was saved
    pub saved_at: DateTime<Utc>,
    /// Model used
    pub model: String,
    /// Messages in the conversation
    pub messages: Vec<Message>,
    /// Monotonic capability-dropping session taint state (`P0-D`), preserved across
    /// `/chat save`, `/chat resume`, and `--resume-session`.
    #[serde(default)]
    pub session_taint: crate::safety::taint_airlock::SessionTaintState,
}

/// Summary info for listing chats
#[derive(Debug, Serialize, Deserialize)]
pub struct ChatSummary {
    /// Name of the chat
    pub name: String,
    /// When the chat was saved
    pub saved_at: DateTime<Utc>,
    /// Model used
    pub model: String,
    /// Number of messages
    pub message_count: usize,
}

/// What protection was actually applied to a saved chat.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum ChatSaveStatus {
    /// The serialized chat was encrypted with the active keychain-derived key.
    Encrypted,
    /// No encryption manager was available; the file is plaintext with
    /// owner-only filesystem permissions.
    Plaintext,
}

/// Persistent chat store backed by the filesystem
pub struct ChatStore {
    chats_dir: PathBuf,
}

impl ChatStore {
    /// Create a new chat store at the default location (~/.selfware/chats/)
    pub fn new() -> Result<Self> {
        let base = dirs::data_local_dir()
            .unwrap_or_else(|| PathBuf::from("."))
            .join("selfware")
            .join("chats");
        Self::with_dir(base)
    }

    /// Create a new chat store backed by an explicit directory path.
    pub fn with_dir(chats_dir: PathBuf) -> Result<Self> {
        ensure_private_dir(&chats_dir)?;
        Ok(Self { chats_dir })
    }

    /// Fallback constructor that uses a temp directory (for when default location fails)
    pub fn fallback() -> Self {
        #[cfg(unix)]
        let suffix = unsafe { libc::geteuid() }.to_string();
        #[cfg(not(unix))]
        let suffix: String = whoami::username()
            .unwrap_or_else(|_| "selfware_user".to_string())
            .chars()
            .map(|c| if c.is_ascii_alphanumeric() { c } else { '_' })
            .collect();
        Self {
            chats_dir: std::env::temp_dir().join(format!("selfware_chats_{suffix}")),
        }
    }

    /// Return `true` when `name` maps to its own file under sanitized lookup
    /// (only alphanumerics, `-` and `_`). Any other character would be
    /// collapsed to `_` by [`ChatStore::chat_path`], silently aliasing
    /// distinct session names onto one file.
    ///
    /// Must stay the exact complement of the sanitizer: its keep-set is
    /// `is_alphanumeric() || '-' || '_'`, so a name is safe iff every one of
    /// its chars is in that set, and two distinct safe names can never map to
    /// the same file.
    fn is_safe_chat_name(name: &str) -> bool {
        name.chars()
            .all(|c| c.is_alphanumeric() || c == '-' || c == '_')
    }

    /// Save a chat with the given name
    #[cfg_attr(not(test), allow(dead_code))]
    pub fn save(&self, name: &str, messages: &[Message], model: &str) -> Result<ChatSaveStatus> {
        self.save_with_taint(
            name,
            messages,
            model,
            &crate::safety::taint_airlock::SessionTaintState::default(),
        )
    }

    fn resolve_encryption_for_save(&self) -> Option<&'static EncryptionManager> {
        if let Some(enc) = EncryptionManager::get() {
            return Some(enc);
        }
        if let Err(err) =
            EncryptionManager::get_or_provision_keychain_encryption_for_dir(&self.chats_dir)
        {
            tracing::warn!(
                error = %err,
                "Failed to load or provision keychain chat encryption during save"
            );
        }
        EncryptionManager::get()
    }

    fn resolve_encryption_for_read_if_needed(&self) -> Option<&'static EncryptionManager> {
        if let Some(enc) = EncryptionManager::get() {
            return Some(enc);
        }
        let has_encrypted_chat =
            crate::session::encryption::chats_dir_has_encrypted_history(&self.chats_dir)
                .unwrap_or(true);
        if has_encrypted_chat {
            if let Err(err) = EncryptionManager::get_existing_keychain_encryption() {
                tracing::warn!(
                    error = %err,
                    "Failed to load keychain chat encryption for existing encrypted chat"
                );
            }
            return EncryptionManager::get();
        }
        None
    }

    /// Save a chat together with its monotonic `SessionTaintState` (`P0-D`).
    pub fn save_with_taint(
        &self,
        name: &str,
        messages: &[Message],
        model: &str,
        session_taint: &crate::safety::taint_airlock::SessionTaintState,
    ) -> Result<ChatSaveStatus> {
        self.save_with_taint_and_encryption(
            name,
            messages,
            model,
            session_taint,
            self.resolve_encryption_for_save(),
        )
    }

    #[cfg_attr(not(test), allow(dead_code))]
    pub(crate) fn save_with_encryption(
        &self,
        name: &str,
        messages: &[Message],
        model: &str,
        encryption: Option<&EncryptionManager>,
    ) -> Result<ChatSaveStatus> {
        self.save_with_taint_and_encryption(
            name,
            messages,
            model,
            &crate::safety::taint_airlock::SessionTaintState::default(),
            encryption,
        )
    }

    pub(crate) fn save_with_taint_and_encryption(
        &self,
        name: &str,
        messages: &[Message],
        model: &str,
        session_taint: &crate::safety::taint_airlock::SessionTaintState,
        encryption: Option<&EncryptionManager>,
    ) -> Result<ChatSaveStatus> {
        if name.trim().is_empty() {
            anyhow::bail!("chat name must not be empty");
        }
        // Refuse alias-prone names instead of collapsing them: "my session"
        // and "my_session" must not become the same file on disk.
        if !Self::is_safe_chat_name(name) {
            anyhow::bail!(
                "chat name {:?} contains characters that would be folded onto \
                 another session's file on disk; use only letters, digits, '-' and '_'",
                name
            );
        }

        // Ensure directory exists (especially for fallback mode)
        ensure_private_dir(&self.chats_dir)?;

        // Advisory lock held across the read (identity check) → modify → atomic
        // write cycle so concurrent CLI/daemon instances saving the same chat
        // serialize instead of clobbering each other.
        let path = self.chat_path(name);
        let enc_path = self.encrypted_chat_path(name);
        let _lock = FileLock::acquire(&path)?;

        let enc_exists = enc_path.symlink_metadata().is_ok();
        let json_exists = path.symlink_metadata().is_ok();
        if encryption.is_none() && enc_exists {
            ensure_regular_chat_file(&enc_path)?;
            anyhow::bail!(
                "refusing to downgrade existing encrypted chat '{}' ('{}') to plaintext while keychain encryption is unavailable",
                name,
                enc_path.display()
            );
        }
        if encryption.is_none() && json_exists {
            ensure_regular_chat_file(&path)?;
            if let Ok(existing_bytes) = read_regular_chat_file(&path) {
                let is_plaintext_json = std::str::from_utf8(&existing_bytes)
                    .ok()
                    .is_some_and(|s| s.trim_start().starts_with('{'));
                if !is_plaintext_json {
                    anyhow::bail!(
                        "refusing to downgrade existing encrypted chat '{}' ('{}') to plaintext while keychain encryption is unavailable",
                        name,
                        path.display()
                    );
                }
            }
        }

        // Refuse to overwrite a `.enc` or `.json` file that holds a DIFFERENT
        // session (legacy sanitizer collision: e.g. a pre-fix `my session`
        // landed in `my_session.json`). `load_from_specific_path` verifies
        // regular-file safety and recorded session identity (`chat.name == name`),
        // transparently accepting a pre-existing legacy plaintext `.json` for
        // `name` so saving upgrades it to encrypted form (`SM-6`).
        for existing in [&enc_path, &path] {
            if existing.symlink_metadata().is_ok() {
                ensure_regular_chat_file(existing)?;
                self.load_from_specific_path(name, existing, encryption)
                    .with_context(|| {
                        format!(
                            "refusing to overwrite chat file '{}' because it does not verify as session '{}'",
                            existing.display(),
                            name
                        )
                    })?;
            }
        }

        let mut chat = SavedChat {
            name: name.to_string(),
            saved_at: Utc::now(),
            model: model.to_string(),
            messages: messages.to_vec(),
            session_taint: session_taint.clone(),
        };
        // SM-6: Redact raw API keys, PEM blocks, bearer tokens, and URL credentials
        // before persisting chat messages to disk (both plaintext and encrypted).
        redact_saved_chat(&mut chat);
        let json = Zeroizing::new(serde_json::to_string_pretty(&chat)?);
        if json.len() as u64 > MAX_CHAT_FILE_BYTES {
            anyhow::bail!(
                "refusing to save oversized chat '{}' ({} bytes > {} byte limit) so any existing saved chat remains intact",
                name,
                json.len(),
                MAX_CHAT_FILE_BYTES
            );
        }

        let (data, status) = if let Some(enc) = encryption {
            (enc.encrypt(json.as_bytes())?, ChatSaveStatus::Encrypted)
        } else {
            // Never silently degrade to plaintext (AGENTS.md §3): the user
            // asked for keychain-backed encryption when initializing; if it
            // is unavailable they must know the bytes on disk are readable.
            tracing::warn!(
                "encryption unavailable — saving chat '{}' in plaintext",
                name
            );
            (json.as_bytes().to_vec(), ChatSaveStatus::Plaintext)
        };
        if data.len() as u64 > MAX_CHAT_FILE_BYTES {
            anyhow::bail!(
                "refusing to save oversized chat '{}' ({} persisted bytes > {} byte limit) so any existing saved chat remains intact",
                name,
                data.len(),
                MAX_CHAT_FILE_BYTES
            );
        }

        // Atomic write: write to temp file then rename, preventing corruption
        // if the process crashes mid-write or another instance writes concurrently.
        let tmp_path =
            self.chats_dir
                .join(crate::session::checkpoint::format_atomic_temp_filename(
                    path.file_name()
                        .and_then(|name| name.to_str())
                        .unwrap_or("chat"),
                    &Uuid::new_v4().simple().to_string(),
                ));
        write_private_temp_file(&tmp_path, &data)?;
        // Shared atomic replace with the preserve/install/restore fallback
        // for Windows rename semantics.
        if let Err(error) = replace_atomically(&tmp_path, &path) {
            let _ = std::fs::remove_file(&tmp_path);
            return Err(error).context("Failed to atomically replace chat file");
        }
        set_owner_only_file_permissions(&path)?;

        if let Some(enc) = encryption {
            verify_encrypted_chat_on_disk(&path, enc, json.as_bytes())?;
        }

        // Clean up any legacy/companion `.enc` sibling file now superseded by `path` (`SM-6`).
        if enc_path.symlink_metadata().is_ok() {
            match unlink_regular_file_nofollow(&enc_path) {
                Ok(()) => {}
                Err(e) if e.kind() == std::io::ErrorKind::NotFound => {}
                Err(e) => {
                    return Err(e).with_context(|| {
                        format!(
                            "Failed to clean up superseded companion chat file {}",
                            enc_path.display()
                        )
                    });
                }
            }
        }
        sync_chat_dir(&self.chats_dir)?;

        Ok(status)
    }

    /// Load a saved chat by name
    pub fn load(&self, name: &str) -> Result<SavedChat> {
        self.load_with_encryption(name, self.resolve_encryption_for_read_if_needed())
    }

    fn load_from_specific_path(
        &self,
        name: &str,
        path: &Path,
        encryption: Option<&EncryptionManager>,
    ) -> Result<SavedChat> {
        let data =
            read_regular_chat_file(path).with_context(|| format!("Chat '{}' not found", name))?;
        let chat = decode_persisted_chat_bytes(&data, path, encryption)?;

        // Identity check: the sanitized lookup can resolve to a file written
        // under a DIFFERENT name (legacy sanitizer collisions — "my session"
        // and "my_session" both landing in my_session.json). Loading the one
        // must never silently return the other, so fail closed unless the
        // file claims the requested name.
        if chat.name != name {
            anyhow::bail!(
                "Chat '{}' resolves to {}, but that file holds session '{}' — \
                 refusing to load a different session under an alias",
                name,
                path.display(),
                chat.name
            );
        }
        Ok(chat)
    }

    pub(crate) fn load_with_encryption(
        &self,
        name: &str,
        encryption: Option<&EncryptionManager>,
    ) -> Result<SavedChat> {
        let path = self.chat_path(name);
        let enc_path = self.encrypted_chat_path(name);
        let _lock = self
            .chats_dir
            .symlink_metadata()
            .is_ok()
            .then(|| FileLock::acquire(&path).ok())
            .flatten();
        let enc_exists = enc_path.symlink_metadata().is_ok();
        let json_exists = path.symlink_metadata().is_ok();
        if enc_exists && json_exists {
            if encryption.is_none() {
                // Fail closed when an encrypted `.enc` sibling exists and encryption is unavailable:
                // never return a shadowed plaintext `.json` twin!
                return self.load_from_specific_path(name, &enc_path, None);
            }
            let enc_chat = self.load_from_specific_path(name, &enc_path, encryption)?;
            let json_chat = self.load_from_specific_path(name, &path, encryption)?;
            return if json_chat.saved_at >= enc_chat.saved_at {
                Ok(json_chat)
            } else {
                Ok(enc_chat)
            };
        }
        if enc_exists {
            return self.load_from_specific_path(name, &enc_path, encryption);
        }
        self.load_from_specific_path(name, &path, encryption)
    }

    /// List all saved chats
    pub fn list(&self) -> Result<Vec<ChatSummary>> {
        self.list_with_encryption(self.resolve_encryption_for_read_if_needed())
    }

    pub(crate) fn list_with_encryption(
        &self,
        encryption: Option<&EncryptionManager>,
    ) -> Result<Vec<ChatSummary>> {
        let mut by_name: std::collections::HashMap<String, ChatSummary> =
            std::collections::HashMap::new();
        if let Ok(entries) = std::fs::read_dir(&self.chats_dir) {
            for entry in entries.filter_map(|e| e.ok()) {
                let path = entry.path();
                let ext = path.extension().and_then(|e| e.to_str()).unwrap_or("");
                if ext != "json" && ext != "enc" {
                    continue;
                }
                if let Ok(data) = read_regular_chat_file(&path) {
                    match decode_persisted_chat_bytes(&data, &path, encryption) {
                        Ok(chat) => {
                            let summary = ChatSummary {
                                name: chat.name.clone(),
                                saved_at: chat.saved_at,
                                model: chat.model,
                                message_count: chat.messages.len(),
                            };
                            match by_name.entry(chat.name) {
                                std::collections::hash_map::Entry::Occupied(mut slot) => {
                                    if summary.saved_at > slot.get().saved_at
                                        || (summary.saved_at == slot.get().saved_at && ext == "enc")
                                    {
                                        slot.insert(summary);
                                    }
                                }
                                std::collections::hash_map::Entry::Vacant(slot) => {
                                    slot.insert(summary);
                                }
                            }
                        }
                        Err(_) => {
                            tracing::warn!(
                                "Skipping chat file {:?}: failed to decrypt or parse",
                                path
                            );
                        }
                    }
                }
            }
        }
        let mut summaries: Vec<ChatSummary> = by_name.into_values().collect();
        summaries.sort_by_key(|x| std::cmp::Reverse(x.saved_at));
        Ok(summaries)
    }

    /// Delete a saved chat
    ///
    /// Identity-validated like [`ChatStore::load`]: the sanitized lookup can
    /// land on a file recorded under a DIFFERENT name (legacy sanitizer
    /// collisions, e.g. both "my session" and "my_session" resolving to
    /// `my_session.json`), and one colliding spelling must not be able to
    /// delete another session's data. Deleting a file that verifies as the
    /// requested session — a fresh save, or a legacy file deleted under its
    /// OWN recorded name — still works (that is the repair path for stale
    /// files). A file that fails to verify (foreign session, corrupt, or
    /// unreadable) is left on disk and the delete refuses.
    pub fn delete(&self, name: &str) -> Result<()> {
        self.delete_with_encryption(name, self.resolve_encryption_for_read_if_needed())
    }

    pub(crate) fn delete_with_encryption(
        &self,
        name: &str,
        encryption: Option<&EncryptionManager>,
    ) -> Result<()> {
        let path = self.chat_path(name);
        let enc_path = self.encrypted_chat_path(name);
        let json_exists = path.symlink_metadata().is_ok();
        let enc_exists = enc_path.symlink_metadata().is_ok();
        if !json_exists && !enc_exists {
            return Err(anyhow::anyhow!("Chat '{}' not found", name));
        }
        if enc_exists {
            ensure_regular_chat_file(&enc_path)?;
        }
        if json_exists {
            ensure_regular_chat_file(&path)?;
        }
        // Same advisory lock as save: a delete must not interleave with a
        // concurrent read→modify→write cycle on this chat.
        let _lock = FileLock::acquire(&path)?;
        // Mirror load's identity check BEFORE touching any file: BOTH `.enc`
        // and legacy `.json` (when present) must verify as `name` before unlink (`SM-6`).
        if enc_exists {
            self.load_from_specific_path(name, &enc_path, encryption)
                .with_context(|| {
                    format!(
                        "refusing to delete chat file '{}': it does not verify as session '{}'",
                        enc_path.display(),
                        name
                    )
                })?;
        }
        if json_exists {
            self.load_from_specific_path(name, &path, encryption)
                .with_context(|| {
                    format!(
                        "refusing to delete chat file '{}': it does not verify as session '{}'",
                        path.display(),
                        name
                    )
                })?;
        }
        if enc_exists {
            unlink_regular_file_nofollow(&enc_path)
                .context("Failed to delete encrypted chat file")?;
        }
        if json_exists {
            unlink_regular_file_nofollow(&path).context("Failed to delete chat file")?;
        }
        sync_chat_dir(&self.chats_dir)?;
        Ok(())
    }

    fn sanitize_chat_filename(name: &str) -> String {
        name.chars()
            .map(|c| {
                if c.is_alphanumeric() || c == '-' || c == '_' {
                    c
                } else {
                    '_'
                }
            })
            .collect()
    }

    /// Get the file path for a chat name (sanitized LOOKUP, legacy-compatible).
    ///
    /// This sanitizer collapses non-`[alphanumeric/-/_]` chars to `_`, which
    /// historically aliased distinct names onto one file. New writes are
    /// gated by [`ChatStore::is_safe_chat_name`] so no NEW colliding files
    /// are created, and [`ChatStore::load`] verifies the file's recorded
    /// `SavedChat.name`, so this route is now only a lookup mechanism that
    /// can still find files the old sanitizer wrote.
    fn chat_path(&self, name: &str) -> PathBuf {
        self.chats_dir
            .join(format!("{}.json", Self::sanitize_chat_filename(name)))
    }

    /// Companion `.enc` path supported for pre-existing `.enc` chat files (`SM-6`).
    fn encrypted_chat_path(&self, name: &str) -> PathBuf {
        self.chats_dir
            .join(format!("{}.enc", Self::sanitize_chat_filename(name)))
    }
}

fn ensure_private_dir(path: &Path) -> Result<()> {
    crate::session::checkpoint::validate_no_symlink_dir_and_ancestors(path)
        .map_err(|err| anyhow::anyhow!("Invalid chat directory path {}: {err}", path.display()))?;
    match path.symlink_metadata() {
        Ok(metadata) => {
            if metadata.file_type().is_symlink() || !metadata.is_dir() {
                anyhow::bail!(
                    "refusing chat directory that is a symlink or non-directory: {}",
                    path.display()
                );
            }
        }
        Err(error) if error.kind() == std::io::ErrorKind::NotFound => {
            std::fs::create_dir_all(path)
                .with_context(|| format!("Failed to create chats directory {}", path.display()))?;
            crate::session::checkpoint::validate_no_symlink_dir_and_ancestors(path).map_err(
                |err| anyhow::anyhow!("Invalid chat directory path {}: {err}", path.display()),
            )?;
        }
        Err(error) => return Err(error).context("Failed to inspect chats directory"),
    }

    #[cfg(unix)]
    {
        use std::os::unix::fs::{MetadataExt, OpenOptionsExt, PermissionsExt};
        let directory = std::fs::OpenOptions::new()
            .read(true)
            .custom_flags(libc::O_DIRECTORY | libc::O_NOFOLLOW | libc::O_CLOEXEC)
            .open(path)
            .with_context(|| {
                format!("Failed to securely open chats directory {}", path.display())
            })?;
        let metadata = directory.metadata()?;
        let effective_uid = unsafe { libc::geteuid() };
        if metadata.uid() != effective_uid {
            anyhow::bail!(
                "refusing chats directory not owned by the current user: {}",
                path.display()
            );
        }
        directory
            .set_permissions(std::fs::Permissions::from_mode(0o700))
            .with_context(|| {
                format!("Failed to set owner-only permissions on {}", path.display())
            })?;
    }
    Ok(())
}

const MAX_CHAT_FILE_BYTES: u64 = 64 * 1024 * 1024;

fn ensure_regular_chat_file(path: &Path) -> Result<()> {
    let metadata = path
        .symlink_metadata()
        .with_context(|| format!("Chat file not found: {}", path.display()))?;
    if metadata.file_type().is_symlink() || !metadata.is_file() {
        anyhow::bail!(
            "refusing chat path that is a symlink or non-regular file: {}",
            path.display()
        );
    }
    Ok(())
}

/// Open and read a regular chat file via a single descriptor (`O_NOFOLLOW` on
/// Unix) so the path cannot be swapped for a symlink or FIFO between metadata
/// inspection and reading.
fn read_regular_chat_file(path: &Path) -> Result<Vec<u8>> {
    use std::io::Read;

    ensure_regular_chat_file(path)?;
    let mut options = std::fs::OpenOptions::new();
    options.read(true);
    #[cfg(unix)]
    {
        use std::os::unix::fs::OpenOptionsExt;
        options.custom_flags(libc::O_NOFOLLOW | libc::O_CLOEXEC | libc::O_NONBLOCK);
    }
    let file = options.open(path).with_context(|| {
        format!(
            "refusing chat path that cannot be opened safely: {}",
            path.display()
        )
    })?;
    let metadata = file.metadata()?;
    if !metadata.is_file() {
        anyhow::bail!(
            "refusing chat path that is a symlink or non-regular file: {}",
            path.display()
        );
    }
    if metadata.len() > MAX_CHAT_FILE_BYTES {
        anyhow::bail!(
            "refusing oversized chat file ({} bytes > {} byte limit): {}",
            metadata.len(),
            MAX_CHAT_FILE_BYTES,
            path.display()
        );
    }
    let mut data = Vec::with_capacity(metadata.len() as usize);
    file.take(MAX_CHAT_FILE_BYTES + 1).read_to_end(&mut data)?;
    if data.len() as u64 > MAX_CHAT_FILE_BYTES {
        anyhow::bail!(
            "refusing oversized chat file (exceeded {} byte limit): {}",
            MAX_CHAT_FILE_BYTES,
            path.display()
        );
    }
    Ok(data)
}

pub(crate) fn verify_encrypted_chat_on_disk(
    path: &Path,
    encryption: &EncryptionManager,
    expected_plaintext: &[u8],
) -> Result<()> {
    let persisted = read_regular_chat_file(path)
        .context("Failed to read back encrypted chat file after atomic write")?;
    let decrypted = encryption
        .decrypt(&persisted)
        .context("Encrypted chat read-back decryption verification failed")?;
    if decrypted.as_slice() != expected_plaintext {
        anyhow::bail!(
            "Encrypted chat read-back plaintext mismatch for {}",
            path.display()
        );
    }
    Ok(())
}

fn write_private_temp_file(path: &Path, data: &[u8]) -> Result<()> {
    let mut options = std::fs::OpenOptions::new();
    options.write(true).create_new(true);
    #[cfg(unix)]
    {
        use std::os::unix::fs::OpenOptionsExt;
        options.mode(0o600);
    }
    let result = (|| -> Result<()> {
        let mut file = options
            .open(path)
            .with_context(|| format!("Failed to create chat temp file {}", path.display()))?;
        file.write_all(data)
            .context("Failed to write chat temp file")?;
        file.sync_all().context("Failed to sync chat temp file")?;
        Ok(())
    })();
    if result.is_err() {
        let _ = std::fs::remove_file(path);
    }
    result
}

#[cfg_attr(not(unix), allow(unused_variables))]
fn set_owner_only_file_permissions(path: &Path) -> Result<()> {
    #[cfg(unix)]
    {
        use std::os::unix::fs::PermissionsExt;
        std::fs::set_permissions(path, std::fs::Permissions::from_mode(0o600)).with_context(
            || {
                format!(
                    "Failed to set owner-only permissions on chat file {}",
                    path.display()
                )
            },
        )?;
    }
    Ok(())
}

#[cfg_attr(not(unix), allow(unused_variables))]
fn sync_chat_dir(dir: &Path) -> Result<()> {
    #[cfg(unix)]
    {
        use std::os::unix::fs::OpenOptionsExt;
        std::fs::OpenOptions::new()
            .read(true)
            .custom_flags(libc::O_DIRECTORY | libc::O_NOFOLLOW | libc::O_CLOEXEC)
            .open(dir)
            .and_then(|f| f.sync_all())
            .with_context(|| format!("Failed to fsync chat directory {}", dir.display()))?;
    }
    #[cfg(not(unix))]
    {
        let _ = dir;
    }
    Ok(())
}

#[cfg(test)]
#[path = "."]
mod legacy_test_compat {
    pub(super) use super::*;

    /// 4-field legacy serializer helper so existing `write_legacy_file` fixtures in
    /// `chat_store_test.rs` continue testing pre-`session_taint` on-disk chat JSON.
    #[derive(Debug, Serialize, Deserialize)]
    pub(super) struct SavedChat {
        pub name: String,
        pub saved_at: DateTime<Utc>,
        pub model: String,
        pub messages: Vec<Message>,
    }

    #[path = "../../tests/unit/session/chat_store/chat_store_test.rs"]
    mod tests;
}

#[cfg(test)]
mod taint_chat_store_tests {
    use super::*;
    use crate::safety::taint_airlock::{SessionTaintState, TaintKind};

    #[test]
    fn save_with_taint_persists_session_taint_and_legacy_json_defaults_cleanly() {
        let tmp = tempfile::tempdir().unwrap();
        let store = ChatStore::with_dir(tmp.path().join("chats")).unwrap();

        let mut taint = SessionTaintState::default();
        taint.mark(
            TaintKind::UntrustedExternalIngested,
            "http_request(https://ext.example/payload)",
        );
        taint.mark(
            TaintKind::PersonalOutsideWorkspaceIngested,
            "file_read(/Users/alice/.ssh/config)",
        );

        store
            .save_with_taint_and_encryption(
                "tainted_chat",
                &[Message::user("hello"), Message::assistant("world")],
                "test-model",
                &taint,
                None,
            )
            .unwrap();

        let loaded = store.load_with_encryption("tainted_chat", None).unwrap();
        assert!(loaded
            .session_taint
            .has_combined_external_and_personal_taint());
        assert_eq!(loaded.session_taint.provenance, taint.provenance);
    }
}

#[cfg(all(test, unix))]
mod slice10_ancestor_symlink_tests {
    use super::*;
    use std::os::unix::fs::symlink;

    #[test]
    fn ensure_private_dir_rejects_missing_leaf_under_symlinked_ancestor() {
        let tmp = tempfile::tempdir().unwrap();
        let confine = tmp.path().join("confine");
        let outside = tmp.path().join("outside");
        std::fs::create_dir_all(&confine).unwrap();
        std::fs::create_dir_all(&outside).unwrap();

        let link = confine.join("link");
        symlink(&outside, &link).unwrap();

        let target = link.join("chats");
        assert!(
            ensure_private_dir(&target).is_err(),
            "missing leaf under symlinked ancestor must fail closed"
        );
        assert!(
            !outside.join("chats").exists(),
            "outside/chats must NOT be created through a symlinked ancestor"
        );
    }
}

#[cfg(test)]
mod sm6_redaction_and_legacy_interop_tests {
    use super::*;

    #[test]
    fn sm6_redacts_secrets_before_persistence_and_upgrades_or_deletes_legacy_plaintext_and_enc() {
        let tmp = tempfile::tempdir().unwrap();
        let store = ChatStore::with_dir(tmp.path().join("chats")).unwrap();
        let enc = EncryptionManager::new_for_test("sm6-encryption-secret");
        let wrong_enc = EncryptionManager::new_for_test("sm6-wrong-secret");

        // 1. Plaintext save redacts raw API keys, GitHub tokens, and PEM private keys on disk!
        let leaked_openai = "sk-proj-1234567890abcdefghijklmnop";
        let leaked_github = "ghp_1234567890abcdefghijklmnopqrstuv";
        let leaked_pem =
            "-----BEGIN RSA PRIVATE KEY-----\nMIIEpAIBAAKCAQEAsecret\n-----END RSA PRIVATE KEY-----";
        let mut assistant_msg = Message::assistant("Calling tool with token");
        assistant_msg.reasoning_content = Some(format!("Authorization: Bearer {leaked_github}"));
        let status = store
            .save_with_encryption(
                "legacy_plain",
                &[
                    Message::user(format!("key={leaked_openai} and {leaked_pem}")),
                    assistant_msg,
                ],
                "qwen3.5-27b",
                None,
            )
            .expect("plaintext save");
        assert_eq!(status, ChatSaveStatus::Plaintext);

        let plain_path = store.chat_path("legacy_plain");
        let on_disk_plain = std::fs::read_to_string(&plain_path).unwrap();
        assert!(!on_disk_plain.contains(leaked_openai));
        assert!(!on_disk_plain.contains(leaked_github));
        assert!(!on_disk_plain.contains("MIIEpAIBAAKCAQEAsecret"));
        assert!(on_disk_plain.contains("[REDACTED:") || on_disk_plain.contains("[REDACTED]"));

        // 2. Enabling encryption transparently loads & lists the pre-existing legacy plaintext `.json` chat.
        let listed = store.list_with_encryption(Some(&enc)).unwrap();
        assert_eq!(listed.len(), 1);
        assert_eq!(listed[0].name, "legacy_plain");

        let loaded_legacy = store
            .load_with_encryption("legacy_plain", Some(&enc))
            .expect("encrypted store must transparently read legacy plaintext .json chat");
        assert_eq!(loaded_legacy.name, "legacy_plain");
        assert_eq!(loaded_legacy.messages.len(), 2);

        // 3. Next `save` with encryption enabled upgrades the legacy plaintext `.json` to AES-256-GCM
        //    ciphertext on disk (leaving zero plaintext on disk) and also cleans up any companion `.enc`.
        let companion_enc = store.encrypted_chat_path("legacy_plain");
        let pre_chat = SavedChat {
            name: "legacy_plain".to_string(),
            saved_at: Utc::now(),
            model: "qwen3.5-27b".to_string(),
            messages: vec![Message::user("companion enc copy")],
            session_taint: Default::default(),
        };
        std::fs::write(
            &companion_enc,
            enc.encrypt(serde_json::to_string(&pre_chat).unwrap().as_bytes())
                .unwrap(),
        )
        .unwrap();

        let upgraded_status = store
            .save_with_encryption(
                "legacy_plain",
                &[Message::user("upgraded confidential message")],
                "qwen3.5-27b",
                Some(&enc),
            )
            .expect("save must upgrade legacy plaintext chat to encrypted form");
        assert_eq!(upgraded_status, ChatSaveStatus::Encrypted);
        assert!(
            !companion_enc.exists(),
            "superseded companion .enc file must be cleaned up on save"
        );
        let raw_after_upgrade = std::fs::read(&plain_path).unwrap();
        assert!(
            !String::from_utf8_lossy(&raw_after_upgrade).contains("upgraded confidential message"),
            "upgraded file must be ciphertext on disk"
        );
        assert!(
            store
                .load_with_encryption("legacy_plain", Some(&wrong_enc))
                .is_err(),
            "wrong key must still fail closed on encrypted chat (never misread as legacy plaintext)"
        );

        // 4. `delete` with encryption enabled cleans up BOTH `.enc` and legacy `.json` files!
        store
            .save_with_encryption("dual_cleanup", &[Message::user("legacy")], "m", None)
            .unwrap();
        let dual_chat = SavedChat {
            name: "dual_cleanup".to_string(),
            saved_at: Utc::now(),
            model: "m".to_string(),
            messages: vec![Message::user("enc copy")],
            session_taint: Default::default(),
        };
        std::fs::write(
            store.encrypted_chat_path("dual_cleanup"),
            enc.encrypt(serde_json::to_string(&dual_chat).unwrap().as_bytes())
                .unwrap(),
        )
        .unwrap();
        assert!(store.chat_path("dual_cleanup").exists());
        assert!(store.encrypted_chat_path("dual_cleanup").exists());

        store
            .delete_with_encryption("dual_cleanup", Some(&enc))
            .expect("delete must clean up both .enc and legacy .json");
        assert!(!store.chat_path("dual_cleanup").exists());
        assert!(!store.encrypted_chat_path("dual_cleanup").exists());
    }

    #[test]
    fn p3_sm6_chat_store_refuses_plaintext_downgrade_cleans_twins_and_preserves_model_safe_code() {
        let tmp = tempfile::tempdir().unwrap();
        let store = ChatStore::with_dir(tmp.path().join("chats")).unwrap();
        let enc = EncryptionManager::new_for_test("p3-sm6-twin-key");

        // 1. SM-6 model-safe redactor (`redact_for_model`) preserves normal code patterns verbatim
        //    while redacting genuine secrets!
        let code_snippet = "let api_key = config.api_key.as_deref();\nstruct PasswordConfig { min_len: usize }\nlet token_count = 42;";
        let secret_msg = "OPENAI_API_KEY=sk-proj-9876543210abcdefghijklmnop";
        store
            .save_with_encryption(
                "code_session",
                &[Message::user(code_snippet), Message::assistant(secret_msg)],
                "qwen3.5-27b",
                Some(&enc),
            )
            .unwrap();
        let loaded_code = store
            .load_with_encryption("code_session", Some(&enc))
            .unwrap();
        assert_eq!(
            loaded_code.messages[0].content.text(),
            code_snippet,
            "SM-6: model-safe redactor must preserve ordinary code patterns verbatim"
        );
        let redacted_secret_text = loaded_code.messages[1].content.text();
        assert!(
            !redacted_secret_text.contains("sk-proj-9876543210")
                && (redacted_secret_text.contains("[REDACTED:")
                    || redacted_secret_text.contains("[REDACTED]")),
            "SM-6: real secrets must still be redacted"
        );

        // 2. Plaintext save when an encrypted chat already exists (`.json` ciphertext OR `.enc` file)
        //    and encryption is unavailable (`None`) MUST fail closed refusing downgrade!
        let downgrade_json_err = store
            .save_with_encryption(
                "code_session",
                &[Message::user("attempted plaintext downgrade")],
                "qwen3.5-27b",
                None,
            )
            .expect_err("must refuse plaintext downgrade over encrypted .json");
        assert!(
            format!("{downgrade_json_err:#}").contains("refusing to downgrade"),
            "unexpected error: {downgrade_json_err:#}"
        );

        let older_enc_chat = SavedChat {
            name: "twin_session".to_string(),
            saved_at: Utc::now() - chrono::Duration::seconds(60),
            model: "m-old".to_string(),
            messages: vec![Message::user("stale older .enc message")],
            session_taint: Default::default(),
        };
        let enc_path = store.encrypted_chat_path("twin_session");
        std::fs::write(
            &enc_path,
            enc.encrypt(serde_json::to_string(&older_enc_chat).unwrap().as_bytes())
                .unwrap(),
        )
        .unwrap();

        let downgrade_enc_err = store
            .save_with_encryption(
                "twin_session",
                &[Message::user("attempted plaintext downgrade over .enc")],
                "m-plain",
                None,
            )
            .expect_err("must refuse plaintext downgrade when prior .enc exists");
        assert!(
            format!("{downgrade_enc_err:#}").contains("refusing to downgrade"),
            "unexpected error: {downgrade_enc_err:#}"
        );
        assert!(!store.chat_path("twin_session").exists());
        assert!(enc_path.exists());

        // 3. Even if a crash left both an older `.enc` and a newer `.json` twin on disk,
        //    `load` and `list` return the newer `.json` (never stale `.enc`), and `save`
        //    with encryption enabled unlinks the stale `.enc` twin cleanly!
        let newer_json_chat = SavedChat {
            name: "twin_session".to_string(),
            saved_at: Utc::now(),
            model: "m-new".to_string(),
            messages: vec![
                Message::user("fresh newer message 1"),
                Message::assistant("fresh newer message 2"),
            ],
            session_taint: Default::default(),
        };
        std::fs::write(
            store.chat_path("twin_session"),
            enc.encrypt(serde_json::to_string(&newer_json_chat).unwrap().as_bytes())
                .unwrap(),
        )
        .unwrap();
        let resolved_twin = store
            .load_with_encryption("twin_session", Some(&enc))
            .unwrap();
        assert_eq!(resolved_twin.model, "m-new");
        assert_eq!(resolved_twin.messages.len(), 2);
        let listed_twins = store.list_with_encryption(Some(&enc)).unwrap();
        let listed_twin = listed_twins
            .iter()
            .find(|s| s.name == "twin_session")
            .unwrap();
        assert_eq!(listed_twin.model, "m-new");
        assert_eq!(listed_twin.message_count, 2);

        // With `encryption == None`, loading a twin where `.enc` exists fails closed.
        assert!(store.load_with_encryption("twin_session", None).is_err());

        // Next encrypted save cleans up `.enc` leaving only the fresh encrypted file.
        store
            .save_with_encryption(
                "twin_session",
                &[Message::user("consolidated encrypted save")],
                "m-final",
                Some(&enc),
            )
            .unwrap();
        assert!(!enc_path.exists());
        assert_eq!(
            store
                .load_with_encryption("twin_session", Some(&enc))
                .unwrap()
                .model,
            "m-final"
        );
    }

    #[test]
    fn a_p2_23_p3_oversized_64mib_chat_save_fails_before_writing_and_preserves_existing_saved_chat()
    {
        let tmp = tempfile::tempdir().unwrap();
        let store = ChatStore::with_dir(tmp.path().join("chats")).unwrap();
        let enc = EncryptionManager::new_for_test("p3-oversized-guard-key");

        // 1. Seed a valid loadable encrypted chat on disk.
        store
            .save_with_encryption(
                "guarded_session",
                &[Message::user("precious loadable conversation")],
                "gemma3-27b",
                Some(&enc),
            )
            .expect("initial valid save");
        let before_bytes = std::fs::read(store.chat_path("guarded_session")).unwrap();

        // 2. Attempt an oversized >64 MiB encrypted save over `guarded_session`:
        //    must error BEFORE writing/renaming and leave the existing encrypted chat
        //    byte-for-byte intact and loadable!
        let huge_text = "A".repeat((MAX_CHAT_FILE_BYTES as usize) + 1024);
        let enc_err = store
            .save_with_encryption(
                "guarded_session",
                &[Message::user(huge_text.clone())],
                "gemma3-27b",
                Some(&enc),
            )
            .expect_err("oversized >64 MiB encrypted chat save must fail closed");
        assert!(
            format!("{enc_err:#}").contains("byte limit"),
            "expected 64 MiB byte limit error, got: {enc_err:#}"
        );
        assert_eq!(
            std::fs::read(store.chat_path("guarded_session")).unwrap(),
            before_bytes,
            "failed oversized save must NOT clobber existing saved chat bytes"
        );
        let still_loadable = store
            .load_with_encryption("guarded_session", Some(&enc))
            .expect("existing saved chat must remain loadable after rejected oversized save");
        assert_eq!(
            still_loadable.messages[0].content.text(),
            "precious loadable conversation"
        );

        // 3. Same guarantee for plaintext save over an existing plaintext chat (and no leftover `.tmp.*` files).
        store
            .save_with_encryption(
                "plain_guarded",
                &[Message::user("precious plaintext chat")],
                "gemma3-27b",
                None,
            )
            .expect("initial plaintext save");
        let plain_err = store
            .save_with_encryption(
                "plain_guarded",
                &[Message::user(huge_text)],
                "gemma3-27b",
                None,
            )
            .expect_err("oversized >64 MiB plaintext chat save must fail closed");
        assert!(format!("{plain_err:#}").contains("byte limit"));
        let reloaded_plain = store.load_with_encryption("plain_guarded", None).unwrap();
        assert_eq!(
            reloaded_plain.messages[0].content.text(),
            "precious plaintext chat"
        );
        let leftover_temps: Vec<_> = std::fs::read_dir(tmp.path().join("chats"))
            .unwrap()
            .flatten()
            .filter(|e| e.file_name().to_string_lossy().contains(".tmp."))
            .collect();
        assert!(
            leftover_temps.is_empty(),
            "rejected oversized saves must leave zero temp files: {leftover_temps:?}"
        );
    }
}
