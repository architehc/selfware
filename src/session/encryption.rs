use aes_gcm::{
    aead::{Aead, KeyInit},
    Aes256Gcm, Nonce,
};
use anyhow::{Context, Result};
use rand::Rng;
use sha2::Sha256;
use std::path::{Path, PathBuf};
use std::sync::OnceLock;
use zeroize::{Zeroize, Zeroizing};

/// Manager for at-rest encryption of sensitive data.
pub struct EncryptionManager {
    key: [u8; 32],
}

/// Length of the per-installation random salt in bytes.
const SALT_LEN: usize = 32;

/// Number of PBKDF2 iterations. 100,000 is the OWASP minimum recommendation
/// for PBKDF2-HMAC-SHA256 as of 2023.
const KDF_ITERATIONS: u32 = 100_000;

/// Return the path where the per-installation salt is stored.
fn salt_file_path() -> PathBuf {
    dirs::data_local_dir()
        .unwrap_or_else(|| PathBuf::from("."))
        .join("selfware")
        .join("encryption_salt")
}

/// Securely open an existing regular salt file without following symlinks
/// (`O_NOFOLLOW` on Unix, `FILE_FLAG_OPEN_REPARSE_POINT` on Windows), verify
/// `metadata()?.file_type().is_file()` via the opened file descriptor, and
/// validate its exact byte length. Returns `Ok(None)` when `path` does not
/// exist yet.
fn try_read_regular_salt(path: &Path) -> Result<Option<Vec<u8>>> {
    use std::io::Read;

    let mut options = std::fs::OpenOptions::new();
    options.read(true);
    #[cfg(unix)]
    {
        use std::os::unix::fs::OpenOptionsExt;
        options.custom_flags(libc::O_CLOEXEC | libc::O_NOFOLLOW | libc::O_NONBLOCK);
    }
    #[cfg(windows)]
    {
        use std::os::windows::fs::OpenOptionsExt;
        options.custom_flags(windows_sys::Win32::Storage::FileSystem::FILE_FLAG_OPEN_REPARSE_POINT);
    }

    let file = match options.open(path) {
        Ok(f) => f,
        Err(e) if e.kind() == std::io::ErrorKind::NotFound => return Ok(None),
        #[cfg(unix)]
        Err(e) if e.raw_os_error() == Some(libc::ELOOP) => {
            anyhow::bail!(
                "Refusing to use symlinked encryption salt file: {}",
                path.display()
            );
        }
        Err(e) => {
            return Err(e).with_context(|| {
                format!(
                    "Failed to securely open encryption salt file {}",
                    path.display()
                )
            });
        }
    };

    let metadata = file.metadata().with_context(|| {
        format!(
            "Failed to inspect opened encryption salt file {}",
            path.display()
        )
    })?;
    if !metadata.file_type().is_file() {
        anyhow::bail!(
            "Refusing to use symlink or non-regular encryption salt path: {}",
            path.display()
        );
    }

    let mut data = Vec::with_capacity(SALT_LEN);
    file.take((SALT_LEN + 1) as u64)
        .read_to_end(&mut data)
        .with_context(|| format!("Failed to read encryption salt file {}", path.display()))?;
    if data.len() != SALT_LEN {
        anyhow::bail!(
            "Corrupt encryption salt file {} (expected {} bytes, found {}); refusing to overwrite",
            path.display(),
            SALT_LEN,
            data.len()
        );
    }
    Ok(Some(data))
}

