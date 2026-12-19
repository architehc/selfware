//! Deterministic Personal Preference Memory (`manage_local_memory_and_prefs`, Tool 25).
//!
//! Manages an explicit, closed-set personal preference store sealed at rest inside
//! `<vault_root>/prefs/user_prefs_v1.enc` using `EncryptedVault`'s hardware-backed
//! AES-256-GCM key (`O_NOFOLLOW`, crash-atomic writes, `0 B` cloud egress).
//!
//! Security and honesty guarantees:
//! - **Closed 8-key schema**: `units`, `currency`, `locale` (alias `lang`), `theme`,
//!   `accent_hex`, `quiet_hours`, `thermal_policy`, and `default_coder_target`.
//!   Unknown keys, header delimiters (`[`, `]`, `|`, `,`, `=`), invisible Unicode,
//!   and `<UNTRUSTED_*>` injection tokens are rejected fail-closed.
//! - **Zero silent mutation**: `get` and `list` take `&self` and never touch disk;
//!   `set` and `reset` return a structured [`PrefMutationReceipt`] with exact
//!   before/after values and revision counter.
//! - **Supremacy invariants**: `thermal_policy = "performance"` NEVER overrides hard
//!   critical thermal protection (`thermal_level >= 3`), and
//!   `default_coder_target = "paired_lan"` NEVER overrides
//!   [`PrivacyMode::SovereignDeviceOnly`].

use std::cell::RefCell;
use std::collections::{BTreeMap, HashMap, HashSet};
use std::fs::{File, OpenOptions};
use std::path::PathBuf;
use std::sync::{Arc, Mutex, MutexGuard, OnceLock};

use serde::{Deserialize, Serialize};
use sha2::{Digest, Sha256};
use thiserror::Error;
use zeroize::Zeroizing;

use crate::ed25519_mesh::ct_eq;
use crate::micro_app::{check_safe_text_for_runtime, validate_hex_color};
use crate::privacy::PrivacyMode;
use crate::vault::{
    atomic_write_file_confined, confined_path_exists, ensure_private_dir_confined,
    read_regular_file_confined, verify_confined_path_no_symlinks, EncryptedVault, VaultError,
};
use crate::voice_router::UserPreferenceTag;

const MAX_PREFS_CAS_RETRIES: usize = 8;

thread_local! {
    static HELD_PREFS_LOCK_PATHS: RefCell<HashSet<PathBuf>> = RefCell::new(HashSet::new());
}

fn prefs_process_lock_table() -> &'static Mutex<HashMap<PathBuf, Arc<Mutex<()>>>> {
    static TABLE: OnceLock<Mutex<HashMap<PathBuf, Arc<Mutex<()>>>>> = OnceLock::new();
    TABLE.get_or_init(|| Mutex::new(HashMap::new()))
}

struct PrefsStoreLockGuard {
    key_path: PathBuf,
    is_outermost: bool,
    file: Option<File>,
    _mem_guard: Option<MutexGuard<'static, ()>>,
}

impl Drop for PrefsStoreLockGuard {
    fn drop(&mut self) {
        #[cfg(unix)]
        if let Some(ref f) = self.file {
            use std::os::fd::AsRawFd;
            // SAFETY: `f` is a live open lockfile descriptor exclusively locked by this guard.
            unsafe {
                let _ = libc::flock(f.as_raw_fd(), libc::LOCK_UN);
            }
        }
        self.file = None;
        self._mem_guard = None;
        if self.is_outermost {
            HELD_PREFS_LOCK_PATHS.with(|held| {
                held.borrow_mut().remove(&self.key_path);
            });
        }
    }
}

fn acquire_prefs_flock_exclusive(
    vault: &EncryptedVault,
) -> Result<PrefsStoreLockGuard, UserPrefsError> {
    let vault_root = vault.root_dir();
    let prefs_dir = vault_root.join("prefs");
    ensure_private_dir_confined(vault_root, &prefs_dir)?;
    let raw_lock_path = prefs_dir.join(".user_prefs.lock");
    verify_confined_path_no_symlinks(vault_root, &raw_lock_path, true)?;
    let key_path = std::fs::canonicalize(&prefs_dir)
        .unwrap_or(prefs_dir)
        .join(".user_prefs.lock");

    let already_held = HELD_PREFS_LOCK_PATHS.with(|held| held.borrow().contains(&key_path));
    if already_held {
        return Ok(PrefsStoreLockGuard {
            key_path,
            is_outermost: false,
            file: None,
            _mem_guard: None,
        });
    }

    let arc_mu = {
        let mut map = prefs_process_lock_table()
            .lock()
            .unwrap_or_else(|e| e.into_inner());
        Arc::clone(
            map.entry(key_path.clone())
                .or_insert_with(|| Arc::new(Mutex::new(()))),
        )
    };
    let raw_mem_guard = arc_mu.lock().unwrap_or_else(|e| e.into_inner());
    // SAFETY: `arc_mu` lives inside `'static` `prefs_process_lock_table` and is never dropped,
    // and `_mem_guard` is dropped before `PrefsStoreLockGuard::drop` returns.
    let static_mem_guard: MutexGuard<'static, ()> = unsafe {
        std::mem::transmute::<MutexGuard<'_, ()>, MutexGuard<'static, ()>>(raw_mem_guard)
    };

    let mut opts = OpenOptions::new();
    opts.read(true).write(true).create(true);
    #[cfg(unix)]
    {
        use std::os::unix::fs::OpenOptionsExt;
        opts.mode(0o600)
            .custom_flags(libc::O_CLOEXEC | libc::O_NOFOLLOW);
    }
    let file = opts.open(&raw_lock_path).map_err(|e| VaultError::Io {
        path: raw_lock_path.display().to_string(),
        reason: format!("failed opening user_prefs advisory lockfile: {e}"),
    })?;

    #[cfg(unix)]
    {
        use std::os::fd::AsRawFd;
        loop {
            // SAFETY: `file` owns a live open descriptor.
            let r = unsafe { libc::flock(file.as_raw_fd(), libc::LOCK_EX) };
            if r == 0 {
                break;
            }
            let err = std::io::Error::last_os_error();
            if err.kind() == std::io::ErrorKind::Interrupted {
                continue;
            }
            return Err(UserPrefsError::Vault(VaultError::Io {
                path: raw_lock_path.display().to_string(),
                reason: format!("flock(LOCK_EX) failed on user_prefs lockfile: {err}"),
            }));
        }
    }

    HELD_PREFS_LOCK_PATHS.with(|held| {
        held.borrow_mut().insert(key_path.clone());
    });

    Ok(PrefsStoreLockGuard {
        key_path,
        is_outermost: true,
        file: Some(file),
        _mem_guard: Some(static_mem_guard),
    })
}

