//! User-extensible skill system for Selfware.
//!
//! Skills are markdown files with YAML frontmatter that define reusable
//! system prompts/instructions invoked via slash commands in the TUI.

use serde::{Deserialize, Serialize};
use sha2::Digest;
use std::collections::HashMap;
use std::path::{Path, PathBuf};
use tracing::{debug, warn};

fn default_verified() -> bool {
    false
}

/// A skill loaded from a markdown file with YAML frontmatter.
#[derive(Debug, Clone, PartialEq, Default, Serialize, Deserialize)]
pub struct Skill {
    /// Short machine-friendly name (used as `/name` command).
    pub name: String,
    /// Human-readable description.
    pub description: String,
    /// Optional list of tool names the skill may use.
    #[serde(default)]
    pub tools: Vec<String>,
    /// Whether this skill is verified or distilled from unverified traces.
    #[serde(default = "default_verified")]
    pub verified: bool,
    /// Whether this skill is a candidate requiring admission.
    #[serde(default)]
    pub candidate: bool,
    /// Origin of the skill (e.g. "user", "distilled", "generated").
    #[serde(default)]
    pub origin: Option<String>,
    /// Whether a candidate skill has been explicitly admitted.
    #[serde(default)]
    pub admitted: bool,
    /// Source execution trace IDs.
    #[serde(default)]
    pub trace_ids: Vec<String>,
    /// Content digest for integrity verification.
    #[serde(default)]
    pub content_hash: Option<String>,
    /// Applicable task or repository scope.
    #[serde(default)]
    pub scope: Option<String>,
    /// Markdown body content (instructions).
    #[serde(skip)]
    pub content: String,
    /// Source file path (for debugging).
    #[serde(skip)]
    pub source: Option<PathBuf>,
}

/// Entry in the external admission ledger tracking provenance and cryptographic integrity.
#[derive(Debug, Clone, Serialize, Deserialize, PartialEq, Eq)]
#[serde(deny_unknown_fields)]
pub struct AdmittedSkillEntry {
    pub name: String,
    #[serde(default)]
    pub file_name: String,
    pub content_hash: String,
    #[serde(default)]
    pub metadata_hash: Option<String>,
    pub admitted_at: u64,
    #[serde(default)]
    pub source_origin: Option<String>,
    #[serde(default)]
    pub verified: bool,
    #[serde(default)]
    pub tools: Vec<String>,
    #[serde(default)]
    pub scope: Option<String>,
}

/// Compute canonical SHA-256 hash of trust-critical metadata.
pub fn compute_metadata_hash(
    description: &str,
    tools: &[String],
    scope: Option<&str>,
    origin: Option<&str>,
) -> String {
    let mut hasher = sha2::Sha256::new();
    hasher.update(description.trim().as_bytes());
    hasher.update(b"\0");
    let mut sorted_tools = tools.to_vec();
    sorted_tools.sort();
    for tool in &sorted_tools {
        hasher.update(tool.trim().as_bytes());
        hasher.update(b",");
    }
    hasher.update(b"\0");
    if let Some(s) = scope {
        hasher.update(s.trim().as_bytes());
    }
    hasher.update(b"\0");
    if let Some(o) = origin {
        hasher.update(o.trim().as_bytes());
    }
    format!("{:x}", hasher.finalize())
}

/// External ledger of admitted skills, stored separately from the skill markdown files.
///
/// The ledger records the operator's admission decisions, so it must live where
/// only the operator writes: under the home directory, keyed by the skills
/// directory it covers. A ledger beside the skills themselves would be authored
/// by whoever wrote that directory — in a checkout, the repository — and a
/// repository could then admit its own skills in every fresh clone.
#[derive(Debug, Clone, Serialize, Deserialize, Default, PartialEq, Eq)]
#[serde(deny_unknown_fields)]
pub struct AdmissionLedger {
    pub entries: HashMap<String, AdmittedSkillEntry>,
}

fn is_valid_sha256_hex(digest: &str) -> bool {
    digest.len() == 64 && digest.bytes().all(|b| b.is_ascii_hexdigit())
}

impl AdmissionLedger {
    pub const FILE_NAME: &'static str = ".admitted_ledger.json";
    /// Per-directory admission records, under `~/.selfware/`.
    pub const ADMISSIONS_DIR: &'static str = "skill-admissions";

    /// Whether `dir` is one of the user-global skill directories
    /// (`~/.selfware/skills`, `~/.selfware/commands`). Those are the operator's
    /// own state and never arrive with a checkout, so their ledger may stay in
    /// place beside the skills.
    pub fn is_user_global_dir(dir: &Path) -> bool {
        let Some(home) = dirs::home_dir() else {
            return false;
        };
        let Ok(canonical) = std::fs::canonicalize(dir) else {
            return false;
        };
        [
            home.join(".selfware").join("skills"),
            home.join(".selfware").join("commands"),
        ]
        .iter()
        .any(|d| std::fs::canonicalize(d).is_ok_and(|d| d == canonical))
    }

    /// Path of the ledger covering the skills directory `dir`:
    /// `~/.selfware/skill-admissions/<sha256(canonical dir)>/.admitted_ledger.json`,
    /// or `<dir>/.admitted_ledger.json` for a user-global directory.
    ///
    /// `dir` must exist; it is canonicalized so the record is bound to the real
    /// directory, not to a symlink or a relative spelling of it.
    pub fn ledger_path(dir: &Path) -> Result<PathBuf, String> {
        Self::ledger_path_and_base_with_home(dir, None).map(|(path, _)| path)
    }

    fn ledger_path_and_base_with_home(
        dir: &Path,
        home_override: Option<&Path>,
    ) -> Result<(PathBuf, PathBuf), String> {
        let canonical = std::fs::canonicalize(dir)
            .map_err(|e| format!("Cannot resolve skills directory {}: {e}", dir.display()))?;
        if home_override.is_none() && Self::is_user_global_dir(&canonical) {
            return Ok((canonical.join(Self::FILE_NAME), canonical));
        }
        let home = match home_override {
            Some(h) => Some(h.to_path_buf()),
            None => {
                #[cfg(test)]
                {
                    static TEST_ADMISSIONS_HOME: std::sync::LazyLock<tempfile::TempDir> =
                        std::sync::LazyLock::new(|| {
                            tempfile::tempdir().expect("test admissions home")
                        });
                    Some(TEST_ADMISSIONS_HOME.path().to_path_buf())
                }
                #[cfg(not(test))]
                {
                    dirs::home_dir()
                }
            }
        };
        let home = home.ok_or_else(|| {
            "Cannot resolve home directory for the skill admission ledger".to_string()
        })?;
        SkillRegistry::reject_symlink_dir_components(&home)?;
        crate::session::checkpoint::validate_no_symlink_dir_and_ancestors(&home)
            .map_err(|e| format!("Invalid home directory {}: {e}", home.display()))?;
        let canonical_home = std::fs::canonicalize(&home)
            .map_err(|e| format!("Cannot resolve home directory {}: {e}", home.display()))?;
        let key = format!(
            "{:x}",
            sha2::Sha256::digest(canonical.to_string_lossy().as_bytes())
        );
        let ledger_path = home
            .join(".selfware")
            .join(Self::ADMISSIONS_DIR)
            .join(&key)
            .join(Self::FILE_NAME);
        let expected_canonical_dir = canonical_home
            .join(".selfware")
            .join(Self::ADMISSIONS_DIR)
            .join(&key);
        Ok((ledger_path, expected_canonical_dir))
    }

    /// Validate structural and cryptographic integrity invariants of a deserialized ledger.
    pub fn validate(&self, ledger_path: &Path) -> Result<(), String> {
        for (key, entry) in &self.entries {
            validate_skill_name(key).map_err(|e| {
                format!(
                    "Admission ledger {} is corrupt (invalid entry key '{}'): {e}",
                    ledger_path.display(),
                    key
                )
            })?;
            if entry.name != *key {
                return Err(format!(
                    "Admission ledger {} is corrupt: entry key '{}' does not match entry name '{}'",
                    ledger_path.display(),
                    key,
                    entry.name
                ));
            }
            if !is_valid_sha256_hex(&entry.content_hash) {
                return Err(format!(
                    "Admission ledger {} is corrupt: entry '{}' has malformed SHA-256 content_hash",
                    ledger_path.display(),
                    key
                ));
            }
            if let Some(ref meta_hash) = entry.metadata_hash {
                if !is_valid_sha256_hex(meta_hash) {
                    return Err(format!(
                        "Admission ledger {} is corrupt: entry '{}' has malformed SHA-256 metadata_hash",
                        ledger_path.display(),
                        key
                    ));
                }
            }
            if !entry.file_name.is_empty()
                && (entry.file_name.starts_with('.')
                    || entry.file_name.contains('/')
                    || entry.file_name.contains('\\')
                    || entry.file_name.contains("..")
                    || entry.file_name.contains('\0')
                    || !entry.file_name.ends_with(".md"))
            {
                return Err(format!(
                    "Admission ledger {} is corrupt: entry '{}' has invalid file_name '{}'",
                    ledger_path.display(),
                    key,
                    entry.file_name
                ));
            }
        }
        Ok(())
    }