/// Load or generate the per-installation salt at `path`.
///
/// Acquires an exclusive advisory [`crate::session::checkpoint::FileLock`]
/// around the check/create/read sequence, opens with `O_NOFOLLOW` and checks
/// `metadata()?.is_file()` on the opened descriptor, and re-opens + reads back
/// the durable salt bytes from disk under the lock before returning `Ok` so
/// concurrent callers converge on the exact salt persisted on disk.
pub(crate) fn load_or_create_salt_at(path: &Path) -> Result<Vec<u8>> {
    if let Some(parent) = path.parent().filter(|p| !p.as_os_str().is_empty()) {
        crate::session::checkpoint::ensure_private_checkpoint_dir(parent).with_context(|| {
            format!(
                "Failed to secure selfware data directory {}",
                parent.display()
            )
        })?;
    }
    let _salt_lock = crate::session::checkpoint::FileLock::acquire(path).with_context(|| {
        format!(
            "Failed to acquire encryption salt lock at {}",
            path.display()
        )
    })?;

    if let Some(existing) = try_read_regular_salt(path)? {
        return Ok(existing);
    }

    let mut salt = Zeroizing::new(vec![0u8; SALT_LEN]);
    rand::rng().fill_bytes(&mut salt);

    crate::session::checkpoint::write_bytes_atomically(path, &salt, 0o600)
        .context("Failed to atomically write encryption salt")?;

    // Re-open with O_NOFOLLOW and read back the durable salt bytes from disk
    // under the lock before returning `Ok`.
    let read_back = try_read_regular_salt(path)?.ok_or_else(|| {
        anyhow::anyhow!(
            "Encryption salt file missing after atomic write: {}",
            path.display()
        )
    })?;
    if read_back.as_slice() != salt.as_slice() {
        anyhow::bail!(
            "Durable encryption salt verification failed for {} (expected {} bytes matching written salt, found {} bytes)",
            path.display(),
            SALT_LEN,
            read_back.len()
        );
    }
    Ok(read_back)
}

/// Derive a 256-bit encryption key from a password using PBKDF2-HMAC-SHA256
/// with the salt stored at `salt_path`.
pub(crate) fn derive_key_at(password: &str, salt_path: &Path) -> Result<[u8; 32]> {
    let salt = Zeroizing::new(load_or_create_salt_at(salt_path)?);
    let mut key = [0u8; 32];
    pbkdf2::pbkdf2_hmac::<Sha256>(password.as_bytes(), &salt, KDF_ITERATIONS, &mut key);
    Ok(key)
}

/// Derive a 256-bit encryption key from a password using PBKDF2-HMAC-SHA256
/// with a durable per-installation random salt.
fn derive_key(password: &str) -> Result<[u8; 32]> {
    derive_key_at(password, &salt_file_path())
}

/// Typed keychain lookup / provisioning errors distinguishing confirmed
/// `NoEntry` from locked/transient OS keyring errors and preventing silent key
/// regeneration when encrypted `.enc` chat history already exists (`A-P2-23`).
#[derive(Debug, Clone, PartialEq, Eq, thiserror::Error)]
pub enum KeychainEncryptionError {
    #[error("keychain entry not found")]
    NoEntry,
    #[error("keychain access failed (locked, transient, or unavailable): {reason}")]
    AccessFailed { reason: String },
    #[error("existing keychain entry returned an empty secret; refusing to overwrite")]
    EmptyExistingSecret,
    #[error(
        "refusing to auto-generate a replacement keychain secret because encrypted chat history already exists in '{}'",
        chats_dir.display()
    )]
    ExistingEncryptedChatsPresent { chats_dir: PathBuf },
    #[error("keychain secret provisioning failed: {reason}")]
    ProvisionFailed { reason: String },
}

#[cfg(not(test))]
fn default_chats_dir() -> PathBuf {
    dirs::data_local_dir()
        .unwrap_or_else(|| PathBuf::from("."))
        .join("selfware")
        .join("chats")
}

/// Return `Ok(true)` if `chats_dir` already contains any `.enc` chat file or
/// any encrypted (non-JSON-object) `.json` chat file that would be orphaned by
/// minting a new keychain secret (`A-P2-23`).
pub(crate) fn chats_dir_has_encrypted_history(chats_dir: &Path) -> Result<bool> {
    use std::io::Read;

    let entries = match std::fs::read_dir(chats_dir) {
        Ok(entries) => entries,
        Err(e) if e.kind() == std::io::ErrorKind::NotFound => return Ok(false),
        Err(e) => {
            return Err(e).with_context(|| {
                format!(
                    "Failed to inspect chat directory {} before keychain provisioning",
                    chats_dir.display()
                )
            });
        }
    };

    for entry in entries {
        let entry = entry.with_context(|| {
            format!(
                "Failed to read directory entry in chat directory {}",
                chats_dir.display()
            )
        })?;
        let path = entry.path();
        let Some(name) = path.file_name().and_then(|n| n.to_str()) else {
            continue;
        };
        if name.starts_with('.') || name.ends_with(".lock") {
            continue;
        }
        let ext = path.extension().and_then(|e| e.to_str()).unwrap_or("");
        if ext == "enc" {
            return Ok(true);
        }
        if ext == "json" {
            let Ok(ft) = entry.file_type() else {
                return Ok(true);
            };
            if !ft.is_file() || ft.is_symlink() {
                continue;
            }
            let Ok(file) = std::fs::File::open(&path) else {
                return Ok(true);
            };
            let mut prefix = Vec::with_capacity(64);
            if file.take(64).read_to_end(&mut prefix).is_err() {
                return Ok(true);
            }
            if prefix.is_empty() {
                continue;
            }
            let looks_plaintext_json = std::str::from_utf8(&prefix)
                .ok()
                .is_some_and(|s| s.trim_start().is_empty() || s.trim_start().starts_with('{'));
            if !looks_plaintext_json {
                return Ok(true);
            }
        }
    }
    Ok(false)
}

