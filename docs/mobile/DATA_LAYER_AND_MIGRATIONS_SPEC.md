# Selfware Mobile Data Layer & Crash-Atomic Migrations Specification (R2)

**Status**: Architectural Specification + Pure-Rust Core Implemented (`crates/selfware-mobile/src/`)
**Primary Modules**:
- `crates/selfware-mobile/src/migrations.rs` (`VaultManifest`, `MigrationEngine`, `VaultHealthStatus`, `VaultMigrationReport`, `rotate_vault_key`)
- `crates/selfware-mobile/src/vault.rs` (`EncryptedVault`, `StoredBundleEnvelope`, `MicroAppDataStore`, paired snapshots, scoped/thread persistence, `cryptographic_wipe_all`)
- `crates/selfware-mobile/src/user_prefs.rs` (`UserPreferences`, `USER_PREFS_SCHEMA_VERSION`)
- `crates/selfware-mobile/src/local_triggers.rs` (`LocalTriggerFileEnvelope`, `LOCAL_TRIGGERS_SCHEMA_VERSION`)
- `crates/selfware-mobile/src/health_diagnostics.rs` (`HealthTimelineRecord`, `HEALTH_TIMELINE_RECORD_SCHEMA_VERSION`)
- `crates/selfware-mobile/src/markdown_context.rs` (`SovereignMarkdownWorkspace`, `StoredMarkdownWorkspaceEnvelope`)
- `crates/selfware-mobile/src/workspace_scm.rs` (`WorkspaceScm`, `WorkspaceCommit`)
- `crates/selfware-mobile/src/vault_backup.rs` (`Swbk1BackupFile`, `restore_dry_run_swbk1_backup`)
- `crates/selfware-mobile/src/pq_identity.rs` (`PqIdentityMaterial`)
**Native Key Stores (Spec Scope)**:
- iOS: `mobile/ios/SelfwareSubstrate/Sources/SelfwareCoreBridge/SelfwareCore.swift` (`SelfwareKeychainVaultKey`)
- Android: `mobile/android/SelfwareSubstrate/app/src/main/java/design/selfware/substrate/bridge/StrongBoxKeystoreManager.kt`

---

## 1. Persistence Architecture & Rationale (Zero SQLite / Room / CoreData)

`selfware-mobile` persists all on-device user state as crash-atomic, `O_NOFOLLOW` symlink-confined, domain-separated AES-256-GCM encrypted JSON blobs (`SWMV` v1) under `<vault_root>/`, keyed by a single 32-byte hardware-isolated master key (`Zeroizing<[u8; 32]>`).

### Why `SWMV` v1 + `WorkspaceScm` Instead of SQLite / SQLCipher / Room / CoreData

1. **Zero C/SQLite Build Surface (`Cargo.toml`)**:
   - `crates/selfware-mobile/Cargo.toml` compiles cleanly as `staticlib`, `cdylib`, and `rlib` across `aarch64-apple-ios`, `aarch64-apple-ios-sim`, `arm64-v8a`, macOS, and Linux with zero SQLite (`rusqlite`, `libsqlite3-sys`, `sqlx`) or ORM crates.
   - Native iOS (`SelfwareCore.swift`) and Android (`StrongBoxKeystoreManager.kt`, `MainActivity.kt`) shells already use zero CoreData/SwiftData/Room/SQLite/`UserDefaults`/`SharedPreferences` for application state.
2. **Per-Artifact AAD Domain Separation**:
   - Every encrypted blob binds its logical identity in the AES-256-GCM Associated Authenticated Data (`selfware-mobile:v1:...`), making cross-app, cross-scope, or cross-artifact ciphertext swaps cryptographically undetectable-bypass impossible (`TamperDetected`).
3. **Symlink Confinement & Crash Atomicity**:
   - Every read passes `verify_confined_path_no_symlinks` + `O_CLOEXEC | O_NOFOLLOW` + a `16 MiB` RSS cap (`32 MiB` for `.swbk1.json` backups).
   - Every write uses `.tmp.<16hex>` (`0o600`, `O_CREAT | O_EXCL | O_NOFOLLOW`) -> `flush()` -> `sync_all()` -> `fs::rename` -> parent directory `sync_all()`.