    /// Load and validate an explicit admission ledger file path.
    ///
    /// Returns `Ok(AdmissionLedger::default())` ONLY when `ledger_path` does not
    /// exist (`ErrorKind::NotFound`). Fails closed (`Err`) on unreadable, symlinked,
    /// oversized, malformed JSON, unknown-field, or integrity-invalid files.
    pub fn load_from_path(ledger_path: &Path) -> Result<Self, String> {
        if let Some(ledger_dir) = ledger_path.parent() {
            if !ledger_dir.as_os_str().is_empty() {
                SkillRegistry::reject_symlink_dir_components(ledger_dir)?;
                crate::session::checkpoint::validate_no_symlink_dir_and_ancestors(ledger_dir)
                    .map_err(|e| {
                        format!(
                            "Admission ledger directory traverses symlink or non-directory {}: {e}",
                            ledger_dir.display()
                        )
                    })?;
            }
        }
        match ledger_path.symlink_metadata() {
            Ok(meta) => {
                if meta.file_type().is_symlink() {
                    return Err(format!(
                        "Admission ledger is a symlink: {}",
                        ledger_path.display()
                    ));
                }
                if !meta.file_type().is_file() {
                    return Err(format!(
                        "Admission ledger is not a regular file: {}",
                        ledger_path.display()
                    ));
                }
                use std::io::Read;
                #[cfg(unix)]
                let file = {
                    use std::os::unix::fs::OpenOptionsExt;
                    std::fs::OpenOptions::new()
                        .read(true)
                        .custom_flags(libc::O_NOFOLLOW | libc::O_NONBLOCK)
                        .open(ledger_path)
                };
                #[cfg(not(unix))]
                let file = std::fs::File::open(ledger_path);
                let file = file.map_err(|e| {
                    format!(
                        "Failed to open admission ledger {}: {e}",
                        ledger_path.display()
                    )
                })?;
                if !file.metadata().map(|m| m.is_file()).unwrap_or(false) {
                    return Err(format!(
                        "Admission ledger is not a regular file: {}",
                        ledger_path.display()
                    ));
                }
                let mut content = String::new();
                file.take(1_048_576 + 1)
                    .read_to_string(&mut content)
                    .map_err(|e| {
                        format!(
                            "Failed to read admission ledger {}: {e}",
                            ledger_path.display()
                        )
                    })?;
                if content.len() > 1_048_576 {
                    return Err(format!(
                        "Admission ledger {} exceeds maximum size (1 MiB)",
                        ledger_path.display()
                    ));
                }
                let ledger: Self = serde_json::from_str(&content).map_err(|e| {
                    format!(
                        "Admission ledger {} is corrupt (invalid JSON or schema): {e} — failing closed to prevent tamper bypass",
                        ledger_path.display()
                    )
                })?;
                ledger.validate(ledger_path)?;
                Ok(ledger)
            }
            Err(e) if e.kind() == std::io::ErrorKind::NotFound => Ok(Self::default()),
            Err(e) => Err(format!(
                "Cannot access admission ledger {}: {e}",
                ledger_path.display()
            )),
        }
    }

    /// Load the operator's ledger for the skills directory `dir`.
    ///
    /// An `.admitted_ledger.json` inside a project directory itself is never consulted.
    pub fn load_from_dir(dir: &Path) -> Result<Self, String> {
        Self::load_from_dir_with_home(dir, None)
    }

    pub(crate) fn load_from_dir_with_home(
        dir: &Path,
        home_override: Option<&Path>,
    ) -> Result<Self, String> {
        let (ledger_path, _) = Self::ledger_path_and_base_with_home(dir, home_override)?;
        Self::load_from_path(&ledger_path)
    }

    /// Persist the operator's ledger for the skills directory `dir`.
    pub fn save_to_dir(&self, dir: &Path) -> Result<(), String> {
        self.save_to_dir_with_home(dir, None)
    }

    pub(crate) fn save_to_dir_with_home(
        &self,
        dir: &Path,
        home_override: Option<&Path>,
    ) -> Result<(), String> {
        let (ledger_path, expected_canonical_dir) =
            Self::ledger_path_and_base_with_home(dir, home_override)?;
        let ledger_dir = ledger_path
            .parent()
            .ok_or("Admission ledger path has no parent")?;
        SkillRegistry::reject_symlink_dir_components(ledger_dir)?;
        crate::session::checkpoint::validate_no_symlink_dir_and_ancestors(ledger_dir).map_err(
            |e| {
                format!(
                    "Admission ledger directory traverses symlink or non-directory {}: {e}",
                    ledger_dir.display()
                )
            },
        )?;
        std::fs::create_dir_all(ledger_dir).map_err(|e| {
            format!(
                "Failed to create admission ledger directory {}: {e}",
                ledger_dir.display()
            )
        })?;
        SkillRegistry::reject_symlink_dir_components(ledger_dir)?;
        crate::session::checkpoint::validate_no_symlink_dir_and_ancestors(ledger_dir).map_err(
            |e| {
                format!(
                    "Admission ledger directory traverses symlink or non-directory {}: {e}",
                    ledger_dir.display()
                )
            },
        )?;
        let canonical_ledger_dir = std::fs::canonicalize(ledger_dir).map_err(|e| {
            format!(
                "Failed to canonicalize admission ledger directory {}: {e}",
                ledger_dir.display()
            )
        })?;
        if canonical_ledger_dir != expected_canonical_dir {
            return Err(format!(
                "Admission ledger directory {} escaped expected canonical base {}",
                canonical_ledger_dir.display(),
                expected_canonical_dir.display()
            ));
        }
        #[cfg(unix)]
        {
            use std::os::unix::fs::PermissionsExt;
            let _ = std::fs::set_permissions(ledger_dir, std::fs::Permissions::from_mode(0o700));
        }
        if let Ok(meta) = ledger_path.symlink_metadata() {
            if meta.file_type().is_symlink() {
                return Err(format!(
                    "Admission ledger target is a symlink: {}",
                    ledger_path.display()
                ));
            }
            if !meta.file_type().is_file() {
                return Err(format!(
                    "Admission ledger target is not a regular file: {}",
                    ledger_path.display()
                ));
            }
            if meta.permissions().readonly() {
                return Err(format!(
                    "Admission ledger target is read-only: {}",
                    ledger_path.display()
                ));
            }
        }
        let json = serde_json::to_string_pretty(self)
            .map_err(|e| format!("Failed to serialize admission ledger: {e}"))?;

        let temp_path = ledger_dir.join(format!(".admitted_ledger.tmp.{}", uuid::Uuid::new_v4()));
        let write_res = (|| -> std::io::Result<()> {
            let mut open_opts = std::fs::OpenOptions::new();
            open_opts.write(true).create_new(true);
            #[cfg(unix)]
            {
                use std::os::unix::fs::OpenOptionsExt;
                open_opts.custom_flags(libc::O_NOFOLLOW);
            }
            use std::io::Write;
            let mut file = open_opts.open(&temp_path)?;
            file.write_all(json.as_bytes())?;
            file.sync_all()?;
            crate::session::checkpoint::replace_atomically(&temp_path, &ledger_path)?;
            Ok(())
        })();

        if let Err(e) = write_res {
            let _ = std::fs::remove_file(&temp_path);
            return Err(format!(
                "Failed to save admission ledger to {}: {e}",
                ledger_path.display()
            ));
        }

        let post_meta = ledger_path.symlink_metadata().map_err(|e| {
            format!(
                "Failed to verify written admission ledger {}: {e}",
                ledger_path.display()
            )
        })?;
        if post_meta.file_type().is_symlink() || !post_meta.file_type().is_file() {
            return Err(format!(
                "Written admission ledger is not a regular file: {}",
                ledger_path.display()
            ));
        }
        let canonical_written = std::fs::canonicalize(&ledger_path).map_err(|e| {
            format!(
                "Failed to canonicalize written admission ledger {}: {e}",
                ledger_path.display()
            )
        })?;
        if canonical_written.parent() != Some(expected_canonical_dir.as_path()) {
            return Err(format!(
                "Written admission ledger {} escaped expected directory {}",
                canonical_written.display(),
                expected_canonical_dir.display()
            ));
        }
        Ok(())
    }
}

/// Validate that a skill name contains only safe alphanumeric characters and no path traversal sequences.
pub fn validate_skill_name(name: &str) -> Result<String, String> {
    if name.is_empty() {
        return Err("Skill name cannot be empty".to_string());
    }
    if name.starts_with('.')
        || name.contains("..")
        || name.contains('/')
        || name.contains('\\')
        || name.contains('\0')
    {
        return Err(format!(
            "Skill name contains invalid path traversal or special characters: '{name}'"
        ));
    }
    let safe_name: String = name
        .chars()
        .filter(|c| c.is_ascii_alphanumeric() || *c == '_' || *c == '-')
        .collect();
    if safe_name != name {
        return Err(format!(
            "Skill name '{name}' contains disallowed characters (only a-z, A-Z, 0-9, _, - permitted)"
        ));
    }
    Ok(safe_name)
}