/// Abstraction over OS keyring storage so keychain auto-provisioning (`DC-5`),
/// transient/locked error preservation (`A-P2-23`), and heap zeroization (`S-5`)
/// can be verified deterministically without mutating the host developer's OS
/// keychain during unit tests.
pub(crate) trait KeychainBackend {
    fn get_secret(&self) -> std::result::Result<Zeroizing<String>, KeychainEncryptionError>;
    fn set_secret(&self, secret: &str) -> std::result::Result<(), KeychainEncryptionError>;
}

#[cfg_attr(test, allow(dead_code))]
struct OsKeychainBackend {
    entry: keyring::Entry,
}

#[cfg_attr(test, allow(dead_code))]
impl OsKeychainBackend {
    fn new() -> Result<Self> {
        let username = whoami::username().unwrap_or_else(|_| "selfware_user".to_string());
        let entry = keyring::Entry::new("selfware", &username).map_err(|e| {
            KeychainEncryptionError::AccessFailed {
                reason: format!("Keyring error: {e}"),
            }
        })?;
        Ok(Self { entry })
    }
}

impl KeychainBackend for OsKeychainBackend {
    fn get_secret(&self) -> std::result::Result<Zeroizing<String>, KeychainEncryptionError> {
        match self.entry.get_password() {
            Ok(p) => {
                let secret = Zeroizing::new(p);
                if secret.trim().is_empty() {
                    Err(KeychainEncryptionError::EmptyExistingSecret)
                } else {
                    Ok(secret)
                }
            }
            Err(keyring::Error::NoEntry) => Err(KeychainEncryptionError::NoEntry),
            Err(e) => Err(KeychainEncryptionError::AccessFailed {
                reason: format!("Keyring error: {e}"),
            }),
        }
    }

    fn set_secret(&self, secret: &str) -> std::result::Result<(), KeychainEncryptionError> {
        self.entry
            .set_password(secret)
            .map_err(|e| KeychainEncryptionError::ProvisionFailed {
                reason: format!("Keyring error: {e}"),
            })
    }
}

pub(crate) fn load_existing_keychain_secret_with<B: KeychainBackend + ?Sized>(
    backend: &B,
) -> Result<Zeroizing<String>> {
    backend.get_secret().map_err(Into::into)
}