#[derive(Debug, Clone)]
struct PrefsCasToken {
    expected_revision: u64,
    expected_raw_sha256: Option<[u8; 32]>,
}

/// AES-256-GCM Associated Authenticated Data label binding `user_prefs_v1.enc`.
pub const USER_PREFS_AAD: &str = "selfware-mobile:v1:user-prefs";

/// Encrypted preference filename persisted under `<vault_root>/prefs/`.
pub const USER_PREFS_FILENAME: &str = "user_prefs_v1.enc";

/// Schema version of [`UserPreferences`] persisted inside `user_prefs_v1.enc`.
pub const USER_PREFS_SCHEMA_VERSION: u32 = 1;

const fn default_schema_v1() -> u32 {
    USER_PREFS_SCHEMA_VERSION
}

/// Closed set of the 8 supported canonical preference keys.
pub const USER_PREFS_ALLOWED_KEYS: &[&str; 8] = &[
    "units",
    "currency",
    "locale",
    "theme",
    "accent_hex",
    "quiet_hours",
    "thermal_policy",
    "default_coder_target",
];

/// Allowlisted ISO-4217 currency codes accepted for the `currency` preference.
pub const USER_PREFS_ALLOWED_CURRENCIES: &[&str; 18] = &[
    "USD", "EUR", "GBP", "CHF", "CZK", "JPY", "CAD", "AUD", "PLN", "SEK", "NOK", "DKK", "BAM",
    "BRL", "INR", "KRW", "SGD", "MXN",
];

/// Allowlisted ISO-639-1 language/locale codes accepted for the `locale` (`lang`) preference.
pub const USER_PREFS_ALLOWED_LOCALES: &[&str; 12] = &[
    "en", "es", "de", "fr", "cs", "ja", "pt", "it", "nl", "pl", "ko", "zh",
];

/// Typed errors returned by [`UserPreferencesStore`] and [`validate_pref_key_value`].
#[derive(Debug, Error)]
pub enum UserPrefsError {
    /// Requested preference key is outside the closed 8-key schema.
    #[error("unknown preference key '{key}': allowed keys are {}", USER_PREFS_ALLOWED_KEYS.join(", "))]
    UnknownKey {
        /// The rejected key string.
        key: String,
    },
    /// Preference value failed strict schema or range validation.
    #[error("invalid value '{value}' for preference '{key}': {reason}")]
    InvalidValue {
        /// Canonical preference key.
        key: String,
        /// Rejected value string.
        value: String,
        /// Detailed validation reason.
        reason: String,
    },
    /// Input contained header delimiters, control/BiDi characters, or unsafe payloads.
    #[error("unsafe preference input in '{field}': {reason}")]
    UnsafeInput {
        /// Input field name.
        field: String,
        /// Security violation detail.
        reason: String,
    },
    /// Underlying encrypted vault persistence error.
    #[error("vault preference storage error: {0}")]
    Vault(#[from] VaultError),
    /// Compare-and-swap conflict detected when concurrent preference writers collided.
    #[error("preference store CAS conflict: {reason}")]
    CasConflict {
        /// Diagnostic detail.
        reason: String,
    },
    /// JSON codec error while serializing or deserializing preferences.
    #[error("preference JSON codec error: {0}")]
    Json(#[from] serde_json::Error),
}

fn default_units() -> String {
    "metric".to_string()
}

fn default_currency() -> String {
    "USD".to_string()
}

fn default_locale() -> String {
    "en".to_string()
}

fn default_theme() -> String {
    "dark".to_string()
}

fn default_quiet_hours() -> String {
    "off".to_string()
}

fn default_thermal_policy() -> String {
    "balanced".to_string()
}

fn default_coder_target() -> String {
    "tier2_lfm3".to_string()
}

/// Persisted deterministic personal preference state.
#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
pub struct UserPreferences {
    /// Preference store schema version (`1`).
    #[serde(default = "default_schema_v1")]
    pub schema_version: u32,
    /// Measurement system (`"metric"` or `"imperial"`).
    #[serde(default = "default_units")]
    pub units: String,
    /// Preferred ISO-4217 display/default currency (e.g., `"USD"`, `"EUR"`, `"CZK"`).
    #[serde(default = "default_currency")]
    pub currency: String,
    /// Preferred ISO-639-1 language/locale (`"en"`, `"de"`, `"cs"`, ...).
    #[serde(default = "default_locale")]
    pub locale: String,
    /// UI theme polarity (`"dark"`, `"light"`, or `"hc"`).
    #[serde(default = "default_theme")]
    pub theme: String,
    /// Optional RGB hex accent override (`^#[0-9A-Fa-f]{6}$`), or `None` when `"none"`.
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub accent_hex: Option<String>,
    /// Local 24-hour quiet-hours window (`"HH:MM-HH:MM"`) or `"off"`.
    #[serde(default = "default_quiet_hours")]
    pub quiet_hours: String,
    /// Thermal scheduling preference (`"balanced"`, `"cool_first"`, or `"performance"`).
    /// Note: `"performance"` NEVER overrides critical `thermal_level >= 3` protection.
    #[serde(default = "default_thermal_policy")]
    pub thermal_policy: String,
    /// Preferred code-delegation backend (`"tier2_lfm3"` or `"paired_lan"`).
    /// Note: `"paired_lan"` NEVER overrides [`PrivacyMode::SovereignDeviceOnly`].
    #[serde(default = "default_coder_target")]
    pub default_coder_target: String,
    /// Monotonically increasing mutation revision counter.
    #[serde(default)]
    pub revision: u64,
}

impl Default for UserPreferences {
    fn default() -> Self {
        Self {
            schema_version: USER_PREFS_SCHEMA_VERSION,
            units: default_units(),
            currency: default_currency(),
            locale: default_locale(),
            theme: default_theme(),
            accent_hex: None,
            quiet_hours: default_quiet_hours(),
            thermal_policy: default_thermal_policy(),
            default_coder_target: default_coder_target(),
            revision: 0,
        }
    }
}

impl UserPreferences {
    /// Project preferences into the compact FunctionGemma [`UserPreferenceTag`].
    pub fn to_prompt_tag(&self) -> UserPreferenceTag {
        UserPreferenceTag {
            units: self.units.clone(),
            currency: self.currency.clone(),
            theme: self.theme.clone(),
            lang: self.locale.clone(),
        }
    }

    /// Format the compact v4.5 `pref=` wire string (`"<units>,<CUR>,<theme>,<locale>"`).
    pub fn to_compact_wire_tag(&self) -> String {
        format!(
            "{},{},{},{}",
            self.units, self.currency, self.theme, self.locale
        )
    }

    /// Return whether `thermal_policy` permits heavy workloads at `thermal_level`,
    /// enforcing the supremacy invariant that critical `thermal_level >= 3` is NEVER overridden.
    pub fn allows_heavy_workload_at_thermal(&self, thermal_level: u8) -> bool {
        if thermal_level >= 3 {
            return false;
        }
        match self.thermal_policy.as_str() {
            "cool_first" => thermal_level == 0,
            "performance" => thermal_level <= 2,
            _ => thermal_level <= 1,
        }
    }

    /// Resolve the effective coder delegation target under `privacy_mode`, enforcing the
    /// supremacy invariant that [`PrivacyMode::SovereignDeviceOnly`] NEVER routes to `paired_lan`.
    pub fn effective_coder_target(&self, privacy_mode: PrivacyMode) -> &'static str {
        if privacy_mode == PrivacyMode::SovereignDeviceOnly {
            return "tier2_lfm3";
        }
        if self.default_coder_target == "paired_lan" {
            "paired_lan"
        } else {
            "tier2_lfm3"
        }
    }

    /// Validate all fields on a deserialized [`UserPreferences`] snapshot.
    pub fn validate_all(&self) -> Result<(), UserPrefsError> {
        if self.schema_version == 0 {
            return Err(VaultError::TamperDetected {
                artifact: USER_PREFS_FILENAME.to_string(),
                reason: "user preferences schema_version must be >= 1".to_string(),
            }
            .into());
        }
        if self.schema_version > USER_PREFS_SCHEMA_VERSION {
            return Err(VaultError::DowngradeUnsupported {
                artifact: USER_PREFS_FILENAME.to_string(),
                found_version: self.schema_version,
                max_supported: USER_PREFS_SCHEMA_VERSION,
            }
            .into());
        }
        validate_pref_key_value("units", &self.units)?;
        validate_pref_key_value("currency", &self.currency)?;
        validate_pref_key_value("locale", &self.locale)?;
        validate_pref_key_value("theme", &self.theme)?;
        if let Some(hex) = &self.accent_hex {
            validate_pref_key_value("accent_hex", hex)?;
        }
        validate_pref_key_value("quiet_hours", &self.quiet_hours)?;
        validate_pref_key_value("thermal_policy", &self.thermal_policy)?;
        validate_pref_key_value("default_coder_target", &self.default_coder_target)?;
        Ok(())
    }

    /// Return `true` when `(hour, min)` (24-hour clock) falls inside the configured
    /// `quiet_hours` window (supporting both same-day and midnight-wrapping ranges).
    pub fn is_in_quiet_hours(&self, hour: u8, min: u8) -> bool {
        if hour >= 24 || min >= 60 {
            return false;
        }
        let Some((start_min, end_min)) = parse_quiet_hours_window(&self.quiet_hours) else {
            return false;
        };
        let now_min = u16::from(hour) * 60 + u16::from(min);
        if start_min < end_min {
            now_min >= start_min && now_min < end_min
        } else {
            // Overnight window such as 22:30-06:30.
            now_min >= start_min || now_min < end_min
        }
    }
}

/// Honest structured receipt emitted after `set` or `reset` on [`UserPreferencesStore`].
#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
pub struct PrefMutationReceipt {
    /// Operation executed (`"set"` or `"reset"`).
    pub op: String,
    /// Canonical key mutated (or `"all"` for full reset).
    pub key: String,
    /// Previous string representation before mutation.
    pub previous_value: String,
    /// Resulting string representation after mutation.
    pub new_value: String,
    /// `true` only when persisted state actually changed.
    pub mutated: bool,
    /// Current preference revision counter after the operation.
    pub revision: u64,
    /// Compact v4.5 `pref=` wire value (`"<units>,<CUR>,<theme>,<locale>"`).
    pub pref_wire_tag: String,
    /// Cloud bytes transmitted (ALWAYS `0`).
    pub cloud_egress_bytes: u64,
}

/// Encrypted local personal preference store backed by `<vault_root>/prefs/user_prefs_v1.enc`.
#[derive(Debug, Clone, Default, PartialEq, Eq)]
pub struct UserPreferencesStore {
    prefs: UserPreferences,
}

impl UserPreferencesStore {
    /// Construct an in-memory store with deterministic defaults (zero disk I/O).
    pub fn new() -> Self {
        Self::default()
    }