4. **Ephemeral Isolation & Instant Panic Wipe**:
   - `burnable_confidant` (`is_ephemeral_only_app_id`) and `Burnable` assistant threads never hit persistent stores or snapshots.
   - `EncryptedVault::cryptographic_wipe_all` overwrites every encrypted file with zeros, syncs, unlinks all vault subtrees (`apps/`, `workspaces/`, `exports/`, `identity/`, `triggers/`, `prefs/`, `md_workspaces/`, `assistant/`, `migration_staging/`, `quarantine/`, `.migration.lock`), and zeroizes the 32-byte key in RAM.

---

## 2. Complete Entity Model & On-Disk Storage Layout

All persistent files reside under `<vault_root>/` (`Application Support/SelfwareSubstrate/vault` on iOS with `isExcludedFromBackup = true`; `context.noBackupFilesDir/vault` on Android).

| Store / Artifact | Relative Path under `<vault_root>/` | Format & Exact AES-GCM AAD | Schema Version & Type |
|---|---|---|---|
| **Global Vault Manifest** | `vault_manifest.enc` | `SWMV` v1, AAD `selfware-mobile:v1:vault-manifest` | `VaultManifest` (`vault_schema_version = 2`, per-store versions, `key_epoch`, `migration_history: Vec<MigrationReceipt>`) |
| **Micro-App Bundle** | `apps/<app_id>/bundle.enc` | `SWMV` v1, AAD `selfware-mobile:v1:<app_id>:bundle` | `StoredBundleEnvelope` (`BUNDLE_ENVELOPE_SCHEMA_VERSION = 1`, `version: u64`, `manifest_swl`, `ui_json`, `bundle`, `sha256_bundle`) |
| **Micro-App User Data** | `apps/<app_id>/data.enc` | `SWMV` v1, AAD `selfware-mobile:v1:<app_id>:data` | `MicroAppDataStore` (`DATA_STORE_SCHEMA_VERSION = 1`, `records`, `kv`, `revision`) |
| **Health Timeline** | `apps/medgemma_health_timeline/{bundle.enc, data.enc}` | Same as Micro-App (`app_id = "medgemma_health_timeline"`) | `HealthTimelineRecord` (`HEALTH_TIMELINE_RECORD_SCHEMA_VERSION = 1`) in `records["timeline"]` + `kv["next_seq"]` |
| **Bundle Snapshot** | `apps/<app_id>/snapshots/v<N>.enc` | `SWMV` v1, AAD `selfware-mobile:v1:<app_id>:snapshot` | Immutable `StoredBundleEnvelope` for version `N` |
| **Paired Data Snapshot** | `apps/<app_id>/snapshots/v<N>.data.enc` | `SWMV` v1, AAD `selfware-mobile:v1:<app_id>:data_snapshot` | Immutable `MicroAppDataStore` captured alongside `v<N>.enc` during `put_or_upgrade_bundle` |
| **Workspace SCM Registry** | `workspaces/index.enc` | `SWMV` v1, AAD `selfware-mobile:v1:ws-registry` | `WorkspaceRegistry` (`WORKSPACE_SCHEMA_VERSION = 1`) |
| **Workspace Metadata** | `workspaces/<ws_id>/meta.enc` | `SWMV` v1, AAD `selfware-mobile:v1:ws:<ws_id>:meta` | `WorkspaceMeta` (`WORKSPACE_SCHEMA_VERSION = 1`) |
| **Workspace Content Blob** | `workspaces/<ws_id>/blobs/<sha256>.enc` | `SWMV` v1, AAD `selfware-mobile:v1:ws:<ws_id>:blob:<sha256>` | Immutable content-addressed file or `MicroAppDataStore` checkpoint bytes |
| **Workspace Commit** | `workspaces/<ws_id>/commits/<cid>.enc` | `SWMV` v1, AAD `selfware-mobile:v1:ws:<ws_id>:commit:<cid>` | `WorkspaceCommit` (`WORKSPACE_SCHEMA_VERSION = 1`, optional `ML-DSA-65` attestation) |
| **User Preferences** | `prefs/user_prefs_v1.enc` | `SWMV` v1, AAD `selfware-mobile:v1:user-prefs` | `UserPreferences` (`USER_PREFS_SCHEMA_VERSION = 1`, closed 8-key schema, `revision`) |
| **Local Triggers** | `triggers/rules_v1.enc` | `SWMV` v1, AAD `selfware-mobile:v1:local-triggers:rules` | `LocalTriggerFileEnvelope` (`LOCAL_TRIGGERS_SCHEMA_VERSION = 1`, `rules: Vec<LocalTriggerRule>`); legacy bare `Vec<LocalTriggerRule>` read as v1 |
| **PQ Root Identity** | `identity/pq_root_v2.enc` | `SWMV` v1, AAD `selfware-mobile:v2:pq-identity:root` | 32B CSPRNG `R_pq` deriving `ML-KEM-768`, `ML-DSA-65`, `VaultBackupKey`, and offline Bech32m `swpq1...` |
| **4-File Markdown Workspace** | `md_workspaces/<scope_id>/workspace.enc` | `SWMV` v1, AAD `selfware-mobile:v1:md_workspace:<scope_id>` | `StoredMarkdownWorkspaceEnvelope` (`MD_WORKSPACE_SCHEMA_VERSION = 1`, `SovereignMarkdownWorkspace`) |
| **Assistant Thread Store** | `assistant/threads/<thread_id>.enc` | `SWMV` v1, AAD `selfware-mobile:v1:assistant:thread:<thread_id>` | Versioned `AssistantThreadRecord` (`CURRENT_ASSISTANT_THREAD_SCHEMA_VERSION = 1`); `Burnable` threads are RAM-only and NEVER written |
| **PQ Backups & Exports** | `exports/<archive_id>.swbk1.json`, `exports/<app_id>/*` | `Swbk1BackupFile` (`ML-DSA-65` + `ML-KEM-768` + AES-256-GCM) / user plaintext exports | `Swbk1BackupPayload.schema_version = 1`; **excluded from `rotate_vault_key`** |
| **Control & Recovery** | `.migration.lock`, `migration_staging/`, `rotation_journal.enc`, `rotation_journal_next.enc`, `quarantine/` | Staging & journals sealed under `SWMV` v1 (`selfware-mobile:v1:migration-tx`, `rotation-journal`, `rotation-journal-next`, `quarantine-meta`) | Exclusive lock, pre-mutation backups, staged payloads, dual-key rotation journals, quarantined unreadable files |