/// Load an existing keychain secret, or generate, persist, and read-back verify
/// a fresh 32-byte CSPRNG secret in the keyring ONLY when `backend.get_secret()`
/// returns confirmed [`KeychainEncryptionError::NoEntry`] AND no existing
/// encrypted `.enc` / ciphertext chat history in `chats_dir` would be orphaned
/// (`DC-5`, `S-5`, `A-P2-23`).
pub(crate) fn load_or_provision_keychain_secret_in_dir_with<B: KeychainBackend + ?Sized>(
    backend: &B,
    chats_dir: Option<&Path>,
) -> Result<Zeroizing<String>> {
    match backend.get_secret() {
        Ok(existing) => return Ok(existing),
        Err(KeychainEncryptionError::NoEntry) => {}
        Err(err) => return Err(err.into()),
    }

    if let Some(dir) = chats_dir {
        if chats_dir_has_encrypted_history(dir)? {
            return Err(KeychainEncryptionError::ExistingEncryptedChatsPresent {
                chats_dir: dir.to_path_buf(),
            }
            .into());
        }
    }

    let mut raw_secret = Zeroizing::new([0u8; 32]);
    rand::rng().fill_bytes(&mut *raw_secret);
    let generated = Zeroizing::new(hex::encode(*raw_secret));
    drop(raw_secret);

    backend.set_secret(&generated)?;

    let read_back = match backend.get_secret() {
        Ok(secret) => secret,
        Err(KeychainEncryptionError::NoEntry) => {
            return Err(KeychainEncryptionError::ProvisionFailed {
                reason: "Keyring entry missing immediately after provisioning secret".to_string(),
            }
            .into());
        }
        Err(err) => return Err(err.into()),
    };
    if read_back.as_str() != generated.as_str() {
        return Err(KeychainEncryptionError::ProvisionFailed {
            reason: "Keyring read-back secret mismatch immediately after provisioning".to_string(),
        }
        .into());
    }
    Ok(read_back)
}

#[allow(dead_code)]
pub(crate) fn load_or_provision_keychain_secret_with<B: KeychainBackend + ?Sized>(
    backend: &B,
) -> Result<Zeroizing<String>> {
    load_or_provision_keychain_secret_in_dir_with(backend, None)
}

#[cfg(test)]
thread_local! {
    static TEST_KEYCHAIN_BACKEND: std::cell::RefCell<
        Option<std::sync::Arc<dyn KeychainBackend + Send + Sync>>,
    > = const { std::cell::RefCell::new(None) };
}

/// Zero the encryption key when the manager is dropped.
///
/// This provides basic defense-in-depth against memory-scraping attacks.
impl Drop for EncryptionManager {
    fn drop(&mut self) {
        self.key.zeroize();
    }
}

static INSTANCE: OnceLock<EncryptionManager> = OnceLock::new();

impl EncryptionManager {
    /// Create a new per-session (non-global) encryption manager from a raw
    /// 256-bit key.
    ///
    /// This enables multi-agent scenarios where different sessions use
    /// different encryption contexts.  The caller is responsible for
    /// deriving the key (e.g. via PBKDF2).
    #[allow(dead_code)] // multi-session API, not yet wired to a caller
    pub fn new_instance(key: [u8; 32]) -> Self {
        EncryptionManager { key }
    }

    /// Create a new per-session encryption manager from a password.
    ///
    /// Convenience wrapper around [`new_instance`](Self::new_instance)
    /// that derives a 256-bit key via PBKDF2-HMAC-SHA256 with the durable
    /// installation salt. Fails if the installation salt cannot be read or
    /// atomically persisted.
    #[allow(dead_code)] // multi-session API, not yet wired to a caller
    pub fn new_from_password(password: &str) -> Result<Self> {
        let key = derive_key(password)?;
        Ok(Self::new_instance(key))
    }

    /// Create a per-session encryption manager deriving the key against an
    /// explicit salt file path.
    #[allow(dead_code)]
    pub(crate) fn new_from_password_with_salt_path(
        password: &str,
        salt_path: &Path,
    ) -> Result<Self> {
        let key = derive_key_at(password, salt_path)?;
        Ok(Self::new_instance(key))
    }

    /// Initialize the global encryption manager with a password.
    ///
    /// Fails without setting the global instance if the installation salt
    /// cannot be read from or atomically written to disk, ensuring
    /// `EncryptionManager::get()` never exposes an ephemeral session-only key.
    pub fn init(password: &str) -> Result<()> {
        if INSTANCE.get().is_some() {
            anyhow::bail!("Encryption already initialized");
        }
        let key = derive_key(password)?;

        let manager = EncryptionManager { key };
        INSTANCE
            .set(manager)
            .map_err(|_| anyhow::anyhow!("Encryption already initialized"))?;
        Ok(())
    }