impl Skill {
    /// Parse a skill from a markdown string with YAML frontmatter.
    ///
    /// Expected format:
    /// ```markdown
    /// ---
    /// name: commit
    /// description: Create a git commit
    /// tools: [bash, file_read]
    /// ---
    /// Create a git commit with the staged changes...
    /// ```
    pub fn from_markdown(source: &str) -> Result<Self, String> {
        let trimmed = source.trim_start();
        if !trimmed.starts_with("---") {
            return Err("Missing YAML frontmatter".to_string());
        }

        // Find the end of the frontmatter
        let after_open = &trimmed[3..];
        let Some(end_idx) = after_open.find("\n---") else {
            return Err("Unclosed YAML frontmatter".to_string());
        };

        let yaml_text = &after_open[..end_idx].trim();
        let content = after_open[end_idx + 4..].trim_start().to_string();

        let mut skill: Skill = serde_yaml::from_str(yaml_text)
            .map_err(|e| format!("Invalid YAML frontmatter: {e}"))?;
        skill.content = content;

        if skill.name.is_empty() {
            return Err("Skill name cannot be empty".to_string());
        }

        Ok(skill)
    }

    /// Load a skill from a file path.
    pub fn from_file(path: &Path) -> Result<Self, String> {
        let meta = path
            .symlink_metadata()
            .map_err(|e| format!("Failed to read metadata for {}: {e}", path.display()))?;
        if meta.file_type().is_symlink() {
            return Err(format!(
                "Skill file cannot be a symlink: {}",
                path.display()
            ));
        }
        if !meta.file_type().is_file() {
            return Err(format!(
                "Skill file must be a regular file: {}",
                path.display()
            ));
        }
        use std::io::Read;
        #[cfg(unix)]
        let file = {
            use std::os::unix::fs::OpenOptionsExt;
            std::fs::OpenOptions::new()
                .read(true)
                .custom_flags(libc::O_NOFOLLOW | libc::O_NONBLOCK)
                .open(path)
        };
        #[cfg(not(unix))]
        let file = std::fs::File::open(path);
        let file = file.map_err(|e| format!("Failed to open file: {e}"))?;
        if !file.metadata().map(|m| m.is_file()).unwrap_or(false) {
            return Err(format!(
                "Skill file must be a regular file: {}",
                path.display()
            ));
        }
        let mut source = String::new();
        file.take(1_048_576 + 1)
            .read_to_string(&mut source)
            .map_err(|e| format!("Failed to read file: {e}"))?;
        if source.len() > 1_048_576 {
            return Err(format!(
                "Skill file {} exceeds maximum size (1 MiB)",
                path.display()
            ));
        }
        let mut skill = Self::from_markdown(&source)?;
        skill.source = Some(path.to_path_buf());
        Ok(skill)
    }

    /// Format the trust header badge for this skill.
    pub fn trust_badge(&self) -> String {
        if (self.candidate || matches!(self.origin.as_deref(), Some("distilled" | "generated")))
            && !self.admitted
        {
            format!("[Skill: {} (CANDIDATE - Unadmitted)]", self.name)
        } else if self.verified {
            format!("[Skill: {}]", self.name)
        } else if self.candidate
            || self.admitted
            || matches!(self.origin.as_deref(), Some("distilled" | "generated"))
        {
            format!(
                "[Skill: {} (UNVERIFIED - Distilled from unverified execution trace)]",
                self.name
            )
        } else {
            // Hand-written user-authored skill: not distilled from execution traces
            format!("[Skill: {}]", self.name)
        }
    }

    /// Render the skill body with its trust gate badge applied.
    pub fn render_with_trust_gate(&self, arguments: &str) -> String {
        let content = self.render_content(arguments);
        format!("{}\n{}", self.trust_badge(), content)
    }

    /// Render the skill body for an invocation: `$ARGUMENTS` substituted
    /// when the template names it, otherwise arguments are appended (the
    /// Claude Code commands convention).
    pub fn render_content(&self, arguments: &str) -> String {
        let arguments = arguments.trim();
        if self.content.contains("$ARGUMENTS") {
            self.content.replace("$ARGUMENTS", arguments)
        } else if arguments.is_empty() {
            self.content.clone()
        } else {
            format!("{}\n\nArguments: {arguments}", self.content)
        }
    }
}

/// A skill or command file that was refused during discovery.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct RefusedSkill {
    pub name: String,
    pub path: PathBuf,
    pub reason: String,
}

/// Registry of discovered skills.
#[derive(Debug, Clone, Default, PartialEq)]
pub struct SkillRegistry {
    skills: HashMap<String, Skill>,
    refused: Vec<RefusedSkill>,
    load_errors: Vec<String>,
}

impl SkillRegistry {
    /// Create an empty registry.
    pub fn new() -> Self {
        Self::default()
    }

    /// Refused skills that failed admission or validation during discovery.
    pub fn refused(&self) -> &[RefusedSkill] {
        &self.refused
    }

    /// Fail-closed ledger or skill-store errors recorded during discovery.
    pub fn load_errors(&self) -> &[String] {
        &self.load_errors
    }

    /// Whether discovery encountered a corrupt or unreadable ledger/store error.
    pub fn has_load_error(&self) -> bool {
        !self.load_errors.is_empty()
    }

    fn poison_on_load_error(&mut self, err: String) -> String {
        self.skills.clear();
        self.load_errors.push(err.clone());
        err
    }

    /// Load a project skill directory fail-closed, returning `Err` if the
    /// operator's admission ledger or directory exists in a corrupt or unreadable state.
    pub fn load_dir(dir: &Path) -> Result<Self, String> {
        Self::load_dir_with_home(dir, None)
    }

    pub(crate) fn load_dir_with_home(
        dir: &Path,
        home_override: Option<&Path>,
    ) -> Result<Self, String> {
        let mut registry = Self::new();
        registry.try_discover_dir_with_home(dir, home_override)?;
        Ok(registry)
    }

    /// Load a user skill directory fail-closed, returning `Err` if an admission
    /// ledger or directory exists in a corrupt or unreadable state.
    pub fn load_user_dir(dir: &Path) -> Result<Self, String> {
        Self::load_user_dir_with_home(dir, None)
    }

    pub(crate) fn load_user_dir_with_home(
        dir: &Path,
        home_override: Option<&Path>,
    ) -> Result<Self, String> {
        let mut registry = Self::new();
        registry.try_discover_user_dir_with_home(dir, home_override)?;
        Ok(registry)
    }

    /// Discover skills in the given directory.
    ///
    /// Searches one level deep for `*.md` files. Only admitted skills
    /// are inserted into the active registry. On a corrupt or unreadable
    /// admission ledger, poisons the registry fail-closed (`load_errors`).
    pub fn discover_dir(&mut self, dir: &Path) {
        if let Err(e) = self.try_discover_dir(dir) {
            warn!(
                "Refusing to discover skills from {} (fail-closed): {e}",
                dir.display()
            );
        }
    }

    /// Fallible project-directory discovery: missing directory (`NotFound`) or
    /// missing ledger file (`NotFound`) succeeds with zero skills, whereas a
    /// corrupt, unreadable, or symlinked ledger/directory returns `Err`.
    pub fn try_discover_dir(&mut self, dir: &Path) -> Result<(), String> {
        self.try_discover_dir_with_home(dir, None)
    }