### Native Key Storage Architecture (iOS Keychain & Android StrongBox)

- **iOS (`SelfwareKeychainVaultKey` in `SelfwareCore.swift`)**:
  - Primary slot: `kSecClassGenericPassword`, `service = "design.selfware.substrate.vault"`, `account = "aes256-master-key-v1"`, `kSecAttrAccessibleAfterFirstUnlockThisDeviceOnly`, `kSecAttrSynchronizable = false`.
  - macOS / iOS Simulator dev fallback: `0o600` backup-excluded file `.selfware-macos-preview.key` / `.selfware-ios-simulator.key` (physical iOS devices never use file fallback).
  - Pending rotation slot (Section 5): `account = "aes256-master-key-pending"` (`ThisDeviceOnly`, `kSecAttrSynchronizable = false`).
- **Android (`StrongBoxKeystoreManager` in `StrongBoxKeystoreManager.kt`)**:
  - Hardware wrapping key: `AndroidKeyStore` AES-256-GCM alias `design.selfware.substrate.vault.wrap.v1` (StrongBox with automatic KeyMint TEE fallback).
  - Primary slot: `noBackupFilesDir/selfware_vault_key_v1.gcm` (`iv[12] || ciphertext || tag[16]`).
  - Pending rotation slot (Section 5): `noBackupFilesDir/selfware_vault_key_pending.gcm` wrapped under the same `AndroidKeyStore` alias.
  - Companion aliases: `...pq.kem.v2`, `...pq.dsa.v2`, `...pq.attest.v2`, and `SocialByoTokenKeystoreStore` (`design.selfware.substrate.social.byo.v1` -> `selfware_social_byo_v1.gcm`).

---

## 3. Step-by-Step Migration Lifecycle & Crash Recovery

`MigrationEngine` (`crates/selfware-mobile/src/migrations.rs`) coordinates all vault schema transitions from legacy pre-manifest vaults (`v1`) to `CURRENT_VAULT_SCHEMA_VERSION` (`2`) and beyond.

### 3.1 Binary Header & Schema Version Distinction (`DowngradeUnsupported` vs `TamperDetected`)

To prevent older binaries from misclassifying valid future-version data as corruption (or worse, overwriting it), version validation is strictly separated from authentication failures:

| Condition | Result Variant | Meaning & Action |
|---|---|---|
| `SWMV` magic mismatch, length `< 33`, GCM tag mismatch, AAD mismatch, or `version == 0` | `VaultError::TamperDetected` | Cryptographic/structural corruption; quarantine eligible for `prefs`/`triggers` if configured |
| `blob[4] > VAULT_FORMAT_VERSION` (binary header) or `schema_version > MAX_SUPPORTED` (checked after AEAD succeeds!) | `VaultError::DowngradeUnsupported` / `MigrationError::DowngradeUnsupported` | Valid ciphertext created by a newer app release; **fail closed, zero writes, zero quarantine** |
| Missing `schema_version` in legacy v1 JSON, or bare `Vec<LocalTriggerRule>` array | Accepted via `#[serde(default = "default_schema_v1")]` / `Value::Array` reader | Valid legacy `v1` artifact eligible for idempotent `v1 -> v2` stamping |

AEAD verification **always** executes before parsing JSON or inspecting `schema_version` inside encrypted payloads (`load_bundle_envelope`, `load_data`, `rollback_to_version`, `UserPreferencesStore::load_or_default`, `LocalTriggerStore::load_or_default`, `MigrationEngine::load_manifest`).

### 3.2 Migration Execution Steps

1. **Read-Only Health Triage (`MigrationEngine::inspect_vault_health`)**:
   - Performs zero disk writes and acquires no locks.
   - Reports `detected_vault_schema`, `manifest_present`, `key_epoch`, `needs_migration`, `downgrade_blocked`, `interrupted_migration_present`, `interrupted_key_rotation_present`, `quarantined_files`, and `unreadable_stores`.
2. **Exclusive Lock & Pre-Flight (`MigrationLockGuard::acquire`)**:
   - Opens `<vault_root>/.migration.lock` with `O_CREAT | O_EXCL | O_NOFOLLOW` (`0o600`). Contention fails immediately with `MigrationError::LockContended`.
   - Rejects zeroized keys (`WeakKey`) and symlinked paths (`Io`).
   - Fails closed before recovery/quarantine if `rotation_journal.enc` or `rotation_journal_next.enc` is present (callers must run `recover_vault_key_rotation` first so `K_new`-encrypted stores are never quarantined under `K_old`).
   - Recovers any pre-existing `migration_staging/active_tx.enc` before inspecting targets.
   - Scans `vault_manifest.enc`, `quarantine/*.meta.enc`, all non-ephemeral `apps/<id>/{bundle.enc, data.enc, snapshots/*.enc}` (including `HealthTimelineRecord.schema_version`), `prefs`, `triggers`, `md_workspaces/*/workspace.enc`, `assistant/threads/*.enc`, `workspaces/*`, and `identity/pq_root_v2.enc` for `DowngradeUnsupported` and symlink `Io` **before** executing any `quarantine_corrupt_file` mutation. If any newer schema is found, aborts immediately with zero mutations and zero `quarantine/` writes.
   - Excludes `burnable_confidant` (`is_ephemeral_only_app_id`).
3. **Corruption Quarantine (Opt-In `MigrationOptions::quarantine_unreadable_stores`)**:
   - If `prefs/user_prefs_v1.enc` or `triggers/rules_v1.enc` fails decryption, JSON parsing, or domain validation (and is NOT `DowngradeUnsupported` or symlink `Io`):
     - When `quarantine_unreadable_stores == false`: fails closed with the underlying error; corrupt file remains intact on disk.
     - When `quarantine_unreadable_stores == true`: atomically copies raw bytes to `quarantine/<ts>_<rand>_<safe_name>.corrupt`, writes encrypted `QuarantinedArtifact` metadata to `quarantine/<ts>_<rand>_<safe_name>.meta.enc` (`AAD: selfware-mobile:v1:quarantine-meta`), zero-wipes the original corrupt path, and reports the artifact in `VaultMigrationReport.quarantined_files`.
4. **Pre-Mutation Backup (`migration_staging/<tx_id>/backup/`)**:
   - Copies raw ciphertext bytes of every target file (plus existing `vault_manifest.enc` if present) into `migration_staging/<tx_id>/backup/` and records each SHA-256 digest (`before_sha256`).