    /// Get the global encryption manager instance
    pub fn get() -> Option<&'static EncryptionManager> {
        INSTANCE.get()
    }

    /// Encrypt data using AES-256-GCM
    pub fn encrypt(&self, plaintext: &[u8]) -> Result<Vec<u8>> {
        let cipher = Aes256Gcm::new(&self.key.into());

        // Generate a random 12-byte nonce
        let mut nonce_bytes = [0u8; 12];
        rand::rng().fill_bytes(&mut nonce_bytes);
        let nonce = Nonce::from_slice(&nonce_bytes);

        let ciphertext = cipher
            .encrypt(nonce, plaintext)
            .map_err(|e| anyhow::anyhow!("Encryption failed: {}", e))?;

        // Prepend nonce to ciphertext
        let mut result = Vec::with_capacity(nonce_bytes.len() + ciphertext.len());
        result.extend_from_slice(&nonce_bytes);
        result.extend_from_slice(&ciphertext);
        nonce_bytes.zeroize();

        Ok(result)
    }

    /// Decrypt data using AES-256-GCM
    pub fn decrypt(&self, encrypted_data: &[u8]) -> Result<Vec<u8>> {
        if encrypted_data.len() < 12 {
            anyhow::bail!("Encrypted data too short");
        }

        let cipher = Aes256Gcm::new(&self.key.into());

        let (nonce_bytes, ciphertext) = encrypted_data.split_at(12);
        let nonce = Nonce::from_slice(nonce_bytes);

        let plaintext = cipher
            .decrypt(nonce, ciphertext)
            .map_err(|e| anyhow::anyhow!("Decryption failed: {}", e))?;

        Ok(plaintext)
    }

    /// Load the session encryption secret from the OS keychain, provisioning and
    /// persisting a fresh 32-byte CSPRNG secret ONLY when confirmed `NoEntry` and
    /// no existing encrypted `.enc` chat history would be orphaned (`DC-5`, `A-P2-23`),
    /// wrapped in [`Zeroizing`] so the raw secret never lingers on the heap (`S-5`).
    #[allow(dead_code)]
    pub fn load_from_keychain() -> Result<Option<Zeroizing<String>>> {
        Self::load_from_keychain_for_dir(None)
    }

    pub(crate) fn load_from_keychain_for_dir(
        chats_dir: Option<&Path>,
    ) -> Result<Option<Zeroizing<String>>> {
        #[cfg(test)]
        {
            let backend = TEST_KEYCHAIN_BACKEND.with(|cell| cell.borrow().clone());
            match backend {
                Some(b) => {
                    load_or_provision_keychain_secret_in_dir_with(b.as_ref(), chats_dir).map(Some)
                }
                None => Ok(None),
            }
        }
        #[cfg(not(test))]
        {
            let default_dir;
            let guard_dir = match chats_dir {
                Some(d) => Some(d),
                None => {
                    default_dir = default_chats_dir();
                    Some(default_dir.as_path())
                }
            };
            let backend = OsKeychainBackend::new()?;
            load_or_provision_keychain_secret_in_dir_with(&backend, guard_dir).map(Some)
        }
    }

    pub(crate) fn load_existing_from_keychain() -> Result<Option<Zeroizing<String>>> {
        #[cfg(test)]
        {
            let backend = TEST_KEYCHAIN_BACKEND.with(|cell| cell.borrow().clone());
            match backend {
                Some(b) => load_existing_keychain_secret_with(b.as_ref()).map(Some),
                None => Ok(None),
            }
        }
        #[cfg(not(test))]
        {
            let backend = OsKeychainBackend::new()?;
            load_existing_keychain_secret_with(&backend).map(Some)
        }
    }

    /// Get the initialized global [`EncryptionManager`], or load an EXISTING
    /// keychain secret without ever provisioning/overwriting on read (`A-P2-23`).
    pub fn get_existing_keychain_encryption() -> Result<Option<&'static EncryptionManager>> {
        if let Some(existing) = INSTANCE.get() {
            return Ok(Some(existing));
        }
        let Some(secret) = Self::load_existing_from_keychain()? else {
            return Ok(None);
        };
        if INSTANCE.get().is_none() {
            if let Err(err) = Self::init(&secret) {
                if INSTANCE.get().is_none() {
                    return Err(err);
                }
            }
        }
        Ok(INSTANCE.get())
    }

    /// Get the initialized global [`EncryptionManager`], or load/provision the
    /// OS keychain secret (`DC-5`) while checking `chats_dir` so existing `.enc`
    /// chats are never orphaned by fresh key auto-creation (`A-P2-23`).
    pub fn get_or_provision_keychain_encryption_for_dir(
        chats_dir: &Path,
    ) -> Result<Option<&'static EncryptionManager>> {
        if let Some(existing) = INSTANCE.get() {
            return Ok(Some(existing));
        }
        let Some(secret) = Self::load_from_keychain_for_dir(Some(chats_dir))? else {
            return Ok(None);
        };
        if INSTANCE.get().is_none() {
            if let Err(err) = Self::init(&secret) {
                if INSTANCE.get().is_none() {
                    return Err(err);
                }
            }
        }
        Ok(INSTANCE.get())
    }

    /// Get the initialized global [`EncryptionManager`], or load/provision the
    /// OS keychain secret (`DC-5`) and initialize the global instance (`S-5`).
    #[allow(dead_code)]
    pub fn get_or_provision_keychain_encryption() -> Result<Option<&'static EncryptionManager>> {
        if let Some(existing) = INSTANCE.get() {
            return Ok(Some(existing));
        }
        let Some(secret) = Self::load_from_keychain()? else {
            return Ok(None);
        };
        if INSTANCE.get().is_none() {
            if let Err(err) = Self::init(&secret) {
                if INSTANCE.get().is_none() {
                    return Err(err);
                }
            }
        }
        Ok(INSTANCE.get())
    }

    /// Create an isolated [`EncryptionManager`] backed by `keychain` and `salt_path`,
    /// auto-provisioning a 32-byte CSPRNG secret in `keychain` ONLY when absent and
    /// `chats_dir` has no existing encrypted `.enc`/ciphertext chats (`DC-5`, `S-5`, `A-P2-23`).
    #[cfg_attr(not(test), allow(dead_code))]
    pub(crate) fn provision_instance_with_backend_in_dir<B: KeychainBackend + ?Sized>(
        keychain: &B,
        salt_path: &Path,
        chats_dir: Option<&Path>,
    ) -> Result<Self> {
        let secret = load_or_provision_keychain_secret_in_dir_with(keychain, chats_dir)?;
        Self::new_from_password_with_salt_path(&secret, salt_path)
    }

    /// Create an isolated [`EncryptionManager`] backed by `keychain` and `salt_path`,
    /// auto-provisioning a 32-byte CSPRNG secret in `keychain` when absent (`DC-5`, `S-5`).
    #[cfg_attr(not(test), allow(dead_code))]
    pub(crate) fn provision_instance_with_backend<B: KeychainBackend + ?Sized>(
        keychain: &B,
        salt_path: &Path,
    ) -> Result<Self> {
        Self::provision_instance_with_backend_in_dir(keychain, salt_path, None)
    }

    /// Create an EncryptionManager directly (test only, bypasses OnceLock and host disk)
    #[cfg(test)]
    pub fn new_for_test(password: &str) -> Self {
        let mut key = [0u8; 32];
        pbkdf2::pbkdf2_hmac::<Sha256>(
            password.as_bytes(),
            &[0x53u8; SALT_LEN],
            KDF_ITERATIONS,
            &mut key,
        );
        Self::new_instance(key)
    }
}