    pub(crate) fn try_discover_dir_with_home(
        &mut self,
        dir: &Path,
        home_override: Option<&Path>,
    ) -> Result<(), String> {
        match std::fs::symlink_metadata(dir) {
            Err(e) if e.kind() == std::io::ErrorKind::NotFound => {
                debug!("Skill directory does not exist: {}", dir.display());
                return Ok(());
            }
            Err(e) => {
                return Err(self.poison_on_load_error(format!(
                    "Cannot access skill directory {}: {e}",
                    dir.display()
                )));
            }
            Ok(meta) if meta.file_type().is_symlink() || !meta.is_dir() => {
                return Err(self.poison_on_load_error(format!(
                    "Skill directory is a symlink or non-directory: {}",
                    dir.display()
                )));
            }
            Ok(_) => {}
        }

        // The ledger is the operator's record under their home, never a file
        // shipped in the directory being judged (see `AdmissionLedger`).
        let ledger = match AdmissionLedger::load_from_dir_with_home(dir, home_override) {
            Ok(l) => l,
            Err(e) => {
                return Err(self.poison_on_load_error(e));
            }
        };
        if !AdmissionLedger::is_user_global_dir(dir)
            && dir
                .join(AdmissionLedger::FILE_NAME)
                .symlink_metadata()
                .is_ok()
        {
            warn!(
                "Ignoring {} shipped inside {}: admission records live under ~/.selfware/{} and are written only by `selfware skill admit`",
                AdmissionLedger::FILE_NAME,
                dir.display(),
                AdmissionLedger::ADMISSIONS_DIR
            );
        }

        let raw_entries = match std::fs::read_dir(dir) {
            Ok(e) => e,
            Err(e) => {
                return Err(self.poison_on_load_error(format!(
                    "Failed to read skill directory {}: {e}",
                    dir.display()
                )));
            }
        };

        let mut entries = Vec::new();
        for entry_res in raw_entries {
            match entry_res {
                Ok(entry) => entries.push(entry),
                Err(e) => {
                    return Err(self.poison_on_load_error(format!(
                        "Failed while reading skill directory {}: {e}",
                        dir.display()
                    )));
                }
            }
        }
        entries.sort_by_key(|e| e.path());
        for entry in entries {
            let path = entry.path();
            if path.extension().and_then(|s| s.to_str()) != Some("md") {
                continue;
            }

            match Skill::from_file(&path) {
                Ok(mut skill) => {
                    let file_name_str = path
                        .file_name()
                        .and_then(|f| f.to_str())
                        .unwrap_or_default();

                    let actual_hash =
                        format!("{:x}", sha2::Sha256::digest(skill.content.as_bytes()));

                    // Consult the operator's ledger by skill name OR file name
                    let ledger_entry = ledger.entries.get(&skill.name).or_else(|| {
                        ledger
                            .entries
                            .values()
                            .find(|e| !e.file_name.is_empty() && e.file_name == file_name_str)
                    });

                    if let Some(entry) = ledger_entry {
                        // This skill is registered in the ledger!
                        // Content hash verification:
                        if actual_hash != entry.content_hash {
                            warn!(
                                "Ignoring admitted skill '{}' in {}: content hash mismatch (expected {}, computed {}) — candidate tampered after admission",
                                skill.name,
                                path.display(),
                                entry.content_hash,
                                actual_hash
                            );
                            self.refused.push(RefusedSkill {
                                name: skill.name.clone(),
                                path: path.clone(),
                                reason: "content hash mismatch (file modified after admission)"
                                    .to_string(),
                            });
                            continue;
                        }

                        // Metadata hash verification:
                        if let Some(ref expected_meta_hash) = entry.metadata_hash {
                            let actual_meta_hash = compute_metadata_hash(
                                &skill.description,
                                &skill.tools,
                                skill.scope.as_deref(),
                                skill.origin.as_deref(),
                            );
                            if &actual_meta_hash != expected_meta_hash {
                                warn!(
                                    "Ignoring admitted skill '{}' in {}: metadata hash mismatch (expected {}, computed {}) — metadata tampered after admission",
                                    skill.name,
                                    path.display(),
                                    expected_meta_hash,
                                    actual_meta_hash
                                );
                                self.refused.push(RefusedSkill {
                                    name: skill.name.clone(),
                                    path: path.clone(),
                                    reason:
                                        "metadata hash mismatch (metadata tampered after admission)"
                                            .to_string(),
                                });
                                continue;
                            }
                        }

                        // Derive trust and provenance from the protected ledger record, NOT untrusted markdown
                        skill.candidate = true;
                        skill.admitted = true;
                        skill.verified = entry.verified;
                        if !entry.tools.is_empty() {
                            skill.tools = entry.tools.clone();
                        }
                        if entry.source_origin.is_some() {
                            skill.origin = entry.source_origin.clone();
                        }
                        if entry.scope.is_some() {
                            skill.scope = entry.scope.clone();
                        }
                    } else {
                        // Project discovery directory is the untrusted class:
                        // ANY skill or command in this directory without an entry in
                        // the operator's .admitted_ledger.json is rejected! A file cannot
                        // self-admit by setting or omitting frontmatter flags, and a
                        // checkout cannot self-admit by shipping a ledger (structural trust).
                        warn!(
                            "Ignoring unadmitted skill '{}' in {}: no entry in admission ledger",
                            skill.name,
                            path.display()
                        );
                        self.refused.push(RefusedSkill {
                            name: skill.name.clone(),
                            path: path.clone(),
                            reason: "missing from .admitted_ledger.json".to_string(),
                        });
                        continue;
                    }

                    // Precedence gate: generated/candidate skills cannot overwrite user-defined skills
                    let is_skill_candidate = skill.candidate
                        || skill.admitted
                        || matches!(skill.origin.as_deref(), Some("distilled" | "generated"));

                    if let Some(existing) = self.skills.get(&skill.name) {
                        let existing_is_user = !existing.candidate
                            && !existing.admitted
                            && !matches!(
                                existing.origin.as_deref(),
                                Some("distilled" | "generated")
                            );
                        if existing_is_user && is_skill_candidate {
                            warn!(
                                "Skill candidate '{}' in {} would overwrite user-defined skill; preserving user version",
                                skill.name,
                                path.display()
                            );
                            continue;
                        }
                    }

                    debug!("Discovered skill '{}' from {}", skill.name, path.display());
                    self.skills.insert(skill.name.clone(), skill);
                }
                Err(e) => {
                    warn!("Failed to load skill from {}: {e}", path.display());
                }
            }
        }
        Ok(())
    }

    /// Discover user-authored skills in the given directory (e.g. `~/.selfware/skills/`).
    ///
    /// User skills in home directories are trusted user tools and do not require an
    /// admission ledger, but any candidate or generated file claiming admission
    /// must still be verified against a ledger if present.
    pub fn discover_user_dir(&mut self, dir: &Path) {
        if let Err(e) = self.try_discover_user_dir(dir) {
            warn!(
                "Refusing to discover user skills from {} (fail-closed): {e}",
                dir.display()
            );
        }
    }

    /// Fallible user-directory discovery: fails closed (`Err`) if an admission
    /// ledger or directory exists on disk in a corrupt or unreadable state.
    pub fn try_discover_user_dir(&mut self, dir: &Path) -> Result<(), String> {
        self.try_discover_user_dir_with_home(dir, None)
    }

    pub(crate) fn try_discover_user_dir_with_home(
        &mut self,
        dir: &Path,
        home_override: Option<&Path>,
    ) -> Result<(), String> {
        match std::fs::symlink_metadata(dir) {
            Err(e) if e.kind() == std::io::ErrorKind::NotFound => {
                debug!("User skill directory does not exist: {}", dir.display());
                return Ok(());
            }
            Err(e) => {
                return Err(self.poison_on_load_error(format!(
                    "Cannot access user skill directory {}: {e}",
                    dir.display()
                )));
            }
            Ok(meta) if meta.file_type().is_symlink() || !meta.is_dir() => {
                return Err(self.poison_on_load_error(format!(
                    "User skill directory is a symlink or non-directory: {}",
                    dir.display()
                )));
            }
            Ok(_) => {}
        }

        let ledger = match AdmissionLedger::load_from_dir_with_home(dir, home_override) {
            Ok(l) => Some(l),
            Err(e) => {
                return Err(self.poison_on_load_error(e));
            }
        };

        let raw_entries = match std::fs::read_dir(dir) {
            Ok(e) => e,
            Err(e) => {
                return Err(self.poison_on_load_error(format!(
                    "Failed to read user skill directory {}: {e}",
                    dir.display()
                )));
            }
        };

        let mut entries = Vec::new();
        for entry_res in raw_entries {
            match entry_res {
                Ok(entry) => entries.push(entry),
                Err(e) => {
                    return Err(self.poison_on_load_error(format!(
                        "Failed while reading user skill directory {}: {e}",
                        dir.display()
                    )));
                }
            }
        }
        entries.sort_by_key(|e| e.path());
        for entry in entries {
            let path = entry.path();
            if path.extension().and_then(|s| s.to_str()) != Some("md") {
                continue;
            }

            match Skill::from_file(&path) {
                Ok(mut skill) => {
                    let file_name_str = path
                        .file_name()
                        .and_then(|f| f.to_str())
                        .unwrap_or_default();

                    // Consult ledger FIRST: check if file has known admission provenance
                    // even if markdown flags (candidate, origin, admitted) were stripped.
                    let ledger_entry = ledger.as_ref().and_then(|l| {
                        l.entries.get(&skill.name).or_else(|| {
                            l.entries
                                .values()
                                .find(|e| !e.file_name.is_empty() && e.file_name == file_name_str)
                        })
                    });

                    let is_candidate = ledger_entry.is_some()
                        || skill.candidate
                        || matches!(skill.origin.as_deref(), Some("distilled" | "generated"))
                        || skill.admitted;

                    if is_candidate {
                        if let Some(entry) = ledger_entry {
                            let actual_hash =
                                format!("{:x}", sha2::Sha256::digest(skill.content.as_bytes()));
                            if actual_hash != entry.content_hash {
                                warn!(
                                    "Ignoring admitted candidate skill '{}' in user dir {}: content hash mismatch",
                                    skill.name,
                                    path.display()
                                );
                                self.refused.push(RefusedSkill {
                                    name: skill.name.clone(),
                                    path: path.clone(),
                                    reason: "content hash mismatch".to_string(),
                                });
                                continue;
                            }

                            // Metadata hash verification:
                            if let Some(ref expected_meta_hash) = entry.metadata_hash {
                                let actual_meta_hash = compute_metadata_hash(
                                    &skill.description,
                                    &skill.tools,
                                    skill.scope.as_deref(),
                                    skill.origin.as_deref(),
                                );
                                if &actual_meta_hash != expected_meta_hash {
                                    warn!(
                                        "Ignoring admitted candidate skill '{}' in user dir {}: metadata hash mismatch (expected {}, computed {}) — metadata tampered after admission",
                                        skill.name,
                                        path.display(),
                                        expected_meta_hash,
                                        actual_meta_hash
                                    );
                                    self.refused.push(RefusedSkill {
                                        name: skill.name.clone(),
                                        path: path.clone(),
                                        reason:
                                            "metadata hash mismatch (metadata tampered after admission)"
                                                .to_string(),
                                    });
                                    continue;
                                }
                            }

                            skill.candidate = true;
                            skill.admitted = true;
                            skill.verified = entry.verified;
                            if !entry.tools.is_empty() {
                                skill.tools = entry.tools.clone();
                            }
                            if entry.source_origin.is_some() {
                                skill.origin = entry.source_origin.clone();
                            }
                            if entry.scope.is_some() {
                                skill.scope = entry.scope.clone();
                            }
                        } else {
                            warn!(
                                "Ignoring unadmitted candidate skill '{}' in user directory {}: no entry in admission ledger",
                                skill.name,
                                path.display()
                            );
                            self.refused.push(RefusedSkill {
                                name: skill.name.clone(),
                                path: path.clone(),
                                reason:
                                    "unadmitted candidate in user directory missing ledger entry"
                                        .to_string(),
                            });
                            continue;
                        }
                    } else {
                        // User-authored skill: trusted, not a machine candidate
                        skill.candidate = false;
                        skill.admitted = false;
                        skill.verified = false;
                    }

                    debug!(
                        "Discovered user skill '{}' from {}",
                        skill.name,
                        path.display()
                    );
                    self.skills.insert(skill.name.clone(), skill);
                }
                Err(e) => {
                    warn!("Failed to load user skill from {}: {e}", path.display());
                }
            }
        }
        Ok(())
    }

