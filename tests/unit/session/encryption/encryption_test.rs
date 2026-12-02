use super::*;

fn test_manager() -> EncryptionManager {
    EncryptionManager::new_for_test("test-password-123")
}

#[test]
fn encrypt_decrypt_roundtrip() {
    let mgr = test_manager();
    let plaintext = b"hello world";
    let encrypted = mgr.encrypt(plaintext).unwrap();
    let decrypted = mgr.decrypt(&encrypted).unwrap();
    assert_eq!(decrypted, plaintext);
}

#[test]
fn encrypt_decrypt_empty() {
    let mgr = test_manager();
    let plaintext = b"";
    let encrypted = mgr.encrypt(plaintext).unwrap();
    let decrypted = mgr.decrypt(&encrypted).unwrap();
    assert_eq!(decrypted, plaintext);
}

#[test]
fn encrypt_decrypt_large() {
    let mgr = test_manager();
    let plaintext = vec![0xABu8; 10_000];
    let encrypted = mgr.encrypt(&plaintext).unwrap();
    let decrypted = mgr.decrypt(&encrypted).unwrap();
    assert_eq!(decrypted, plaintext);
}

#[test]
fn decrypt_too_short() {
    let mgr = test_manager();
    let short = vec![0u8; 8];
    let result = mgr.decrypt(&short);
    assert!(result.is_err());
    assert!(result.unwrap_err().to_string().contains("too short"));
}

#[test]
fn decrypt_wrong_key() {
    let mgr_a = EncryptionManager::new_for_test("key-a");
    let mgr_b = EncryptionManager::new_for_test("key-b");
    let encrypted = mgr_a.encrypt(b"secret data").unwrap();
    let result = mgr_b.decrypt(&encrypted);
    assert!(result.is_err());
}

#[test]
fn encrypt_different_nonces() {
    let mgr = test_manager();
    let plaintext = b"same data";
    let enc1 = mgr.encrypt(plaintext).unwrap();
    let enc2 = mgr.encrypt(plaintext).unwrap();
    assert_ne!(
        enc1, enc2,
        "Same plaintext should produce different ciphertext due to random nonce"
    );
}

// ---- Per-session instance tests ----

#[test]
fn new_instance_roundtrip() {
    let key = [0x42u8; 32];
    let mgr = EncryptionManager::new_instance(key);
    let plaintext = b"per-session secret";
    let encrypted = mgr.encrypt(plaintext).unwrap();
    let decrypted = mgr.decrypt(&encrypted).unwrap();
    assert_eq!(decrypted, plaintext);
}

#[test]
fn new_from_password_roundtrip() {
    let dir = tempfile::tempdir().unwrap();
    let salt_path = dir.path().join("encryption_salt");
    let mgr =
        EncryptionManager::new_from_password_with_salt_path("session-password-xyz", &salt_path)
            .unwrap();
    let plaintext = b"multi-agent data";
    let encrypted = mgr.encrypt(plaintext).unwrap();
    let mgr_reloaded =
        EncryptionManager::new_from_password_with_salt_path("session-password-xyz", &salt_path)
            .unwrap();
    let decrypted = mgr_reloaded.decrypt(&encrypted).unwrap();
    assert_eq!(decrypted, plaintext);
}

#[test]
fn different_instances_have_different_keys() {
    let dir = tempfile::tempdir().unwrap();
    let salt_path = dir.path().join("encryption_salt");
    let mgr_a =
        EncryptionManager::new_from_password_with_salt_path("password-a", &salt_path).unwrap();
    let mgr_b =
        EncryptionManager::new_from_password_with_salt_path("password-b", &salt_path).unwrap();
    let encrypted = mgr_a.encrypt(b"secret").unwrap();
    // mgr_b should not be able to decrypt data encrypted by mgr_a
    let result = mgr_b.decrypt(&encrypted);
    assert!(result.is_err());
}

#[test]
fn salt_io_failure_returns_err_instead_of_ephemeral_key() {
    let dir = tempfile::tempdir().unwrap();
    let non_regular = dir.path().join("salt_is_dir");
    std::fs::create_dir(&non_regular).unwrap();

    let err = EncryptionManager::new_from_password_with_salt_path("pw", &non_regular)
        .err()
        .expect("non-regular salt path must fail rather than using an ephemeral salt");
    assert!(err.to_string().contains("non-regular"));

    let blocker = dir.path().join("parent_is_file");
    std::fs::write(&blocker, b"x").unwrap();
    let unwritable = blocker.join("encryption_salt");
    assert!(
        EncryptionManager::new_from_password_with_salt_path("pw", &unwritable).is_err(),
        "unwritable salt path must return Err rather than deriving an unpersisted ephemeral key"
    );
}

#[test]
fn new_instance_with_raw_key() {
    let key_a = [0xAAu8; 32];
    let key_b = [0xBBu8; 32];
    let mgr_a = EncryptionManager::new_instance(key_a);
    let mgr_b = EncryptionManager::new_instance(key_b);

    let encrypted = mgr_a.encrypt(b"data").unwrap();
    assert!(mgr_b.decrypt(&encrypted).is_err());
    assert_eq!(mgr_a.decrypt(&encrypted).unwrap(), b"data");
}

#[cfg(unix)]
#[test]
fn load_or_create_salt_refuses_symlink() {
    use std::os::unix::fs::symlink;

    let dir = tempfile::tempdir().unwrap();
    let target = dir.path().join("real_salt");
    std::fs::write(&target, [0x77u8; 32]).unwrap();
    let link = dir.path().join("encryption_salt");
    symlink(&target, &link).unwrap();

    let err =
        load_or_create_salt_at(&link).expect_err("symlinked encryption salt file must be refused");
    let msg = format!("{err:#}");
    assert!(
        msg.contains("symlink") || msg.contains("non-regular"),
        "expected symlink refusal error, got: {msg}"
    );
}

#[test]
fn concurrent_load_or_create_salt_converges_on_persisted_bytes() {
    use std::sync::{Arc, Barrier};

    let dir = tempfile::tempdir().unwrap();
    let salt_path = Arc::new(dir.path().join("encryption_salt"));
    let threads = 8;
    let barrier = Arc::new(Barrier::new(threads));

    let handles: Vec<_> = (0..threads)
        .map(|_| {
            let path = Arc::clone(&salt_path);
            let bar = Arc::clone(&barrier);
            std::thread::spawn(move || {
                bar.wait();
                load_or_create_salt_at(&path).expect("concurrent load_or_create_salt_at")
            })
        })
        .collect();

    let results: Vec<Vec<u8>> = handles
        .into_iter()
        .map(|h| h.join().expect("thread panicked"))
        .collect();
    let on_disk = std::fs::read(&*salt_path).expect("persisted salt on disk");
    assert_eq!(on_disk.len(), 32);
    for (idx, salt) in results.iter().enumerate() {
        assert_eq!(
            salt, &on_disk,
            "thread {idx} returned salt bytes that differ from the durable salt file on disk"
        );
    }
}