5. **Idempotent Pure Upgraders (`v1 -> v2`) & Staging (`migration_staging/<tx_id>/staged/`)**:
   - `prefs/user_prefs_v1.enc`: stamps `schema_version = 1` if missing and validates all 8 keys via `UserPreferences::validate_all`.
   - `triggers/rules_v1.enc`: converts legacy bare `Vec<LocalTriggerRule>` array into `LocalTriggerFileEnvelope { schema_version: 1, rules }`, enforcing `MAX_LOCAL_TRIGGER_RULES`, `validate_trigger_id`, and non-ephemeral target check.
   - `apps/<app_id>/data.enc`: stamps `schema_version = 1` on `MicroAppDataStore` (and on `HealthTimelineRecord` entries inside `medgemma_health_timeline`).
   - `vault_manifest.enc`: creates or updates `VaultManifest` (`vault_schema_version = 2`, sub-store versions, `MigrationReceipt` with `checksum_before` and `checksum_after`).
   - Every staged ciphertext is decrypted, parsed, and domain-validated **before** touching any live file, then `active_tx.enc` is written with `phase = Staged`.
6. **Atomic Swap, Verification & Cleanup**:
   - Transitions `active_tx.enc` to `phase = Swapping`.
   - Atomically swaps each staged file into its live path (`atomic_write_file_confined`), ending with `vault_manifest.enc`.
   - Verifies post-swap `MigrationEngine::load_manifest` matches `CURRENT_VAULT_SCHEMA_VERSION`.
   - Marks `active_tx.enc` `Committed`, wipes `migration_staging/<tx_id>/` + `active_tx.enc`, and releases `.migration.lock`.

### 3.3 Crash Recovery Matrix

| Crash Window | `active_tx.enc` Phase | Live Files State | Recovery Behavior on Next Open / Migrate |
|---|---|---|---|
| During backup or staging | `Preparing` / `BackedUp` / `Staged` | 100% untouched | Delete `migration_staging/<tx_id>/` and `active_tx.enc`; re-run migration cleanly |
| Mid-swap (partial live writes) | `Swapping` | Mixed old/new ciphertexts | Restore all `had_original == true` live targets from `backup/` (verifying `before_sha256`), unlink newly created targets without originals, clean staging, then re-run |
| Post-swap, pre-manifest-commit | `Swapping` (live files already swapped) | Live files updated, manifest old/missing | Since `manifest_matches_after == false`, deterministically roll back live targets from `backup/` and re-run `v1 -> v2` atomically |
| Post-manifest-commit, pre-cleanup | `Swapping` (all live + manifest match `after_sha256`) or `Committed` | Fully migrated | Verify `after_sha256` + manifest `to_version`, skip rollback, wipe `migration_staging/<tx_id>/` and `active_tx.enc` |

---

## 4. Per-App Evolution (`DataMigrationSpec`), Paired Snapshots & `WorkspaceCommit` Compatibility

### 4.1 Paired `bundle.enc` + `data.enc` Snapshots

- **Why `put_or_upgrade_bundle` vs `save_bundle` differ**:
  - `save_bundle` is used by interactive UI morphing (`voice_router::build_or_edit_with_rollback`) where users append records *after* morphing `v1 -> v2` and may roll back the UI `v2 -> v1` while keeping records added during `v2` (`tests/e2e_substrate_suite.rs:t4_01_02_03`). Therefore `save_bundle` continues snapshotting `snapshots/v<prev>.enc` only.
  - `put_or_upgrade_bundle` (used by `default_app_scaffolds` and explicit app schema upgrades) snapshots **both** `snapshots/v<prev>.enc` (AAD `selfware-mobile:v1:<app_id>:snapshot`) and `snapshots/v<prev>.data.enc` (AAD `selfware-mobile:v1:<app_id>:data_snapshot`) before committing the new version.
  - `list_snapshot_versions` strictly matches `v<u64>.enc` and ignores `v<u64>.data.enc`.
- **Atomic Paired Rollback (`rollback_to_version` / `rollback_latest`)**:
  1. Decrypt & verify `snapshots/v<version>.enc` (`verify_envelope_integrity` + `env.version == version`).
  2. If `snapshots/v<version>.data.enc` exists, decrypt (`data_snapshot` AAD), validate `schema_version` & `app_id`, and stage re-encrypted `data.enc` cipher **before** mutating live files.
  3. Snapshot current intact `bundle.enc` (and `data.enc` when performing a paired rollback) to `v<current>.enc` / `v<current>.data.enc` for lossless forward/backward navigation.
  4. Atomically swap `bundle.enc` and (if paired snapshot existed) `data.enc`. When rolling back to a legacy or `save_bundle`-only snapshot without `v<version>.data.enc`, live `data.enc` is preserved untouched.