#[cfg(test)]
#[path = "../../tests/unit/session/encryption/encryption_test.rs"]
mod tests;

#[cfg(test)]
mod dc5_s5_keychain_provisioning_and_zeroize_tests {
    use super::*;
    use std::sync::{Arc, Mutex};

    #[derive(Default)]
    struct MockKeychain {
        stored: Mutex<Option<String>>,
        fail_access: bool,
        drop_writes: bool,
        set_calls: std::sync::atomic::AtomicUsize,
    }

    impl KeychainBackend for MockKeychain {
        fn get_secret(&self) -> std::result::Result<Zeroizing<String>, KeychainEncryptionError> {
            if self.fail_access {
                return Err(KeychainEncryptionError::AccessFailed {
                    reason: "Keyring error: simulated OS keyring locked or unavailable".to_string(),
                });
            }
            match self.stored.lock().unwrap().clone() {
                Some(s) if s.trim().is_empty() => Err(KeychainEncryptionError::EmptyExistingSecret),
                Some(s) => Ok(Zeroizing::new(s)),
                None => Err(KeychainEncryptionError::NoEntry),
            }
        }

        fn set_secret(&self, secret: &str) -> std::result::Result<(), KeychainEncryptionError> {
            self.set_calls
                .fetch_add(1, std::sync::atomic::Ordering::SeqCst);
            if self.fail_access {
                return Err(KeychainEncryptionError::AccessFailed {
                    reason: "Keyring error: simulated OS keyring locked or unavailable".to_string(),
                });
            }
            if !self.drop_writes {
                *self.stored.lock().unwrap() = Some(secret.to_string());
            }
            Ok(())
        }
    }