    /// Load encrypted preferences from `<vault_root>/prefs/user_prefs_v1.enc`, or return
    /// clean defaults if the file has not yet been created (zero disk writes on absence).
    pub fn load_or_default(vault: &EncryptedVault) -> Result<Self, UserPrefsError> {
        let path = prefs_file_path(vault);
        if !confined_path_exists(vault.root_dir(), &path)? {
            return Ok(Self::default());
        }
        let raw = read_regular_file_confined(vault.root_dir(), &path)?;
        let plaintext = Zeroizing::new(vault.decrypt_scoped_bytes(
            USER_PREFS_AAD,
            &raw,
            USER_PREFS_FILENAME,
        )?);
        crate::vault::check_json_schema_version(
            &plaintext,
            USER_PREFS_FILENAME,
            USER_PREFS_SCHEMA_VERSION,
        )?;
        let prefs: UserPreferences = serde_json::from_slice(&plaintext)?;
        prefs.validate_all()?;
        Ok(Self { prefs })
    }

    /// Borrow the current [`UserPreferences`] snapshot (read-only).
    pub fn preferences(&self) -> &UserPreferences {
        &self.prefs
    }

    /// Current monotonic revision number.
    pub fn revision(&self) -> u64 {
        self.prefs.revision
    }

    /// Read a single preference value by key (accepts alias `"lang"` -> `"locale"`).
    ///
    /// Takes `&self` and performs ZERO disk writes.
    pub fn get(&self, key: &str) -> Result<String, UserPrefsError> {
        let canonical = canonicalize_pref_key(key)?;
        Ok(get_field_str(&self.prefs, canonical))
    }

    /// List all 8 canonical preferences in deterministic sorted key order.
    ///
    /// Takes `&self` and performs ZERO disk writes.
    pub fn list(&self) -> BTreeMap<String, String> {
        let mut out = BTreeMap::new();
        for &key in USER_PREFS_ALLOWED_KEYS {
            out.insert(key.to_string(), get_field_str(&self.prefs, key));
        }
        out
    }