    /// Fallible discovery across standard user-global and project-local skill locations.
    /// Fails closed (`Err`) if any consulted admission ledger or skill directory is corrupt.
    pub fn try_discover() -> Result<Self, String> {
        let mut registry = Self::new();

        if let Some(home) = dirs::home_dir() {
            registry.try_discover_user_dir(&home.join(".selfware").join("skills"))?;
            registry.try_discover_user_dir(&home.join(".selfware").join("commands"))?;
        }

        if let Ok(cwd) = std::env::current_dir() {
            registry.try_discover_dir(&cwd.join(".selfware").join("skills"))?;
            registry.try_discover_dir(&cwd.join(".selfware").join("commands"))?;
        }

        Ok(registry)
    }

    /// Discover skills in the standard locations:
    /// - `~/.selfware/skills/` and `~/.selfware/commands/` (user-global)
    /// - `./.selfware/skills/` and `./.selfware/commands/` (project-local, gated by
    ///   the operator's ledger under `~/.selfware/skill-admissions/`)
    ///
    /// (`commands/` is the Claude-Code-parity alias — same markdown +
    /// frontmatter format, not a second template system.)
    pub fn discover() -> Self {
        let mut registry = Self::new();

        // User-global skills
        if let Some(home) = dirs::home_dir() {
            registry.discover_user_dir(&home.join(".selfware").join("skills"));
            registry.discover_user_dir(&home.join(".selfware").join("commands"));
        }

        // Project-local skills
        if let Ok(cwd) = std::env::current_dir() {
            registry.discover_dir(&cwd.join(".selfware").join("skills"));
            registry.discover_dir(&cwd.join(".selfware").join("commands"));
        }

        registry
    }

    /// Fallible check for skill or command `.md` files in `dir` lacking a valid
    /// admission ledger entry. Fails closed (`Err`) when the admission ledger on
    /// disk is corrupt or unreadable instead of defaulting to an empty ledger.
    pub fn try_detect_unadmitted_in_dir(dir: &Path) -> Result<Vec<PathBuf>, String> {
        Self::try_detect_unadmitted_in_dir_with_home(dir, None)
    }

    pub(crate) fn try_detect_unadmitted_in_dir_with_home(
        dir: &Path,
        home_override: Option<&Path>,
    ) -> Result<Vec<PathBuf>, String> {
        match std::fs::symlink_metadata(dir) {
            Err(e) if e.kind() == std::io::ErrorKind::NotFound => return Ok(Vec::new()),
            Err(e) => {
                return Err(format!(
                    "Cannot access skill directory {}: {e}",
                    dir.display()
                ))
            }
            Ok(meta) if meta.file_type().is_symlink() || !meta.is_dir() => {
                return Err(format!(
                    "Skill directory is a symlink or non-directory: {}",
                    dir.display()
                ));
            }
            Ok(_) => {}
        }

        let ledger = AdmissionLedger::load_from_dir_with_home(dir, home_override)?;
        let raw_entries = std::fs::read_dir(dir)
            .map_err(|e| format!("Failed to read skill directory {}: {e}", dir.display()))?;

        let mut entries = Vec::new();
        for entry_res in raw_entries {
            let entry = entry_res.map_err(|e| {
                format!(
                    "Failed while reading skill directory {}: {e}",
                    dir.display()
                )
            })?;
            entries.push(entry);
        }
        entries.sort_by_key(|e| e.path());

        let mut unadmitted = Vec::new();
        for entry in entries {
            let path = entry.path();
            if path.extension().and_then(|s| s.to_str()) != Some("md") {
                continue;
            }

            let file_name_str = path
                .file_name()
                .and_then(|f| f.to_str())
                .unwrap_or_default();

            if let Ok(skill) = Skill::from_file(&path) {
                let has_ledger_entry = ledger.entries.contains_key(&skill.name)
                    || ledger
                        .entries
                        .values()
                        .any(|e| !e.file_name.is_empty() && e.file_name == file_name_str);
                if !has_ledger_entry {
                    unadmitted.push(path);
                }
            } else {
                unadmitted.push(path);
            }
        }
        unadmitted.sort();
        Ok(unadmitted)
    }

    /// Detect any skill or command `.md` files in a project discovery directory that lack
    /// an admission ledger entry, returning their paths for actionable operator diagnostics.
    pub fn detect_unadmitted_in_dir(dir: &Path) -> Vec<PathBuf> {
        match Self::try_detect_unadmitted_in_dir(dir) {
            Ok(unadmitted) => unadmitted,
            Err(e) => {
                warn!(
                    "Admission ledger error while inspecting {} (treating all skill files as unadmitted): {e}",
                    dir.display()
                );
                let Ok(raw_entries) = std::fs::read_dir(dir) else {
                    return Vec::new();
                };
                let mut all_md: Vec<PathBuf> = raw_entries
                    .flatten()
                    .map(|entry| entry.path())
                    .filter(|p| p.extension().and_then(|s| s.to_str()) == Some("md"))
                    .collect();
                all_md.sort();
                all_md
            }
        }
    }

    /// Fallible candidate discovery: fails closed (`Err`) on unreadable/symlinked
    /// candidate directory or corrupt candidate markdown files.
    pub fn try_discover_candidates(candidates_dir: &Path) -> Result<Vec<Skill>, String> {
        match std::fs::symlink_metadata(candidates_dir) {
            Err(e) if e.kind() == std::io::ErrorKind::NotFound => return Ok(Vec::new()),
            Err(e) => {
                return Err(format!(
                    "Cannot access skill candidates directory {}: {e}",
                    candidates_dir.display()
                ))
            }
            Ok(meta) if meta.file_type().is_symlink() || !meta.is_dir() => {
                return Err(format!(
                    "Skill candidates directory is a symlink or non-directory: {}",
                    candidates_dir.display()
                ));
            }
            Ok(_) => {}
        }
        let raw_entries = std::fs::read_dir(candidates_dir).map_err(|e| {
            format!(
                "Failed to read skill candidates directory {}: {e}",
                candidates_dir.display()
            )
        })?;
        let mut entries = Vec::new();
        for entry_res in raw_entries {
            let entry = entry_res.map_err(|e| {
                format!(
                    "Failed while reading skill candidates directory {}: {e}",
                    candidates_dir.display()
                )
            })?;
            entries.push(entry);
        }
        entries.sort_by_key(|e| e.path());
        let mut candidates = Vec::new();
        for entry in entries {
            let path = entry.path();
            if path.extension().and_then(|s| s.to_str()) == Some("md") {
                let mut skill = Skill::from_file(&path)?;
                skill.candidate = true;
                candidates.push(skill);
            }
        }
        candidates.sort_by(|a, b| a.name.cmp(&b.name));
        Ok(candidates)
    }