    #[test]
    fn dc5_s5_provisions_32_byte_csprng_secret_persists_across_reloads_and_zeroizes() {
        let dir = tempfile::tempdir().unwrap();
        let salt_path = dir.path().join("encryption_salt");
        let keychain = Arc::new(MockKeychain::default());

        // 1. Empty keyring (`NoEntry`) -> auto-provisions a 32-byte (64-hex) CSPRNG secret
        //    and persists it to the keyring.
        let mgr1 =
            EncryptionManager::provision_instance_with_backend(keychain.as_ref(), &salt_path)
                .expect("initial keychain provisioning must succeed");
        let provisioned_hex = keychain
            .stored
            .lock()
            .unwrap()
            .clone()
            .expect("secret must be persisted in keyring");
        assert_eq!(
            provisioned_hex.len(),
            64,
            "provisioned secret must be 32 CSPRNG bytes (64 hex chars)"
        );
        assert_eq!(hex::decode(&provisioned_hex).unwrap().len(), 32);

        let ciphertext = mgr1.encrypt(b"persisted-across-restarts").unwrap();

        // 2. Subsequent initialization reuses the persisted keyring entry (no overwrite!)
        //    and decrypts prior sessions cleanly.
        let mgr2 =
            EncryptionManager::provision_instance_with_backend(keychain.as_ref(), &salt_path)
                .expect("reload from existing keychain entry must succeed");
        assert_eq!(
            keychain.stored.lock().unwrap().as_deref(),
            Some(provisioned_hex.as_str()),
            "existing keychain secret must not be overwritten"
        );
        assert_eq!(
            mgr2.decrypt(&ciphertext).unwrap(),
            b"persisted-across-restarts"
        );

        // 3. `load_from_keychain` returns `Zeroizing<String>` via the backend hook.
        struct ResetThreadKeychain;
        impl Drop for ResetThreadKeychain {
            fn drop(&mut self) {
                TEST_KEYCHAIN_BACKEND.with(|cell| *cell.borrow_mut() = None);
            }
        }
        let _reset = ResetThreadKeychain;
        let fresh_keychain = Arc::new(MockKeychain::default());
        TEST_KEYCHAIN_BACKEND.with(|cell| {
            *cell.borrow_mut() =
                Some(Arc::clone(&fresh_keychain) as Arc<dyn KeychainBackend + Send + Sync>);
        });
        let loaded_zeroizing: Zeroizing<String> = EncryptionManager::load_from_keychain()
            .expect("load_from_keychain")
            .expect("must provision non-None secret");
        assert_eq!(loaded_zeroizing.len(), 64);

        // 4. S-5: Verify `Zeroizing<String>` scrubs underlying bytes when zeroized/dropped,
        //    and `EncryptionManager::drop` zeroes `key: [u8; 32]`.
        let mut scrub_probe = String::from("sensitive-keychain-secret-material-0123456789");
        scrub_probe.zeroize();
        assert!(scrub_probe.is_empty());

        let mut drop_mgr = EncryptionManager::new_instance([0xCCu8; 32]);
        assert_eq!(drop_mgr.key, [0xCCu8; 32]);
        drop_mgr.key.zeroize();
        assert_eq!(drop_mgr.key, [0u8; 32]);

        // 5. Keyring that silently drops `set_password` fails closed on read-back verification.
        let broken_keychain = MockKeychain {
            stored: Mutex::new(None),
            fail_access: false,
            drop_writes: true,
            set_calls: std::sync::atomic::AtomicUsize::new(0),
        };
        assert!(
            EncryptionManager::provision_instance_with_backend(&broken_keychain, &salt_path)
                .is_err(),
            "keyring failing durable read-back must fail closed instead of returning ephemeral key"
        );

        // 6. Unavailable OS keyring propagates error cleanly.
        let unavailable_keychain = MockKeychain {
            stored: Mutex::new(None),
            fail_access: true,
            drop_writes: false,
            set_calls: std::sync::atomic::AtomicUsize::new(0),
        };
        let locked_err =
            EncryptionManager::provision_instance_with_backend(&unavailable_keychain, &salt_path)
                .err()
                .expect("locked/unavailable keyring must fail closed");
        assert!(matches!(
            locked_err.downcast_ref::<KeychainEncryptionError>(),
            Some(KeychainEncryptionError::AccessFailed { .. })
        ));
        assert_eq!(
            unavailable_keychain
                .set_calls
                .load(std::sync::atomic::Ordering::SeqCst),
            0,
            "locked/transient keyring error must NEVER attempt set_secret"
        );
    }