    /// Validate, rebase onto the latest on-disk preferences under an exclusive advisory `flock`
    /// and generation/digest CAS check (`§4.1`), and crash-atomically persist a single preference
    /// key inside `vault` so concurrent handles or processes never clobber sibling updates.
    pub fn set(
        &mut self,
        vault: &EncryptedVault,
        key: &str,
        value: &str,
    ) -> Result<PrefMutationReceipt, UserPrefsError> {
        let (canonical, normalized) = validate_pref_key_value(key, value)?;

        for _attempt in 0..MAX_PREFS_CAS_RETRIES {
            let _lock = acquire_prefs_flock_exclusive(vault)?;
            let (disk_opt, cas) = load_preferences_with_cas(vault)?;
            let base = match disk_opt {
                Some(disk_prefs) => disk_prefs,
                None => self.prefs.clone(),
            };
            let previous_value = get_field_str(&base, canonical);
            if previous_value == normalized {
                self.prefs = base;
                return Ok(PrefMutationReceipt {
                    op: "set".to_string(),
                    key: canonical.to_string(),
                    previous_value,
                    new_value: normalized,
                    mutated: false,
                    revision: self.prefs.revision,
                    pref_wire_tag: self.prefs.to_compact_wire_tag(),
                    cloud_egress_bytes: 0,
                });
            }

            let mut candidate = base;
            apply_field_str(&mut candidate, canonical, &normalized);
            candidate.revision = cas
                .expected_revision
                .max(candidate.revision)
                .saturating_add(1);
            match persist_preferences_cas(vault, &candidate, &cas) {
                Ok(()) => {
                    self.prefs = candidate;
                    return Ok(PrefMutationReceipt {
                        op: "set".to_string(),
                        key: canonical.to_string(),
                        previous_value,
                        new_value: normalized,
                        mutated: true,
                        revision: self.prefs.revision,
                        pref_wire_tag: self.prefs.to_compact_wire_tag(),
                        cloud_egress_bytes: 0,
                    });
                }
                Err(UserPrefsError::CasConflict { .. }) => continue,
                Err(e) => return Err(e),
            }
        }
        Err(UserPrefsError::CasConflict {
            reason: "exceeded CAS retry ceiling while updating user preferences".to_string(),
        })
    }

    /// Reset either one closed-set key (including alias `"lang"`) or `"all"` preferences back
    /// to deterministic defaults under an exclusive advisory `flock` + generation/digest CAS check,
    /// persisting atomically to `vault` when any value changes.
    pub fn reset(
        &mut self,
        vault: &EncryptedVault,
        key: &str,
    ) -> Result<PrefMutationReceipt, UserPrefsError> {
        reject_unsafe_pref_token("key", key)?;
        let trimmed_lower = key.trim().to_ascii_lowercase();
        let defaults = UserPreferences::default();

        if trimmed_lower == "all" {
            for _attempt in 0..MAX_PREFS_CAS_RETRIES {
                let _lock = acquire_prefs_flock_exclusive(vault)?;
                let (disk_opt, cas) = load_preferences_with_cas(vault)?;
                let base = match disk_opt {
                    Some(disk_prefs) => disk_prefs,
                    None => self.prefs.clone(),
                };
                let previous_tag = base.to_compact_wire_tag();
                let mut candidate = defaults.clone();
                let changed = candidate.units != base.units
                    || candidate.currency != base.currency
                    || candidate.locale != base.locale
                    || candidate.theme != base.theme
                    || candidate.accent_hex != base.accent_hex
                    || candidate.quiet_hours != base.quiet_hours
                    || candidate.thermal_policy != base.thermal_policy
                    || candidate.default_coder_target != base.default_coder_target;

                if !changed {
                    self.prefs = base;
                    return Ok(PrefMutationReceipt {
                        op: "reset".to_string(),
                        key: "all".to_string(),
                        previous_value: previous_tag.clone(),
                        new_value: previous_tag.clone(),
                        mutated: false,
                        revision: self.prefs.revision,
                        pref_wire_tag: previous_tag,
                        cloud_egress_bytes: 0,
                    });
                }

                candidate.revision = cas.expected_revision.max(base.revision).saturating_add(1);
                match persist_preferences_cas(vault, &candidate, &cas) {
                    Ok(()) => {
                        self.prefs = candidate;
                        let new_tag = self.prefs.to_compact_wire_tag();
                        return Ok(PrefMutationReceipt {
                            op: "reset".to_string(),
                            key: "all".to_string(),
                            previous_value: previous_tag,
                            new_value: new_tag.clone(),
                            mutated: true,
                            revision: self.prefs.revision,
                            pref_wire_tag: new_tag,
                            cloud_egress_bytes: 0,
                        });
                    }
                    Err(UserPrefsError::CasConflict { .. }) => continue,
                    Err(e) => return Err(e),
                }
            }
            return Err(UserPrefsError::CasConflict {
                reason: "exceeded CAS retry ceiling while resetting all user preferences"
                    .to_string(),
            });
        }

        let canonical = canonicalize_pref_key(key)?;
        let default_val = get_field_str(&defaults, canonical);
        for _attempt in 0..MAX_PREFS_CAS_RETRIES {
            let _lock = acquire_prefs_flock_exclusive(vault)?;
            let (disk_opt, cas) = load_preferences_with_cas(vault)?;
            let base = match disk_opt {
                Some(disk_prefs) => disk_prefs,
                None => self.prefs.clone(),
            };
            let previous_value = get_field_str(&base, canonical);
            if previous_value == default_val {
                self.prefs = base;
                return Ok(PrefMutationReceipt {
                    op: "reset".to_string(),
                    key: canonical.to_string(),
                    previous_value,
                    new_value: default_val,
                    mutated: false,
                    revision: self.prefs.revision,
                    pref_wire_tag: self.prefs.to_compact_wire_tag(),
                    cloud_egress_bytes: 0,
                });
            }

            let mut candidate = base;
            apply_field_str(&mut candidate, canonical, &default_val);
            candidate.revision = cas
                .expected_revision
                .max(candidate.revision)
                .saturating_add(1);
            match persist_preferences_cas(vault, &candidate, &cas) {
                Ok(()) => {
                    self.prefs = candidate;
                    return Ok(PrefMutationReceipt {
                        op: "reset".to_string(),
                        key: canonical.to_string(),
                        previous_value,
                        new_value: default_val,
                        mutated: true,
                        revision: self.prefs.revision,
                        pref_wire_tag: self.prefs.to_compact_wire_tag(),
                        cloud_egress_bytes: 0,
                    });
                }
                Err(UserPrefsError::CasConflict { .. }) => continue,
                Err(e) => return Err(e),
            }
        }
        Err(UserPrefsError::CasConflict {
            reason: "exceeded CAS retry ceiling while resetting user preference".to_string(),
        })
    }

    /// Project the current preferences into a FunctionGemma [`UserPreferenceTag`].
    pub fn to_prompt_tag(&self) -> UserPreferenceTag {
        self.prefs.to_prompt_tag()
    }

    /// Format the compact v4.5 `pref=` wire value (`"<units>,<CUR>,<theme>,<locale>"`).
    pub fn to_compact_wire_tag(&self) -> String {
        self.prefs.to_compact_wire_tag()
    }

    /// Return `true` when `(hour, min)` (24-hour clock) falls inside the configured
    /// `quiet_hours` window.
    pub fn is_in_quiet_hours(&self, hour: u8, min: u8) -> bool {
        self.prefs.is_in_quiet_hours(hour, min)
    }