### 4.2 Declarative `DataMigrationSpec` for Future App Data Evolutions

When a future Micro-App bundle upgrade (`v_k -> v_{k+1}`) alters record schemas in `data.enc`, the upgrade executes inside `put_or_upgrade_bundle` with a declarative `DataMigrationSpec`:
- **Supported pure deterministic transforms**:
  1. `RenameCollection { from, to }`
  2. `RenameField { collection, from_key, to_key }`
  3. `BackfillDefault { collection, key, default_value }`
  4. `NormalizeCanonicalSi { collection }` (delegating to `markdown_context::normalize_canonical_record`)
- **Execution invariant**: `put_or_upgrade_bundle` captures `snapshots/v<prev>.enc` + `snapshots/v<prev>.data.enc` *first*, transforms `MicroAppDataStore` in memory, validates all records against the new bundle's `swl_workflow.guardrails`, increments `store.revision`, and atomically writes `bundle.enc` + `data.enc`.

### 4.3 `WorkspaceCommit` Historical Preimage Immutability

In `workspace_scm.rs:2058`, `compute_commit_id` hashes `schema_version.to_le_bytes()` directly into the content-addressed `commit_id` SHA-256 digest, and `WorkspaceCommitPqAttestation` signs `commit_id` with `ML-DSA-65`.
- **Invariant**: Historical `workspaces/<ws_id>/commits/<cid>.enc` blobs MUST **never** be rewritten in place to bump `schema_version`, as doing so would break content addressing and invalidate PQ signatures.
- **Compatibility rule**: When `WORKSPACE_SCHEMA_VERSION` advances in future releases, `WorkspaceScm` readers must deserialize historical commits `1..=CURRENT` via versioned match arms, write new commits at `CURRENT`, and raise `DowngradeUnsupported` (replacing the current `schema_version != 1 -> TamperDetected` check in a future `workspace_scm.rs` release) when `schema_version > CURRENT`.

---

## 5. Live `rotate_vault_key` Protocol (Rust + iOS Keychain + Android StrongBox)

`EncryptedVault::rotate_vault_key(&mut self, new_key: Zeroizing<[u8; 32]>) -> Result<KeyRotationReceipt, VaultError>` re-encrypts the entire active vault key epoch (`k -> k + 1`) with crash recovery across both Rust files and native hardware keystores.

### 5.1 Re-Encryption Scope & Exact AAD Preservation

Every rotated artifact is decrypted with `K_old` and re-encrypted with `K_new` using a fresh random 96-bit nonce and its **exact original AAD**:
- `apps/<app_id>/bundle.enc` (`selfware-mobile:v1:<app_id>:bundle`)
- `apps/<app_id>/data.enc` (`selfware-mobile:v1:<app_id>:data`)
- `apps/<app_id>/snapshots/v<N>.enc` (`selfware-mobile:v1:<app_id>:snapshot`)
- `apps/<app_id>/snapshots/v<N>.data.enc` (`selfware-mobile:v1:<app_id>:data_snapshot`)
- `workspaces/index.enc` (`selfware-mobile:v1:ws-registry`)
- `workspaces/<ws_id>/meta.enc` (`selfware-mobile:v1:ws:<ws_id>:meta`)
- `workspaces/<ws_id>/blobs/<sha256>.enc` (`selfware-mobile:v1:ws:<ws_id>:blob:<sha256>`)
- `workspaces/<ws_id>/commits/<cid>.enc` (`selfware-mobile:v1:ws:<ws_id>:commit:<cid>`)
- `prefs/user_prefs_v1.enc` (`selfware-mobile:v1:user-prefs`)
- `triggers/rules_v1.enc` (`selfware-mobile:v1:local-triggers:rules`)
- `identity/pq_root_v2.enc` (`selfware-mobile:v2:pq-identity:root`)
- `md_workspaces/<scope_id>/workspace.enc` (`selfware-mobile:v1:md_workspace:<scope_id>`)
- `assistant/threads/<thread_id>.enc` (`selfware-mobile:v1:assistant:thread:<thread_id>`)
- `quarantine/<ts>_<rand>_<name>.meta.enc` (`selfware-mobile:v1:quarantine-meta`)
- `vault_manifest.enc` (`selfware-mobile:v1:vault-manifest`, bumping `key_epoch = k + 1`)