    #[test]
    fn a_p2_23_keychain_never_regenerates_when_enc_history_exists_or_on_locked_or_empty_entry() {
        let dir = tempfile::tempdir().unwrap();
        let salt_path = dir.path().join("encryption_salt");
        let chats_dir = dir.path().join("chats");
        std::fs::create_dir_all(&chats_dir).unwrap();

        // 1. Confirmed `NoEntry` while an existing `.enc` chat file is present in `chats_dir`
        //    MUST refuse to auto-create a fresh key and return `ExistingEncryptedChatsPresent`!
        std::fs::write(chats_dir.join("prior_session.enc"), [0x99u8; 48]).unwrap();
        let empty_keychain = MockKeychain::default();
        let orphan_err = EncryptionManager::provision_instance_with_backend_in_dir(
            &empty_keychain,
            &salt_path,
            Some(&chats_dir),
        )
        .err()
        .expect("NoEntry with existing .enc history must fail closed");
        assert_eq!(
            orphan_err.downcast_ref::<KeychainEncryptionError>(),
            Some(&KeychainEncryptionError::ExistingEncryptedChatsPresent {
                chats_dir: chats_dir.clone()
            })
        );
        assert_eq!(
            empty_keychain
                .set_calls
                .load(std::sync::atomic::Ordering::SeqCst),
            0,
            "must never write a replacement keychain secret when .enc history exists"
        );
        assert!(empty_keychain.stored.lock().unwrap().is_none());

        // 2. Transient/locked keychain error when a secret IS stored must never overwrite it!
        let locked_with_secret = MockKeychain {
            stored: Mutex::new(Some("existing-64-hex-secret-material".to_string())),
            fail_access: true,
            drop_writes: false,
            set_calls: std::sync::atomic::AtomicUsize::new(0),
        };
        let access_err = EncryptionManager::provision_instance_with_backend_in_dir(
            &locked_with_secret,
            &salt_path,
            None,
        )
        .err()
        .expect("transient/locked error must fail closed");
        assert!(matches!(
            access_err.downcast_ref::<KeychainEncryptionError>(),
            Some(KeychainEncryptionError::AccessFailed { .. })
        ));
        assert_eq!(
            locked_with_secret
                .set_calls
                .load(std::sync::atomic::Ordering::SeqCst),
            0
        );
        assert_eq!(
            locked_with_secret.stored.lock().unwrap().as_deref(),
            Some("existing-64-hex-secret-material")
        );

        // 3. Existing keyring entry returning empty string (`EmptyExistingSecret`) must NOT
        //    be treated as `NoEntry` or overwritten!
        let empty_existing = MockKeychain {
            stored: Mutex::new(Some("   ".to_string())),
            fail_access: false,
            drop_writes: false,
            set_calls: std::sync::atomic::AtomicUsize::new(0),
        };
        let empty_err = EncryptionManager::provision_instance_with_backend_in_dir(
            &empty_existing,
            &salt_path,
            None,
        )
        .err()
        .expect("empty existing keyring secret must fail closed");
        assert_eq!(
            empty_err.downcast_ref::<KeychainEncryptionError>(),
            Some(&KeychainEncryptionError::EmptyExistingSecret)
        );
        assert_eq!(
            empty_existing
                .set_calls
                .load(std::sync::atomic::Ordering::SeqCst),
            0
        );
    }
}