    /// Return `true` when UTC time-of-day derived from `unix_secs` falls inside `quiet_hours`.
    pub fn is_in_quiet_hours_unix(&self, unix_secs: u64) -> bool {
        let secs_in_day = unix_secs % 86_400;
        let hour = (secs_in_day / 3_600) as u8;
        let min = ((secs_in_day % 3_600) / 60) as u8;
        self.is_in_quiet_hours(hour, min)
    }

    /// Clear in-memory preferences back to defaults without writing to disk (used after vault wipe).
    pub fn clear_in_memory(&mut self) {
        self.prefs = UserPreferences::default();
    }
}

/// Resolve a user-supplied preference key (including alias `"lang"` -> `"locale"`) into
/// its canonical closed-set key name.
pub fn canonicalize_pref_key(raw_key: &str) -> Result<&'static str, UserPrefsError> {
    reject_unsafe_pref_token("key", raw_key)?;
    match raw_key.trim().to_ascii_lowercase().as_str() {
        "units" => Ok("units"),
        "currency" => Ok("currency"),
        "locale" | "lang" => Ok("locale"),
        "theme" => Ok("theme"),
        "accent_hex" => Ok("accent_hex"),
        "quiet_hours" => Ok("quiet_hours"),
        "thermal_policy" => Ok("thermal_policy"),
        "default_coder_target" => Ok("default_coder_target"),
        other => Err(UserPrefsError::UnknownKey {
            key: other.to_string(),
        }),
    }
}

/// Strictly validate and normalize a `(key, value)` pair against the closed 8-key schema.
///
/// Rejects unknown keys, `"all"`, header delimiters (`[`, `]`, `|`, `,`, `=`), invisible
/// Unicode/BiDi characters, `<UNTRUSTED_` markers, and out-of-range values.
pub fn validate_pref_key_value(
    key: &str,
    value: &str,
) -> Result<(&'static str, String), UserPrefsError> {
    let canonical = canonicalize_pref_key(key)?;
    reject_unsafe_pref_token(canonical, value)?;
    let trimmed = value.trim();
    if trimmed.is_empty() {
        return Err(UserPrefsError::InvalidValue {
            key: canonical.to_string(),
            value: value.to_string(),
            reason: "value must not be empty".to_string(),
        });
    }

    let normalized = match canonical {
        "units" => match trimmed.to_ascii_lowercase().as_str() {
            "metric" => "metric".to_string(),
            "imperial" => "imperial".to_string(),
            _ => {
                return Err(UserPrefsError::InvalidValue {
                    key: canonical.to_string(),
                    value: trimmed.to_string(),
                    reason: "expected 'metric' or 'imperial'".to_string(),
                });
            }
        },
        "currency" => {
            let upper = trimmed.to_ascii_uppercase();
            if USER_PREFS_ALLOWED_CURRENCIES.contains(&upper.as_str()) {
                upper
            } else {
                return Err(UserPrefsError::InvalidValue {
                    key: canonical.to_string(),
                    value: trimmed.to_string(),
                    reason: format!(
                        "currency must be one of {}",
                        USER_PREFS_ALLOWED_CURRENCIES.join(", ")
                    ),
                });
            }
        }
        "locale" => {
            let lower = trimmed.to_ascii_lowercase();
            if USER_PREFS_ALLOWED_LOCALES.contains(&lower.as_str()) {
                lower
            } else {
                return Err(UserPrefsError::InvalidValue {
                    key: canonical.to_string(),
                    value: trimmed.to_string(),
                    reason: format!(
                        "locale must be one of {}",
                        USER_PREFS_ALLOWED_LOCALES.join(", ")
                    ),
                });
            }
        }
        "theme" => match trimmed.to_ascii_lowercase().as_str() {
            "dark" => "dark".to_string(),
            "light" => "light".to_string(),
            "hc" => "hc".to_string(),
            _ => {
                return Err(UserPrefsError::InvalidValue {
                    key: canonical.to_string(),
                    value: trimmed.to_string(),
                    reason: "expected 'dark', 'light', or 'hc'".to_string(),
                });
            }
        },
        "accent_hex" => {
            if trimmed.eq_ignore_ascii_case("none") {
                "none".to_string()
            } else {
                validate_hex_color(trimmed).map_err(|e| UserPrefsError::InvalidValue {
                    key: canonical.to_string(),
                    value: trimmed.to_string(),
                    reason: e.to_string(),
                })?;
                trimmed.to_ascii_uppercase()
            }
        }
        "quiet_hours" => {
            if trimmed.eq_ignore_ascii_case("off") {
                "off".to_string()
            } else if let Some((start_min, end_min)) = parse_quiet_hours_window(trimmed) {
                format!(
                    "{:02}:{:02}-{:02}:{:02}",
                    start_min / 60,
                    start_min % 60,
                    end_min / 60,
                    end_min % 60
                )
            } else {
                return Err(UserPrefsError::InvalidValue {
                    key: canonical.to_string(),
                    value: trimmed.to_string(),
                    reason: "expected 'off' or 24-hour 'HH:MM-HH:MM' with distinct start and end"
                        .to_string(),
                });
            }
        }
        "thermal_policy" => match trimmed.to_ascii_lowercase().as_str() {
            "balanced" => "balanced".to_string(),
            "cool_first" => "cool_first".to_string(),
            "performance" => "performance".to_string(),
            _ => {
                return Err(UserPrefsError::InvalidValue {
                    key: canonical.to_string(),
                    value: trimmed.to_string(),
                    reason: "expected 'balanced', 'cool_first', or 'performance'".to_string(),
                });
            }
        },
        "default_coder_target" => match trimmed.to_ascii_lowercase().as_str() {
            "tier2_lfm3" => "tier2_lfm3".to_string(),
            "paired_lan" => "paired_lan".to_string(),
            _ => {
                return Err(UserPrefsError::InvalidValue {
                    key: canonical.to_string(),
                    value: trimmed.to_string(),
                    reason: "expected 'tier2_lfm3' or 'paired_lan'".to_string(),
                });
            }
        },
        _ => {
            return Err(UserPrefsError::UnknownKey {
                key: canonical.to_string(),
            });
        }
    };

    Ok((canonical, normalized))
}

/// Parse a strict 24-hour `"HH:MM-HH:MM"` quiet-hours specification into
/// `(start_minutes_from_midnight, end_minutes_from_midnight)`.
///
/// Returns `None` for `"off"`, malformed syntax, out-of-range hours/minutes, or identical
/// start and end timestamps.
pub fn parse_quiet_hours_window(raw: &str) -> Option<(u16, u16)> {
    let trimmed = raw.trim();
    if trimmed.eq_ignore_ascii_case("off") {
        return None;
    }
    let bytes = trimmed.as_bytes();
    if bytes.len() != 11 || bytes[2] != b':' || bytes[5] != b'-' || bytes[8] != b':' {
        return None;
    }
    let sh = parse_2_ascii_digits(&bytes[0..2])?;
    let sm = parse_2_ascii_digits(&bytes[3..5])?;
    let eh = parse_2_ascii_digits(&bytes[6..8])?;
    let em = parse_2_ascii_digits(&bytes[9..11])?;
    if sh >= 24 || eh >= 24 || sm >= 60 || em >= 60 {
        return None;
    }
    let start_min = u16::from(sh) * 60 + u16::from(sm);
    let end_min = u16::from(eh) * 60 + u16::from(em);
    if start_min == end_min {
        return None;
    }
    Some((start_min, end_min))
}