**Excluded**: `exports/` (contains PQ `ML-KEM-768`-encrypted `.swbk1.json` archives and user-requested plaintext `.csv`/`.json`/`.md` exports), raw `quarantine/*.corrupt` payloads, `migration_staging/`, and `.migration.lock`.

### 5.2 Dual-Journal 2-Phase Native Key-Epoch Handoff

Because overwriting the single Keychain/StrongBox slot *before* Rust finishes risks losing `K_old` mid-swap, and overwriting *after* without a pending slot risks losing `K_new` on crash, native shells and Rust coordinate via a 2-phase protocol:

1. **Native Pending Slot Provisioning**:
   - **iOS (`SelfwareKeychainVaultKey`)**: Generate 32B `K_new` with `SecRandomCopyBytes`; write to `account = "aes256-master-key-pending"` (`kSecAttrAccessibleAfterFirstUnlockThisDeviceOnly`, `kSecAttrSynchronizable = false`) while retaining `aes256-master-key-v1` (`K_old`).
   - **Android (`StrongBoxKeystoreManager`)**: Generate 32B `K_new`, wrap via `AndroidKeyStore` alias `design.selfware.substrate.vault.wrap.v1`, and atomically write `noBackupFilesDir/selfware_vault_key_pending.gcm` while retaining `selfware_vault_key_v1.gcm` (`K_old`).
2. **Rust Staged Re-Encryption & Dual Journals**:
   - Acquire `.migration.lock`.
   - Stage `backup/` (`K_old` ciphertexts) and `staged/` (`K_new` ciphertexts, roundtrip-verified) under `migration_staging/rot_<tx_id>/`.
   - Write **both** `rotation_journal.enc` (encrypted under `K_old`, AAD `selfware-mobile:v1:rotation-journal`) and `rotation_journal_next.enc` (encrypted under `K_new`, AAD `selfware-mobile:v1:rotation-journal-next`) at `phase = Staged`, then `phase = Swapping`.
   - Atomically swap all `staged/` files into live paths, verify every live path decrypts under `K_new`, zeroize `K_old` in `EncryptedVault`, remove journals + staging dir, and return `KeyRotationReceipt`.
3. **Native Promotion**:
   - Only after Rust returns `Ok(KeyRotationReceipt)`: promote `K_pending` -> primary (`aes256-master-key-v1` / `selfware_vault_key_v1.gcm`) and zero-overwrite/delete the pending slot.
4. **Startup Crash Recovery (when native observes both primary `K_old` and `K_pending` at launch)**:
   - Native opens `EncryptedVault` with `K_old` and calls `vault.recover_vault_key_rotation(Some(K_pending))`:
     - If `rotation_journal_next.enc` authenticates under `K_pending`, Rust finishes swapping any remaining files from `staged/`, cleans journals, switches `self` to `K_pending`, and returns `Ok(true)` — native then promotes `K_pending` to primary.
     - Otherwise, if `rotation_journal.enc` authenticates under `K_old`, Rust rolls back from `backup/` to `K_old` and cleans journals — native deletes `K_pending`.
     - If neither journal exists (crash occurred before Rust started), native simply deletes `K_pending` and proceeds with `K_old`.

---

## 6. Mutating `swbk1` Backup Restore Protocol & Conflict Policies (`vault_backup.rs`)

`vault_backup.rs` currently provides `prepare_export_backup_preview`, `confirm_and_seal_swbk1_backup`, `verify_swbk1_backup`, and `restore_dry_run_swbk1_backup`. Extending this to mutating restore (`confirm_and_restore_swbk1_backup`) follows four strict rules:

1. **Biometric Proof & Verification Gate**:
   - Verify `Swbk1BackupFile` (`ML-DSA-65` manifest signature + `ML-KEM-768` + `AES-256-GCM` decryption + `Swbk1BackupPayload.schema_version <= CURRENT`).
   - Require `BiometricApprovalProof::validate_for_intent` bound to `(archive_id, conflict_policy)` (`0 B` cloud egress).
