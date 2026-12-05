use aes_gcm::{
    aead::{Aead, KeyInit},
    Aes256Gcm, Nonce,
};
use anyhow::{Context, Result};
use rand::Rng;
use sha2::Sha256;
use std::path::{Path, PathBuf};
use std::sync::OnceLock;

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

    let mut salt = vec![0u8; SALT_LEN];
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
    if read_back != salt {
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
    let salt = load_or_create_salt_at(salt_path)?;
    let mut key = [0u8; 32];
    pbkdf2::pbkdf2_hmac::<Sha256>(password.as_bytes(), &salt, KDF_ITERATIONS, &mut key);
    Ok(key)
}

/// Derive a 256-bit encryption key from a password using PBKDF2-HMAC-SHA256
/// with a durable per-installation random salt.
fn derive_key(password: &str) -> Result<[u8; 32]> {
    derive_key_at(password, &salt_file_path())
}

use zeroize::Zeroize;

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

    /// Try to load password from OS keychain
    pub fn load_from_keychain() -> Result<Option<String>> {
        let entry = keyring::Entry::new(
            "selfware",
            &whoami::username().unwrap_or_else(|_| "selfware_user".to_string()),
        )
        .map_err(|e| anyhow::anyhow!("Keyring error: {}", e))?;
        match entry.get_password() {
            Ok(p) => Ok(Some(p)),
            Err(keyring::Error::NoEntry) => Ok(None),
            Err(e) => Err(anyhow::anyhow!("Keyring error: {}", e)),
        }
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