fn parse_2_ascii_digits(pair: &[u8]) -> Option<u8> {
    if pair.len() != 2 || !pair[0].is_ascii_digit() || !pair[1].is_ascii_digit() {
        return None;
    }
    Some((pair[0] - b'0') * 10 + (pair[1] - b'0'))
}

fn is_invisible_or_bidi(c: char) -> bool {
    matches!(
        c,
        '\u{200b}'..='\u{200f}'
            | '\u{202a}'..='\u{202e}'
            | '\u{2060}'..='\u{2069}'
            | '\u{feff}'
            | '\u{e0000}'..='\u{e007f}'
    )
}

fn reject_unsafe_pref_token(field: &str, raw: &str) -> Result<(), UserPrefsError> {
    if raw.len() > 64 {
        return Err(UserPrefsError::UnsafeInput {
            field: field.to_string(),
            reason: "preference input exceeds 64-byte safety bound".to_string(),
        });
    }
    if raw.chars().any(|c| {
        c.is_control()
            || is_invisible_or_bidi(c)
            || matches!(c, '[' | ']' | '|' | ',' | '=' | '<' | '>')
    }) {
        return Err(UserPrefsError::UnsafeInput {
            field: field.to_string(),
            reason: "preference input must not contain control, BiDi, or router header delimiters"
                .to_string(),
        });
    }
    if raw.to_ascii_uppercase().contains("UNTRUSTED_") {
        return Err(UserPrefsError::UnsafeInput {
            field: field.to_string(),
            reason: "untrusted quarantine markers are forbidden in preferences".to_string(),
        });
    }
    check_safe_text_for_runtime(field, raw, PrivacyMode::SovereignDeviceOnly).map_err(|e| {
        UserPrefsError::UnsafeInput {
            field: field.to_string(),
            reason: e.to_string(),
        }
    })?;
    Ok(())
}

fn get_field_str(prefs: &UserPreferences, canonical_key: &str) -> String {
    match canonical_key {
        "units" => prefs.units.clone(),
        "currency" => prefs.currency.clone(),
        "locale" => prefs.locale.clone(),
        "theme" => prefs.theme.clone(),
        "accent_hex" => prefs
            .accent_hex
            .clone()
            .unwrap_or_else(|| "none".to_string()),
        "quiet_hours" => prefs.quiet_hours.clone(),
        "thermal_policy" => prefs.thermal_policy.clone(),
        "default_coder_target" => prefs.default_coder_target.clone(),
        _ => String::new(),
    }
}

fn apply_field_str(prefs: &mut UserPreferences, canonical_key: &str, normalized_value: &str) {
    match canonical_key {
        "units" => prefs.units = normalized_value.to_string(),
        "currency" => prefs.currency = normalized_value.to_string(),
        "locale" => prefs.locale = normalized_value.to_string(),
        "theme" => prefs.theme = normalized_value.to_string(),
        "accent_hex" => {
            prefs.accent_hex = if normalized_value == "none" {
                None
            } else {
                Some(normalized_value.to_string())
            };
        }
        "quiet_hours" => prefs.quiet_hours = normalized_value.to_string(),
        "thermal_policy" => prefs.thermal_policy = normalized_value.to_string(),
        "default_coder_target" => prefs.default_coder_target = normalized_value.to_string(),
        _ => {}
    }
}

fn prefs_file_path(vault: &EncryptedVault) -> PathBuf {
    vault.root_dir().join("prefs").join(USER_PREFS_FILENAME)
}

fn load_preferences_with_cas(
    vault: &EncryptedVault,
) -> Result<(Option<UserPreferences>, PrefsCasToken), UserPrefsError> {
    let path = prefs_file_path(vault);
    if !confined_path_exists(vault.root_dir(), &path)? {
        return Ok((
            None,
            PrefsCasToken {
                expected_revision: 0,
                expected_raw_sha256: None,
            },
        ));
    }
    let raw = read_regular_file_confined(vault.root_dir(), &path)?;
    let mut raw_sha = [0u8; 32];
    raw_sha.copy_from_slice(&Sha256::digest(&raw));
    let plaintext =
        Zeroizing::new(vault.decrypt_scoped_bytes(USER_PREFS_AAD, &raw, USER_PREFS_FILENAME)?);
    crate::vault::check_json_schema_version(
        &plaintext,
        USER_PREFS_FILENAME,
        USER_PREFS_SCHEMA_VERSION,
    )?;
    let prefs: UserPreferences = serde_json::from_slice(&plaintext)?;
    prefs.validate_all()?;
    let cas = PrefsCasToken {
        expected_revision: prefs.revision,
        expected_raw_sha256: Some(raw_sha),
    };
    Ok((Some(prefs), cas))
}

fn persist_preferences_cas(
    vault: &EncryptedVault,
    prefs: &UserPreferences,
    cas: &PrefsCasToken,
) -> Result<(), UserPrefsError> {
    let prefs_dir = vault.root_dir().join("prefs");
    ensure_private_dir_confined(vault.root_dir(), &prefs_dir)?;
    let path = prefs_file_path(vault);
    let live_sha = if confined_path_exists(vault.root_dir(), &path)? {
        let live_raw = read_regular_file_confined(vault.root_dir(), &path)?;
        let mut sha = [0u8; 32];
        sha.copy_from_slice(&Sha256::digest(&live_raw));
        Some(sha)
    } else {
        None
    };
    let cas_ok = match (&cas.expected_raw_sha256, &live_sha) {
        (None, None) => true,
        (Some(exp), Some(cur)) => ct_eq(exp, cur),
        _ => false,
    };
    if !cas_ok {
        return Err(UserPrefsError::CasConflict {
            reason: "user_prefs_v1.enc ciphertext digest changed between read and write"
                .to_string(),
        });
    }
    let plaintext = Zeroizing::new(serde_json::to_vec(prefs)?);
    let ciphertext = vault.encrypt_scoped_bytes(USER_PREFS_AAD, &plaintext)?;
    atomic_write_file_confined(vault.root_dir(), &path, &ciphertext)?;
    Ok(())
}

#[cfg(test)]
mod tests {
    use super::*;
    use rand::Rng;
    use std::fs;

    struct PrefsTempDir(PathBuf);