    /// Discover unadmitted skill candidates in the candidate directory (e.g. `.selfware/skill-candidates/`).
    pub fn discover_candidates(candidates_dir: &Path) -> Vec<Skill> {
        let mut candidates = Vec::new();
        if !candidates_dir.is_dir() {
            return candidates;
        }
        let entries = match std::fs::read_dir(candidates_dir) {
            Ok(e) => e,
            Err(_) => return candidates,
        };
        let mut entries: Vec<_> = entries.flatten().collect();
        entries.sort_by_key(|e| e.path());
        for entry in entries {
            let path = entry.path();
            if path.extension().and_then(|s| s.to_str()) == Some("md") {
                if let Ok(mut skill) = Skill::from_file(&path) {
                    skill.candidate = true;
                    candidates.push(skill);
                }
            }
        }
        candidates.sort_by(|a, b| a.name.cmp(&b.name));
        candidates
    }

    /// Resolve `path` to a canonical path even when leaf/child components do not
    /// exist yet by canonicalizing the deepest existing ancestor (or following a
    /// dangling symlink via `read_link`) and re-appending the remaining lexical tail.
    fn resolve_deepest_existing_ancestor(path: &Path) -> Option<PathBuf> {
        Self::resolve_deepest_existing_ancestor_bounded(path, 0)
    }

    fn resolve_deepest_existing_ancestor_bounded(path: &Path, depth: usize) -> Option<PathBuf> {
        const MAX_SYMLINK_DEPTH: usize = 16;
        if depth >= MAX_SYMLINK_DEPTH {
            return None;
        }
        if let Ok(canon) = std::fs::canonicalize(path) {
            return Some(canon);
        }
        let mut cur = path.to_path_buf();
        let mut tail: Vec<std::ffi::OsString> = Vec::new();
        loop {
            if let Ok(mut canon) = std::fs::canonicalize(&cur) {
                for seg in tail.into_iter().rev() {
                    canon.push(seg);
                }
                return Some(canon);
            }
            if let Ok(meta) = std::fs::symlink_metadata(&cur) {
                if meta.file_type().is_symlink() {
                    if let Ok(link_target) = std::fs::read_link(&cur) {
                        let mut joined = if link_target.is_absolute() {
                            link_target
                        } else {
                            match cur.parent() {
                                Some(p) if !p.as_os_str().is_empty() => p.join(&link_target),
                                _ => link_target,
                            }
                        };
                        for seg in tail.into_iter().rev() {
                            joined.push(seg);
                        }
                        return Self::resolve_deepest_existing_ancestor_bounded(&joined, depth + 1)
                            .or(Some(joined));
                    }
                }
            }
            let name = cur.file_name()?.to_os_string();
            tail.push(name);
            let parent = cur.parent()?;
            if parent.as_os_str().is_empty() {
                if let Ok(mut cwd) = std::env::current_dir().and_then(std::fs::canonicalize) {
                    for seg in tail.into_iter().rev() {
                        cwd.push(seg);
                    }
                    return Some(cwd);
                }
                return None;
            }
            cur = parent.to_path_buf();
        }
    }

    /// Reject any symlink component along `dir` before directory creation.
    /// On macOS, permits only the SIP-protected root mount aliases `/var -> private/var`
    /// and `/tmp -> private/tmp` so system temporary directories remain usable.
    fn reject_symlink_dir_components(dir: &Path) -> Result<(), String> {
        let mut cur = PathBuf::new();
        for comp in dir.components() {
            cur.push(comp);
            if matches!(
                comp,
                std::path::Component::RootDir | std::path::Component::Prefix(_)
            ) {
                continue;
            }
            match std::fs::symlink_metadata(&cur) {
                Ok(meta) => {
                    if meta.file_type().is_symlink() {
                        #[cfg(target_os = "macos")]
                        {
                            let is_macos_root_alias = (cur == Path::new("/var")
                                && std::fs::read_link(&cur).ok().as_deref()
                                    == Some(Path::new("private/var")))
                                || (cur == Path::new("/tmp")
                                    && std::fs::read_link(&cur).ok().as_deref()
                                        == Some(Path::new("private/tmp")));
                            if is_macos_root_alias {
                                continue;
                            }
                        }
                        return Err(format!(
                            "Target skills directory traverses symlink component: {}",
                            cur.display()
                        ));
                    }
                    if !meta.is_dir() {
                        return Err(format!(
                            "Target skills directory component is not a directory: {}",
                            cur.display()
                        ));
                    }
                }
                Err(e) if e.kind() == std::io::ErrorKind::NotFound => {
                    break;
                }
                Err(e) => {
                    return Err(format!(
                        "Failed to inspect target skills directory component {}: {e}",
                        cur.display()
                    ));
                }
            }
        }
        Ok(())
    }

    /// Validate whether a path matches any denied pattern (credentials, git internals, killswitch, system dirs, or operator-configured denylist).
    /// Prevents plant-then-admit attacks from using sensitive directories or files as candidates or targets.
    fn is_admission_denied(path: &Path, extra_denied: Option<&[String]>) -> Option<String> {
        let path_str = path.to_string_lossy().replace('\\', "/");
        let canonical = Self::resolve_deepest_existing_ancestor(path);
        let canonical_str = canonical
            .as_ref()
            .map(|p| p.to_string_lossy().replace('\\', "/"));

        // Exclude allowed skill directories ONLY from the built-in default denylist;
        // operator-supplied `extra_denied` patterns are ALWAYS enforced verbatim.
        let mut denied: Vec<String> = crate::config::default_denied_paths()
            .into_iter()
            .filter(|pattern| {
                let pat_lower = pattern.to_ascii_lowercase();
                !pat_lower.contains(".selfware/skills")
                    && !pat_lower.contains(".selfware/skill-candidates")
            })
            .collect();
        if let Some(extras) = extra_denied {
            denied.extend(extras.iter().cloned());
        }
        let deny_opts = crate::safety::checker::DENIED_GLOB_MATCH_OPTIONS;
        for pattern in &denied {
            let pattern_glob = crate::safety::checker::to_glob_form(pattern);
            if let Ok(glob) = glob::Pattern::new(&pattern_glob) {
                if glob.matches_with(&path_str, deny_opts) {
                    return Some(pattern.clone());
                }
                if let Some(ref c_str) = canonical_str {
                    if glob.matches_with(c_str, deny_opts) {
                        return Some(pattern.clone());
                    }
                }
                if !pattern.contains('/') && !pattern.contains('\\') {
                    for comp in path
                        .components()
                        .chain(canonical.iter().flat_map(|p| p.components()))
                    {
                        if let std::path::Component::Normal(name) = comp {
                            if glob.matches_with(&name.to_string_lossy(), deny_opts) {
                                return Some(pattern.clone());
                            }
                        }
                    }
                } else if !pattern_glob.starts_with('/') && !pattern_glob.starts_with("**/") {
                    let rel_glob_str = format!("**/{}", pattern_glob.trim_start_matches("./"));
                    if let Ok(rel_glob) = glob::Pattern::new(&rel_glob_str) {
                        if rel_glob.matches_with(&path_str, deny_opts) {
                            return Some(pattern.clone());
                        }
                        if let Some(ref c_str) = canonical_str {
                            if rel_glob.matches_with(c_str, deny_opts) {
                                return Some(pattern.clone());
                            }
                        }
                    }
                }
            }
        }
        for comp in path
            .components()
            .chain(canonical.iter().flat_map(|p| p.components()))
        {
            if let std::path::Component::Normal(name) = comp {
                if name
                    .to_str()
                    .is_some_and(|s| s.eq_ignore_ascii_case(".git"))
                {
                    return Some(".git/**".to_string());
                }
            }
        }
        let path_lower = path_str.to_ascii_lowercase();
        let canonical_lower = canonical_str.as_ref().map(|s| s.to_ascii_lowercase());
        let sys_prefixes = ["/etc", "/private/etc", "/root", "/proc", "/sys", "/dev"];
        for prefix in sys_prefixes {
            if path_lower == prefix || path_lower.starts_with(&format!("{prefix}/")) {
                return Some(format!("{prefix}/**"));
            }
            if let Some(ref c_str) = canonical_lower {
                if c_str == prefix || c_str.starts_with(&format!("{prefix}/")) {
                    return Some(format!("{prefix}/**"));
                }
            }
        }
        None
    }

    /// Explicit admission gate: admit a candidate skill into the target active skills directory.
    pub fn admit_candidate(
        candidate_path: &Path,
        target_skills_dir: &Path,
    ) -> Result<Skill, String> {
        Self::admit_candidate_with_denied(candidate_path, target_skills_dir, None)
    }