2. **Explicit Conflict Policies (`RestoreConflictPolicy`)**:
   - `SkipNewerInstalled`: If an app already exists locally with `installed.version >= backup.version`, skip overwriting that app and record it in `RestoreReport.skipped_newer_apps`.
   - `OverwriteWithSnapshotBackup`: Snapshot the currently installed `bundle.enc` + `data.enc` (`snapshots/v<installed>.enc` + `v<installed>.data.enc`) first, then restore the backup app's `bundle.enc` and `data.enc` atomically.
3. **Clinical `lock=1` & Ephemeral Protection**:
   - Unconditionally exclude `is_ephemeral_only_app_id` (`burnable_confidant`).
   - For `is_vision_mutation_locked_app_id` apps (`lock=1`), reject any restore payload whose `bundle.layout_lock != true` or whose schema fails `validate_micro_app_bundle`, preserving clinical safety guardrails.
4. **Pre-Restore Vault Snapshot**:
   - Before mutating any live file (`apps/`, `prefs/`, `triggers/`), capture a pre-restore staging backup in `migration_staging/` (or a pre-restore `.swbk1.json` snapshot) so interrupted restores roll back cleanly.

---

## 7. Startup Corruption Quarantine & Triage (`ffi.rs` Remediation for M3)

Previously, `crates/selfware-mobile/src/ffi.rs:275-278` opened stores via:
```rust
let user_prefs = UserPreferencesStore::load_or_default(&vault).unwrap_or_else(|_| UserPreferencesStore::new());
let local_triggers = LocalTriggerStore::load_or_default(&vault).unwrap_or_else(|_| LocalTriggerStore::new());
```
This created a **silent-overwrite data-loss hazard**: if decryption or JSON parsing failed, `sw_mobile_init` discarded the error, kept an empty default store in RAM, and silently overwrote the user's on-disk file on the next `set()` or `create_rule()`.

### Target M3 Integration Design

1. **Pre-Handle Health & Migration Pass in `sw_mobile_init`**:
   - First call `MigrationEngine::inspect_vault_health(&vault)`:
     - If `health.downgrade_blocked == true`: **fail closed** (return `NULL` / structured error — never let an older binary mutate a newer vault).
   - Call `MigrationEngine::migrate_vault(&vault, &MigrationOptions { quarantine_unreadable_stores: true })`:
     - Upgrades any legacy `v1` vault/stores cleanly to `v2` (`vault_manifest.enc` created/updated).
     - Moves any corrupt `prefs/user_prefs_v1.enc` or `triggers/rules_v1.enc` into `quarantine/<ts>_<rand>_<name>.corrupt` + `.meta.enc` and records `QuarantinedArtifact` in `VaultMigrationReport.quarantined_files`.
   - Store the resulting `VaultMigrationReport` (and `VaultHealthStatus`) inside `SwMobileHandle` so M3's `sw_mobile_vault_migration_status_json(handle)` surfaces any `quarantined_files` or `recovered_interrupted_tx` non-silently to the native UI.
   - Load `UserPreferencesStore::load_or_default(&vault)` and `LocalTriggerStore::load_or_default(&vault)` **explicitly** after migration/quarantine (never `.unwrap_or_else`), failing closed if an unexpected I/O or downgrade error occurs.

---

## 8. Security & Privacy Invariants Checklist

- [x] Zero SQLite / Room / CoreData / `UserDefaults` / `SharedPreferences` dependencies.
- [x] Zero cloud egress (`0 B` across `inspect_vault_health`, `migrate_vault`, `rotate_vault_key`, and workspace/thread vault I/O).
- [x] `burnable_confidant` and `Burnable` assistant threads never persisted to disk.
- [x] `O_NOFOLLOW` + lexical confinement (`verify_confined_path_no_symlinks`) enforced on every new path (`migrations.rs`, `md_workspaces/`, `assistant/threads/`, `quarantine/`, `migration_staging/`).
- [x] `EncryptedVault::cryptographic_wipe_all` sweeps `apps/`, `workspaces/`, `exports/`, `identity/`, `triggers/`, `prefs/`, `md_workspaces/`, `assistant/`, `migration_staging/`, `quarantine/`, `.migration.lock`, and root `*.enc`/`.tmp.*` files before zeroizing the key.