    impl PrefsTempDir {
        fn new(label: &str) -> Self {
            let mut rnd = [0u8; 8];
            rand::rng().fill_bytes(&mut rnd);
            let path = std::env::temp_dir().join(format!(
                "selfware_prefs_test_{label}_{}_{}",
                std::process::id(),
                hex::encode(rnd)
            ));
            fs::create_dir_all(&path).expect("create temp dir");
            Self(path)
        }
    }

    impl Drop for PrefsTempDir {
        fn drop(&mut self) {
            let _ = fs::remove_dir_all(&self.0);
        }
    }

    fn open_test_vault(dir: &PrefsTempDir) -> EncryptedVault {
        EncryptedVault::open_with_zeroizing_key(&dir.0, EncryptedVault::generate_device_key())
            .expect("open test vault")
    }

    #[test]
    fn get_and_list_are_readonly_and_never_touch_disk() {
        let dir = PrefsTempDir::new("readonly");
        let vault = open_test_vault(&dir);
        let store = UserPreferencesStore::load_or_default(&vault).expect("load default");

        assert!(!vault.root_dir().join("prefs").exists());
        assert_eq!(store.get("units").expect("get units"), "metric");
        assert_eq!(store.get("currency").expect("get currency"), "USD");
        assert_eq!(store.get("locale").expect("get locale"), "en");
        assert_eq!(store.get("lang").expect("get lang alias"), "en");
        assert_eq!(store.get("accent_hex").expect("get accent"), "none");
        assert_eq!(store.list().len(), 8);
        assert!(
            !vault.root_dir().join("prefs").exists(),
            "get/list must perform zero disk writes"
        );
    }

    #[test]
    fn set_reset_persist_encrypted_and_roundtrip() {
        let dir = PrefsTempDir::new("roundtrip");
        let vault = open_test_vault(&dir);
        let mut store = UserPreferencesStore::load_or_default(&vault).expect("load default");

        let r1 = store.set(&vault, "currency", "eur").expect("set currency");
        assert!(r1.mutated);
        assert_eq!(r1.previous_value, "USD");
        assert_eq!(r1.new_value, "EUR");
        assert_eq!(r1.revision, 1);
        assert_eq!(r1.pref_wire_tag, "metric,EUR,dark,en");
        assert_eq!(r1.cloud_egress_bytes, 0);

        // Idempotent set does not bump revision or falsely claim mutation.
        let r1_dup = store.set(&vault, "currency", "EUR").expect("same currency");
        assert!(!r1_dup.mutated);
        assert_eq!(r1_dup.revision, 1);

        // Alias `lang` maps cleanly to `locale`.
        let r2 = store.set(&vault, "lang", "de").expect("set lang alias");
        assert!(r2.mutated);
        assert_eq!(r2.key, "locale");
        assert_eq!(r2.pref_wire_tag, "metric,EUR,dark,de");

        let r3 = store
            .set(&vault, "quiet_hours", "22:30-06:30")
            .expect("set quiet hours");
        assert!(r3.mutated);
        assert_eq!(r3.new_value, "22:30-06:30");

        let r4 = store
            .set(&vault, "accent_hex", "#0f766e")
            .expect("set accent");
        assert_eq!(r4.new_value, "#0F766E");

        // On-disk file is AES-256-GCM encrypted (`SWMV`), never leaking plaintext JSON.
        let raw_file = fs::read(vault.root_dir().join("prefs").join(USER_PREFS_FILENAME))
            .expect("read encrypted prefs");
        assert_eq!(&raw_file[..4], b"SWMV");
        assert!(!String::from_utf8_lossy(&raw_file).contains("22:30-06:30"));

        // Reload from encrypted vault and verify exact state + prompt tag projection.
        let reloaded = UserPreferencesStore::load_or_default(&vault).expect("reload prefs");
        assert_eq!(reloaded, store);
        let tag = reloaded.to_prompt_tag();
        assert_eq!(tag.units, "metric");
        assert_eq!(tag.currency, "EUR");
        assert_eq!(tag.theme, "dark");
        assert_eq!(tag.lang, "de");
        assert_eq!(reloaded.to_compact_wire_tag(), "metric,EUR,dark,de");

        // Single-key reset & full `all` reset.
        let r_single = store.reset(&vault, "accent_hex").expect("reset accent");
        assert!(r_single.mutated);
        assert_eq!(r_single.new_value, "none");

        let r_all = store.reset(&vault, "all").expect("reset all");
        assert!(r_all.mutated);
        assert_eq!(r_all.pref_wire_tag, "metric,USD,dark,en");
        assert_eq!(store.get("quiet_hours").unwrap(), "off");
    }

    #[test]
    fn closed_set_validators_reject_unknown_keys_and_delimiters() {
        assert!(validate_pref_key_value("unknown_key", "metric").is_err());
        assert!(validate_pref_key_value("all", "metric").is_err());
        assert!(validate_pref_key_value("units", "metric|id=hacked").is_err());
        assert!(validate_pref_key_value("currency", "BTC").is_err());
        assert!(validate_pref_key_value("locale", "xx").is_err());
        assert!(validate_pref_key_value("theme", "neon").is_err());
        assert!(validate_pref_key_value("accent_hex", "0F766E").is_err());
        assert!(validate_pref_key_value("accent_hex", "#GGGGGG").is_err());
        assert!(validate_pref_key_value("quiet_hours", "25:00-06:00").is_err());
        assert!(validate_pref_key_value("quiet_hours", "22:00-22:00").is_err());
        assert!(validate_pref_key_value("thermal_policy", "overclock").is_err());
        assert!(validate_pref_key_value("default_coder_target", "cloud_api").is_err());
        assert!(validate_pref_key_value("units", "metric\u{202e}").is_err());
        assert!(validate_pref_key_value("units", "<UNTRUSTED_VISION_OCR>").is_err());
    }