    /// Explicit admission gate with operator-configured denied paths.
    pub fn admit_candidate_with_denied(
        candidate_path: &Path,
        target_skills_dir: &Path,
        extra_denied: Option<&[String]>,
    ) -> Result<Skill, String> {
        static ADMISSION_MUTEX: std::sync::Mutex<()> = std::sync::Mutex::new(());
        let _guard = ADMISSION_MUTEX.lock().unwrap_or_else(|e| e.into_inner());

        if crate::safety::killswitch::is_killswitch_active() {
            return Err("Killswitch is active: candidate admission blocked".to_string());
        }

        if let Some(pat) = Self::is_admission_denied(candidate_path, extra_denied) {
            return Err(format!("Candidate path matches denied pattern: {pat}"));
        }
        if let Some(pat) = Self::is_admission_denied(target_skills_dir, extra_denied) {
            return Err(format!(
                "Target skills directory matches denied pattern: {pat}"
            ));
        }
        Self::reject_symlink_dir_components(target_skills_dir)?;

        let mut skill = Skill::from_file(candidate_path)?;
        let safe_name = validate_skill_name(&skill.name)?;

        std::fs::create_dir_all(target_skills_dir)
            .map_err(|e| format!("Failed to create target skills dir: {e}"))?;

        let target_file = target_skills_dir.join(format!("{safe_name}.md"));
        if let Some(pat) = Self::is_admission_denied(&target_file, extra_denied) {
            return Err(format!("Target file matches denied pattern: {pat}"));
        }
        if !target_file.starts_with(target_skills_dir) {
            return Err(format!(
                "Destination path escapes skills directory: {}",
                target_file.display()
            ));
        }
        if let Ok(meta) = target_file.symlink_metadata() {
            if meta.file_type().is_symlink() {
                return Err(format!(
                    "Destination file is a symlink: {}",
                    target_file.display()
                ));
            }
        }

        let is_self_admission = target_file == candidate_path
            || std::fs::canonicalize(&target_file).ok()
                == std::fs::canonicalize(candidate_path).ok();
        let previous_file_content: Option<Vec<u8>> = if target_file.exists() {
            let existing = Skill::from_file(&target_file)?;
            let existing_is_user = !existing.candidate
                && !existing.admitted
                && !matches!(existing.origin.as_deref(), Some("distilled" | "generated"));
            if existing_is_user && !is_self_admission {
                return Err(format!(
                    "Cannot admit candidate '{}': shadows existing user skill",
                    safe_name
                ));
            }
            Some(
                crate::tools::file::read_to_string_capped(&target_file, 1_048_576)
                    .map(|s| s.into_bytes())
                    .map_err(|e| format!("Failed to backup existing skill file: {e}"))?,
            )
        } else {
            None
        };

        // 1. Validate and load ledger FIRST before any file modifications.
        // A corrupt or unreadable ledger fails fast, preserving existing file state untouched.
        let mut ledger = AdmissionLedger::load_from_dir(target_skills_dir)?;

        skill.name = safe_name.clone();
        skill.candidate = true;
        skill.admitted = true;
        skill.verified = false;
        let content_hash = format!("{:x}", sha2::Sha256::digest(skill.content.as_bytes()));
        skill.content_hash = Some(content_hash.clone());
        let metadata_hash = compute_metadata_hash(
            &skill.description,
            &skill.tools,
            skill.scope.as_deref(),
            skill.origin.as_deref(),
        );

        if !is_self_admission {
            // Format updated markdown frontmatter preserving all metadata (including scope & trace_ids)
            let mut frontmatter_map = serde_yaml::Mapping::new();
            frontmatter_map.insert(
                serde_yaml::Value::String("name".to_string()),
                serde_yaml::Value::String(skill.name.clone()),
            );
            frontmatter_map.insert(
                serde_yaml::Value::String("description".to_string()),
                serde_yaml::Value::String(skill.description.clone()),
            );
            if !skill.tools.is_empty() {
                let tools_val: Vec<serde_yaml::Value> = skill
                    .tools
                    .iter()
                    .map(|t| serde_yaml::Value::String(t.clone()))
                    .collect();
                frontmatter_map.insert(
                    serde_yaml::Value::String("tools".to_string()),
                    serde_yaml::Value::Sequence(tools_val),
                );
            }
            frontmatter_map.insert(
                serde_yaml::Value::String("verified".to_string()),
                serde_yaml::Value::Bool(skill.verified),
            );
            frontmatter_map.insert(
                serde_yaml::Value::String("candidate".to_string()),
                serde_yaml::Value::Bool(true),
            );
            frontmatter_map.insert(
                serde_yaml::Value::String("admitted".to_string()),
                serde_yaml::Value::Bool(true),
            );
            if let Some(ref orig) = skill.origin {
                frontmatter_map.insert(
                    serde_yaml::Value::String("origin".to_string()),
                    serde_yaml::Value::String(orig.clone()),
                );
            }
            if let Some(ref sc) = skill.scope {
                frontmatter_map.insert(
                    serde_yaml::Value::String("scope".to_string()),
                    serde_yaml::Value::String(sc.clone()),
                );
            }
            if !skill.trace_ids.is_empty() {
                let trace_val: Vec<serde_yaml::Value> = skill
                    .trace_ids
                    .iter()
                    .map(|t| serde_yaml::Value::String(t.clone()))
                    .collect();
                frontmatter_map.insert(
                    serde_yaml::Value::String("trace_ids".to_string()),
                    serde_yaml::Value::Sequence(trace_val),
                );
            }
            if let Some(ref ch) = skill.content_hash {
                frontmatter_map.insert(
                    serde_yaml::Value::String("content_hash".to_string()),
                    serde_yaml::Value::String(ch.clone()),
                );
            }

            let yaml = serde_yaml::to_string(&frontmatter_map)
                .map_err(|e| format!("Failed to serialize admitted frontmatter: {e}"))?;
            let rendered = format!("---\n{}---\n\n{}", yaml, skill.content);

            // 2. Stage candidate file write via temporary file + atomic rename
            let temp_file_path =
                target_skills_dir.join(format!(".{safe_name}.md.tmp.{}", uuid::Uuid::new_v4()));
            let write_res = (|| -> std::io::Result<()> {
                let mut open_opts = std::fs::OpenOptions::new();
                open_opts.write(true).create_new(true);
                #[cfg(unix)]
                {
                    use std::os::unix::fs::OpenOptionsExt;
                    open_opts.custom_flags(libc::O_NOFOLLOW);
                }
                use std::io::Write;
                let mut file = open_opts.open(&temp_file_path)?;
                file.write_all(rendered.as_bytes())?;
                file.sync_all()?;
                crate::session::checkpoint::replace_atomically(&temp_file_path, &target_file)?;
                Ok(())
            })();

            if let Err(e) = write_res {
                let _ = std::fs::remove_file(&temp_file_path);
                return Err(format!("Failed to stage admitted skill file: {e}"));
            }
        }

        // 3. Update and persist external admission ledger
        let now = std::time::SystemTime::now()
            .duration_since(std::time::UNIX_EPOCH)
            .unwrap_or_default()
            .as_secs();
        let file_name = format!("{safe_name}.md");
        ledger.entries.insert(
            safe_name.clone(),
            AdmittedSkillEntry {
                name: safe_name.clone(),
                file_name,
                content_hash: content_hash.clone(),
                metadata_hash: Some(metadata_hash),
                admitted_at: now,
                source_origin: skill.origin.clone(),
                verified: skill.verified,
                tools: skill.tools.clone(),
                scope: skill.scope.clone(),
            },
        );

        if let Err(e) = ledger.save_to_dir(target_skills_dir) {
            // TRANSACTIONAL ROLLBACK: restore previous file content (or delete if newly created)
            let rollback_err = match previous_file_content {
                Some(prev_bytes) => {
                    let rb_tmp = target_skills_dir
                        .join(format!(".{safe_name}.md.rollback.{}", uuid::Uuid::new_v4()));
                    let res = (|| -> std::io::Result<()> {
                        let mut open_opts = std::fs::OpenOptions::new();
                        open_opts.write(true).create_new(true);
                        #[cfg(unix)]
                        {
                            use std::os::unix::fs::OpenOptionsExt;
                            open_opts.custom_flags(libc::O_NOFOLLOW);
                        }
                        use std::io::Write;
                        let mut file = open_opts.open(&rb_tmp)?;
                        file.write_all(&prev_bytes)?;
                        file.sync_all()?;
                        crate::session::checkpoint::replace_atomically(&rb_tmp, &target_file)?;
                        Ok(())
                    })();
                    if res.is_err() {
                        let _ = std::fs::remove_file(&rb_tmp);
                    }
                    res.err()
                }
                None => std::fs::remove_file(&target_file).err(),
            };
            if let Some(r_err) = rollback_err {
                return Err(format!(
                    "Failed to persist admission ledger: {e}; ROLLBACK FAILED: {r_err}"
                ));
            }
            return Err(format!(
                "Failed to persist admission ledger: {e} (previous skill version preserved)"
            ));
        }

        skill.source = Some(target_file);
        Ok(skill)
    }

    /// Get a skill by name. If the killswitch is active or a ledger load error poisoned
    /// discovery, all skills are blocked.
    pub fn get(&self, name: &str) -> Option<&Skill> {
        if crate::safety::killswitch::is_killswitch_active() {
            warn!("Killswitch active; blocking skill retrieval for '{name}'");
            return None;
        }
        if !self.load_errors.is_empty() {
            warn!("Skill registry poisoned by ledger/store load error; blocking '{name}'");
            return None;
        }
        self.skills.get(name)
    }