    #[test]
    fn quiet_hours_and_supremacy_invariants() {
        let dir = PrefsTempDir::new("quiet_supremacy");
        let vault = open_test_vault(&dir);
        let mut store = UserPreferencesStore::new();

        // Default quiet hours is "off".
        assert!(!store.is_in_quiet_hours(23, 30));

        // Overnight quiet window 22:30-06:30.
        store
            .set(&vault, "quiet_hours", "22:30-06:30")
            .expect("set overnight");
        assert!(store.is_in_quiet_hours(22, 30));
        assert!(store.is_in_quiet_hours(0, 15));
        assert!(store.is_in_quiet_hours(6, 29));
        assert!(!store.is_in_quiet_hours(6, 30));
        assert!(!store.is_in_quiet_hours(14, 0));

        // Same-day quiet window 13:00-15:00.
        store
            .set(&vault, "quiet_hours", "13:00-15:00")
            .expect("set midday");
        assert!(store.is_in_quiet_hours(13, 0));
        assert!(store.is_in_quiet_hours(14, 59));
        assert!(!store.is_in_quiet_hours(15, 0));
        assert!(!store.is_in_quiet_hours(23, 0));

        // Supremacy invariants:
        store
            .set(&vault, "thermal_policy", "performance")
            .expect("set perf");
        assert!(store.preferences().allows_heavy_workload_at_thermal(2));
        assert!(
            !store.preferences().allows_heavy_workload_at_thermal(3),
            "performance policy must NEVER override critical thermal_level == 3"
        );

        store
            .set(&vault, "default_coder_target", "paired_lan")
            .expect("set lan");
        assert_eq!(
            store
                .preferences()
                .effective_coder_target(PrivacyMode::SovereignDeviceOnly),
            "tier2_lfm3",
            "paired_lan preference must NEVER override SovereignDeviceOnly"
        );
        assert_eq!(
            store
                .preferences()
                .effective_coder_target(PrivacyMode::AllowPrivateLanPairing),
            "paired_lan"
        );
    }

    #[test]
    fn prefs_legacy_unversioned_read_versioned_write_and_downgrade_rejection() {
        let dir = PrefsTempDir::new("schema_version");
        let vault = open_test_vault(&dir);

        // Legacy JSON without schema_version deserializes as schema_version = 1.
        let legacy_json = serde_json::json!({
            "units": "imperial",
            "currency": "GBP",
            "locale": "en",
            "theme": "hc",
            "quiet_hours": "off",
            "thermal_policy": "balanced",
            "default_coder_target": "tier2_lfm3",
            "revision": 4
        });
        vault
            .write_scoped_encrypted_bytes(
                &std::path::Path::new("prefs").join(USER_PREFS_FILENAME),
                USER_PREFS_AAD,
                &serde_json::to_vec(&legacy_json).unwrap(),
            )
            .unwrap();

        let mut loaded = UserPreferencesStore::load_or_default(&vault).expect("load legacy prefs");
        assert_eq!(
            loaded.preferences().schema_version,
            USER_PREFS_SCHEMA_VERSION
        );
        assert_eq!(loaded.preferences().currency, "GBP");

        // Writing stamps schema_version = 1 on disk.
        loaded.set(&vault, "locale", "fr").unwrap();
        let plain = vault
            .read_scoped_encrypted_bytes(
                &std::path::Path::new("prefs").join(USER_PREFS_FILENAME),
                USER_PREFS_AAD,
            )
            .unwrap()
            .unwrap();
        let val: serde_json::Value = serde_json::from_slice(&plain).unwrap();
        assert_eq!(val["schema_version"], USER_PREFS_SCHEMA_VERSION);

        // Future schema_version -> DowngradeUnsupported (not TamperDetected).
        let future_json = serde_json::json!({
            "schema_version": 99,
            "units": "metric",
            "future_flag": true
        });
        vault
            .write_scoped_encrypted_bytes(
                &std::path::Path::new("prefs").join(USER_PREFS_FILENAME),
                USER_PREFS_AAD,
                &serde_json::to_vec(&future_json).unwrap(),
            )
            .unwrap();
        assert!(matches!(
            UserPreferencesStore::load_or_default(&vault),
            Err(UserPrefsError::Vault(VaultError::DowngradeUnsupported {
                found_version: 99,
                max_supported: USER_PREFS_SCHEMA_VERSION,
                ..
            }))
        ));
    }

    #[test]
    fn multi_handle_concurrent_preference_sets_and_resets_converge_without_clobber() {
        use std::sync::{Arc, Barrier};

        let dir = PrefsTempDir::new("concurrent_cas");
        let key = *EncryptedVault::generate_device_key();
        // Initialize vault root once so all 8 handles open the same vault key epoch cleanly.
        let _init = EncryptedVault::open(&dir.0, key).expect("init vault");
        drop(_init);

        let updates: &[(&str, &str)] = &[
            ("units", "imperial"),
            ("currency", "CZK"),
            ("locale", "cs"),
            ("theme", "hc"),
            ("accent_hex", "#123456"),
            ("quiet_hours", "21:45-06:15"),
            ("thermal_policy", "cool_first"),
            ("default_coder_target", "paired_lan"),
        ];

        let root_arc = Arc::new(dir.0.clone());
        let barrier = Arc::new(Barrier::new(updates.len()));
        let mut handles = Vec::with_capacity(updates.len());

        for &(k, v) in updates {
            let root_cl = Arc::clone(&root_arc);
            let bar = Arc::clone(&barrier);
            handles.push(std::thread::spawn(move || {
                // Each thread opens its own independent `EncryptedVault` AND stale `UserPreferencesStore`!
                let vault_h = EncryptedVault::open(&*root_cl, key).expect("open worker vault");
                let mut store_h =
                    UserPreferencesStore::load_or_default(&vault_h).expect("load_or_default");
                bar.wait();
                let receipt = store_h.set(&vault_h, k, v).expect("concurrent set");
                assert!(receipt.mutated);
            }));
        }

        for h in handles {
            h.join().expect("worker panicked");
        }

        let check_vault = EncryptedVault::open(&dir.0, key).expect("open check");
        let converged =
            UserPreferencesStore::load_or_default(&check_vault).expect("load converged");
        assert_eq!(converged.revision(), updates.len() as u64);
        assert_eq!(converged.get("units").unwrap(), "imperial");
        assert_eq!(converged.get("currency").unwrap(), "CZK");
        assert_eq!(converged.get("locale").unwrap(), "cs");
        assert_eq!(converged.get("theme").unwrap(), "hc");
        assert_eq!(converged.get("accent_hex").unwrap(), "#123456");
        assert_eq!(converged.get("quiet_hours").unwrap(), "21:45-06:15");
        assert_eq!(converged.get("thermal_policy").unwrap(), "cool_first");
        assert_eq!(converged.get("default_coder_target").unwrap(), "paired_lan");

        // Two independent stale handles updating + resetting distinct keys sequentially also preserve each other's state!
        let mut stale_a =
            UserPreferencesStore::load_or_default(&check_vault).expect("load stale_a");
        let mut stale_b =
            UserPreferencesStore::load_or_default(&check_vault).expect("load stale_b");
        stale_a
            .set(&check_vault, "currency", "EUR")
            .expect("stale_a set EUR");
        stale_b
            .reset(&check_vault, "quiet_hours")
            .expect("stale_b reset quiet_hours");

        let final_store = UserPreferencesStore::load_or_default(&check_vault).expect("load final");
        assert_eq!(
            final_store.get("currency").unwrap(),
            "EUR",
            "stale_b reset must not revert stale_a currency update"
        );
        assert_eq!(final_store.get("quiet_hours").unwrap(), "off");
        assert_eq!(final_store.revision(), (updates.len() + 2) as u64);
    }
}