    /// Return all discovered skills, sorted by name.
    pub fn list(&self) -> Vec<&Skill> {
        if !self.load_errors.is_empty() {
            return Vec::new();
        }
        let mut skills: Vec<_> = self.skills.values().collect();
        skills.sort_by_key(|s| &s.name);
        skills
    }

    /// Wrap a task string with the named skill's instructions, for headless
    /// `run --skill`. Returns `None` when the skill is unknown.
    pub fn wrap_task_with_skill(&self, task: &str, skill_name: &str) -> Option<String> {
        self.get(skill_name)
            .map(|skill| format!("{}\n\n[Task]\n{}", skill.render_with_trust_gate(""), task))
    }

    /// Number of discovered skills.
    pub fn len(&self) -> usize {
        if !self.load_errors.is_empty() {
            return 0;
        }
        self.skills.len()
    }

    /// Whether the registry is empty.
    pub fn is_empty(&self) -> bool {
        self.len() == 0
    }
}

#[cfg(test)]
#[path = "../../tests/unit/skills/mod_test.rs"]
mod tests;

#[cfg(test)]
mod corrupt_ledger_fail_closed_tests {
    use super::*;

    #[test]
    fn corrupt_or_schema_invalid_skill_ledger_returns_err_instead_of_empty_registry() {
        let tmp = tempfile::tempdir().unwrap();
        let home = tmp.path().join("home");
        let project_skills = tmp.path().join("project_skills");
        let user_skills = tmp.path().join("user_skills");
        std::fs::create_dir_all(&home).unwrap();
        std::fs::create_dir_all(&project_skills).unwrap();
        std::fs::create_dir_all(&user_skills).unwrap();

        std::fs::write(
            user_skills.join("helper.md"),
            "---\nname: helper\ndescription: User helper\n---\nHelp nicely.\n",
        )
        .unwrap();

        // 1. Missing ledger file (`NotFound`) cleanly initializes empty ledger / loads user skills.
        let missing_ledger =
            AdmissionLedger::load_from_dir_with_home(&project_skills, Some(&home)).unwrap();
        assert!(missing_ledger.entries.is_empty());
        let clean_project_reg =
            SkillRegistry::load_dir_with_home(&project_skills, Some(&home)).unwrap();
        assert!(clean_project_reg.is_empty());
        assert!(!clean_project_reg.has_load_error());
        let clean_user_reg =
            SkillRegistry::load_user_dir_with_home(&user_skills, Some(&home)).unwrap();
        assert_eq!(clean_user_reg.len(), 1);

        // 2. Every corrupt/schema-invalid/integrity-broken `.admitted_ledger.json` MUST return `Err`
        //    (NEVER `Ok(empty)`), and MUST NOT wipe or overwrite the corrupt file on disk!
        let (project_ledger_path, _) =
            AdmissionLedger::ledger_path_and_base_with_home(&project_skills, Some(&home)).unwrap();
        std::fs::create_dir_all(project_ledger_path.parent().unwrap()).unwrap();

        let valid_hash = "a".repeat(64);
        let corrupt_payloads = [
            "",
            "{corrupt",
            "{}",
            r#"{"unknown_field": {}}"#,
            r#"{"entries": {}, "extra": true}"#,
            &format!(
                r#"{{"entries": {{"mismatch_key": {{"name": "other_name", "content_hash": "{valid_hash}", "admitted_at": 1}}}}}}"#
            ),
            r#"{"entries": {"bad_hash": {"name": "bad_hash", "content_hash": "not-hex", "admitted_at": 1}}}"#,
            &format!(
                r#"{{"entries": {{"bad_meta": {{"name": "bad_meta", "content_hash": "{valid_hash}", "metadata_hash": "short", "admitted_at": 1}}}}}}"#
            ),
            &format!(
                r#"{{"entries": {{"bad_file": {{"name": "bad_file", "file_name": "../evil.md", "content_hash": "{valid_hash}", "admitted_at": 1}}}}}}"#
            ),
        ];

        for payload in corrupt_payloads {
            std::fs::write(&project_ledger_path, payload).unwrap();

            assert!(
                AdmissionLedger::load_from_path(&project_ledger_path).is_err(),
                "load_from_path must fail closed on corrupt payload: {payload}"
            );
            assert!(
                AdmissionLedger::load_from_dir_with_home(&project_skills, Some(&home)).is_err(),
                "load_from_dir_with_home must fail closed on corrupt payload: {payload}"
            );
            assert!(
                SkillRegistry::load_dir_with_home(&project_skills, Some(&home)).is_err(),
                "SkillRegistry::load_dir_with_home must return Err on corrupt payload: {payload}"
            );
            assert!(
                SkillRegistry::try_detect_unadmitted_in_dir_with_home(&project_skills, Some(&home))
                    .is_err(),
                "try_detect_unadmitted_in_dir must return Err on corrupt payload: {payload}"
            );

            // A pre-populated registry must ALSO fail closed and poison previously loaded skills
            // when a subsequent `try_discover_dir_with_home` encounters a corrupt ledger.
            let mut combined =
                SkillRegistry::load_user_dir_with_home(&user_skills, Some(&home)).unwrap();
            assert_eq!(combined.len(), 1);
            assert!(combined
                .try_discover_dir_with_home(&project_skills, Some(&home))
                .is_err());
            assert!(combined.has_load_error());
            assert!(combined.is_empty());
            assert!(combined.get("helper").is_none());

            // Corrupt file on disk must remain untouched (never wiped or reset).
            assert_eq!(
                std::fs::read_to_string(&project_ledger_path).unwrap(),
                payload,
                "corrupt ledger must never be wiped or reset"
            );
        }

        // 3. Corrupt user-dir ledger ALSO returns `Err` instead of loading user skills with an empty ledger.
        let (user_ledger_path, _) =
            AdmissionLedger::ledger_path_and_base_with_home(&user_skills, Some(&home)).unwrap();
        std::fs::create_dir_all(user_ledger_path.parent().unwrap()).unwrap();
        std::fs::write(&user_ledger_path, r#"{"corrupt_schema": 1}"#).unwrap();
        assert!(SkillRegistry::load_user_dir_with_home(&user_skills, Some(&home)).is_err());
    }
}

#[cfg(all(test, unix))]
mod slice10_admission_ledger_symlink_tests {
    use super::*;
    use std::os::unix::fs::symlink;

    #[test]
    fn admission_ledger_save_to_dir_rejects_symlinked_selfware_and_admissions_ancestors() {
        let tmp = tempfile::tempdir().unwrap();
        let skills_dir = tmp.path().join("project_skills");
        let outside = tmp.path().join("outside");
        std::fs::create_dir_all(&skills_dir).unwrap();
        std::fs::create_dir_all(&outside).unwrap();

        let ledger = AdmissionLedger::default();

        // 1. Symlinked `<home>/.selfware` -> refused BEFORE `create_dir_all` creates `outside/skill-admissions`!
        let home_sym_sw = tmp.path().join("home_sym_sw");
        std::fs::create_dir_all(&home_sym_sw).unwrap();
        symlink(&outside, home_sym_sw.join(".selfware")).unwrap();

        let err1 = ledger
            .save_to_dir_with_home(&skills_dir, Some(&home_sym_sw))
            .expect_err("symlinked .selfware must refuse AdmissionLedger::save_to_dir");
        assert!(err1.to_ascii_lowercase().contains("symlink"), "{err1}");
        assert!(
            !outside.join(AdmissionLedger::ADMISSIONS_DIR).exists(),
            "create_dir_all must not follow symlinked .selfware into outside"
        );

        // 2. Symlinked `<home>/.selfware/skill-admissions` -> refused BEFORE creating `<hash>` subdir!
        let home_sym_adm = tmp.path().join("home_sym_adm");
        std::fs::create_dir_all(home_sym_adm.join(".selfware")).unwrap();
        symlink(
            &outside,
            home_sym_adm
                .join(".selfware")
                .join(AdmissionLedger::ADMISSIONS_DIR),
        )
        .unwrap();

        let err2 = ledger
            .save_to_dir_with_home(&skills_dir, Some(&home_sym_adm))
            .expect_err("symlinked skill-admissions must refuse AdmissionLedger::save_to_dir");
        assert!(err2.to_ascii_lowercase().contains("symlink"), "{err2}");
        assert!(
            std::fs::read_dir(&outside).unwrap().next().is_none(),
            "outside directory must remain completely untouched"
        );

        // 3. Real `<home>` succeeds and writes confined regular file.
        let home_real = tmp.path().join("home_real");
        std::fs::create_dir_all(&home_real).unwrap();
        ledger
            .save_to_dir_with_home(&skills_dir, Some(&home_real))
            .expect("real home directory must persist admission ledger cleanly");
    }
}
