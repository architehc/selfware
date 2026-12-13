# Selfware Mobile — Unified Substrate Architecture Overview (R1 + R2 + R3)

**Status**: Unified Architecture Overview & Integration Contract (`release/v0.9.17-mobile`)  
**Pure-Rust Core Crate**: `crates/selfware-mobile/` (`#![deny(missing_docs)]`, `staticlib` + `cdylib` + `rlib`, zero network/SQLite crates)  
**Pillar Specifications**:
- **R1 (End-to-End App Workflow & Plain-Language Permissions)**: `docs/mobile/MOBILE_E2E_WORKFLOW_AND_PERMISSIONS_SPEC.md` (`src/privacy.rs`)
- **R2 (Data Layer & Crash-Atomic Migrations)**: `docs/mobile/DATA_LAYER_AND_MIGRATIONS_SPEC.md` (`src/migrations.rs`, `src/vault.rs`, `src/user_prefs.rs`, `src/local_triggers.rs`, `src/health_diagnostics.rs`, `src/markdown_context.rs`, `src/workspace_scm.rs`, `src/vault_backup.rs`)
- **R3 (Deep Assistant with Best Intentions)**: `docs/mobile/DEEP_ASSISTANT_ARCHITECTURE_SPEC.md` (`src/assistant.rs`)
- **Existing Foundation Docs**: `docs/mobile/DISCLAIMER.md`, `docs/mobile/PERMISSION_GUIDES.md`, `docs/mobile/SACRED_SPACE_SAFE_POLICY.md`, `docs/mobile/DEVICE_CAPABILITY_MATRIX.md`, `docs/mobile/PHONE_TOOLING_PROMPTS.md`, `docs/mobile/LAYERED_DEVICE_TEST_REPORT.md`

---

## 1. Executive Scope & Delivery Decision (Acceptance Criteria Compliance)

This release (`release/v0.9.17-mobile`) intentionally delivers a verified two-tier split matching the repository's verification boundaries:

1. **Implemented & Verified in Pure Rust + C99 FFI (`crates/selfware-mobile/`)**:
   - **R1 Plain-Language Permissions & Policy Gate**: `SacredSpaceDisclaimerPayload`, `PlainLanguagePermissionCard`, `PlainLanguagePermissionGuide`, `evaluate_sacred_space_policy_for_turn` (wired fail-closed into `sw_mobile_voice_command_with_context` and `sw_mobile_build_or_edit_micro_app`), and C99 exports `sw_mobile_sacred_space_disclaimer_json`, `sw_mobile_permission_guide_json`, and `sw_mobile_permission_cards_json`.
   - **R2 Data Layer & Crash-Atomic Migrations**: `vault_manifest.enc`, `MigrationEngine` (`inspect_vault_health`, `migrate_vault`, `quarantine/`, `DowngradeUnsupported`), explicit `schema_version` on all mutable stores, paired `bundle.enc` + `data.enc` snapshots, crash-recoverable `rotate_vault_key`, persisted `SovereignMarkdownWorkspace`, `sw_mobile_init` startup triage (removing silent `unwrap_or_else` overwrites), and `sw_mobile_vault_migration_status_json`.
   - **R3 Deep Assistant with Best Intentions**: `assistant.rs` (`execute_assistant_turn`, `manage_assistant_thread`, `burn_assistant_thread`, `BestIntentionsAssessment`, measured `<= 600`-token working memory, `GroundedRetriever` + `verify_grounded_answer`, `EncryptedVault` vs RAM-only `Burnable` threads) and C99 exports `sw_mobile_assistant_turn_json`, `sw_mobile_assistant_thread_json`, and `sw_mobile_assistant_burn_thread_json`.
   - Verified locally via `cargo fmt --check`, `cargo clippy -p selfware-mobile --all-targets -- -D warnings`, `RUSTDOCFLAGS="-D warnings" cargo doc -p selfware-mobile --no-deps`, `cargo test -p selfware-mobile --lib`, `prompt_policy_rubric`, and `e2e_substrate_suite`.
2. **Specified & Ready for Native Shell Follow-Up (`mobile/ios/` & `mobile/android/`)**:
   - SwiftUI (`SelfwareCore.swift`, `SelfwareSubstrateUI`, `Info.plist`, `PrivacyInfo.xcprivacy`) and Jetpack Compose (`selfware_jni.c`, `SelfwareCoreJni.kt`, `MainActivity.kt`, `AndroidManifest.xml`) integrations, plus rebuilding staged `SelfwareCore.xcframework` / `jniLibs/arm64-v8a/libselfware_mobile.so` and syncing `c_selfware_mobile.h` (flagged below in §6), are provided as exact concrete follow-up specifications rather than unverified native binary edits, because headless CI validates the Rust crate and C99 ABI.

---

## 2. Layered Architecture & Module Map

```
+-----------------------------------------------------------------------------------+
| Layer 4: Declarative UI, Native Bridges & C99 ABI                                 |
|  - micro_app.rs (25 120Hz widgets, 10 SWL actions), runtime.rs, layout*.rs        |
|  - app_archetype_catalog.rs (100 parametric archetypes, OKLCH contrast, sculptor) |
|  - ffi.rs + include/selfware_mobile.h (crash-safe extern "C" JSON bridge)         |
+-----------------------------------------------------------------------------------+
                                        |
+-----------------------------------------------------------------------------------+
| Layer 3: On-Device Neural, Measured Context & Deep Assistant (R3)                 |
|  - assistant.rs (8-stage pipeline, BestIntentionsAssessment, Burnable vs Vault)   |
|  - neural.rs (FunctionGemma 270M IT + LFM3-1.7B GSQ-RCO + MedGemma 2 E4B)         |
|  - markdown_context.rs (INTENT/CANONICAL/CONTEXT/EVOLUTION_LOG, MC1-MC4 <= 600t)  |
|  - sovereign_vfs.rs (GroundedRetriever BM25 + verify_grounded_answer badges)      |
|  - jepa_predictor.rs (<128 KiB, 0 decode tokens) + clarification.rs               |
+-----------------------------------------------------------------------------------+
                                        |
+-----------------------------------------------------------------------------------+
| Layer 2: Sovereign Air-Gap Privacy, Sacred-Space Policy & Permissions (R1)        |
|  - privacy.rs (PrivacyMode, PrivacyLedger, Sacred-Space policy gate, plain cards) |
|  - peripherals.rs (12 mobile hardware HAL interfaces, deny-by-default grants)     |
|  - social_airlock.rs (<UNTRUSTED_SOCIAL_FEED> quarantine + DLP sanitizer)         |
|  - health_diagnostics.rs + medical_templates.rs (RedFlagUrgencyEvaluator, locks)  |
+-----------------------------------------------------------------------------------+
                                        |
+-----------------------------------------------------------------------------------+
| Layer 1: AES-256-GCM Vault, Crash-Atomic Migrations & PQ Identity (R2)            |
|  - vault.rs (SWMV v1 AES-256-GCM, O_NOFOLLOW, paired snapshots, thread blobs)      |
|  - migrations.rs (vault_manifest.enc, staging tx, quarantine/, rotate_vault_key)  |
|  - user_prefs.rs, local_triggers.rs, workspace_scm.rs, vault_backup.rs (Swbk1)    |
|  - pq_identity.rs (FIPS 203 ML-KEM-768, FIPS 204 ML-DSA-65, swpq1/swpqs1)         |
+-----------------------------------------------------------------------------------+
```

---

## 3. End-to-End Request & Lifecycle Data Flow

1. **Cold Boot (`sw_mobile_init`)**:
   - Native shell unlocks the 32-byte vault key via iOS Keychain (`kSecAttrAccessibleAfterFirstUnlockThisDeviceOnly`) or Android StrongBox (`EncryptedVault`).
   - `sw_mobile_init` runs in strict order:
     1. `vault.recover_vault_key_rotation(None)` (recovers any interrupted `rotation_journal*.enc` BEFORE migration inspects staging)
     2. `MigrationEngine::inspect_vault_health(&vault)` (fails closed on `downgrade_blocked`)
     3. `MigrationEngine::migrate_vault(&vault, &MigrationOptions { quarantine_unreadable_stores: true })` (crash-atomic `v1 -> v2` upgrade + quarantines corrupt `prefs`/`triggers` instead of silently overwriting them)
     4. Post-migration `inspect_vault_health(&vault)`
     5. Explicit `UserPreferencesStore::load_or_default(&vault)` & `LocalTriggerStore::load_or_default(&vault)`
   - Zero OS hardware/network permission dialogs fire at boot.
2. **Welcome & Just-in-Time Permissions (R1)**:
   - First launch renders `sw_mobile_sacred_space_disclaimer_json()` (`0 B` egress, 3 plain-language pledges + non-advisory notice).
   - At moment of feature need, `sw_mobile_permission_guide_json(handle, task)` / `sw_mobile_permission_cards_json(handle)` returns plain-language cards (`why_needed`, `what_stays_local`, `if_denied_fallback`) with zero raw `snake_case` tokens. Denying OS permission routes cleanly to the encrypted sandbox preview.
3. **Policy-Gated Turn Execution (R1 + R3)**:
   - `sw_mobile_voice_command_with_context` and `sw_mobile_build_or_edit_micro_app` enforce `evaluate_sacred_space_policy_for_turn` fail-closed before routing/synthesis (preserving `persona_id`/`persona_caption` on voice abstentions), and `sw_mobile_voice_command_with_context` quarantines untrusted/policy-violating `vision_digest` OCR payloads fail-closed (`tools_disabled: true`, `tool: "none_safety_abstained"`).
   - `sw_mobile_assistant_turn_json` runs the 8-stage `execute_assistant_turn` pipeline: taint firewall -> Sacred-Space gate -> `BestIntentionsAssessment` -> `<= 600`-token measured context assembly -> `FunctionGemma` / `LFM3` or honest `DeterministicFallback` -> `verify_grounded_answer` -> `EncryptedVault` (`assistant/threads/<id>.enc`) or RAM-only `Burnable` storage -> `AssistantResponseEnvelope`.
4. **Lifecycle Events & Panic Shred**:
   - `sw_mobile_on_lifecycle_event` pauses GPU/releases weight pages on `Background`/`MemoryWarning` and immediately calls `burn_all_ephemeral()` on `AssistantSessionManager.burnable_threads`; `enforce_burnable_ttl_if_expired` sweeps expired `burnable_tracker` and active foreground `burnable_threads` (`DEFAULT_BURNABLE_THREAD_TTL_SECS = 1800`).
   - `sw_mobile_assistant_burn_thread_json`, `sw_mobile_health_burn_ephemeral_json`, `sw_mobile_health_wipe_all_json`, and `sw_mobile_pq_shred_identity_json` overwrite files with zeros, unlink, and zeroize RAM buffers (`Zeroize`, including active `burnable_threads` on health wipe/burn).

---

## 4. Cross-Pillar Security & Privacy Invariants Matrix

| Invariant | R1 Enforcement (`privacy.rs`) | R2 Enforcement (`vault.rs` / `migrations.rs`) | R3 Enforcement (`assistant.rs` / `ffi.rs`) |
|---|---|---|---|
| **`0 B` Post-Download Cloud Egress** | `PrivacyMode::SovereignDeviceOnly` default; `BlockCloudEgress` gate | Zero HTTP/SQLite crates; local `SWMV` v1 + `Swbk1` backups | `cloud_egress_bytes == 0` on every turn, thread op, and burn receipt |
| **Forward-Incompatible Downgrade Protection** | `PrivacyLedger` mode gating | `check_json_schema_version` + `DowngradeUnsupported` in `VaultHealthStatus` | `sw_mobile_init` fails closed if `downgrade_blocked`; thread load fails on `schema_version > 1` |
| **No Silent Corruption Overwrite** | — | `MigrationOptions { quarantine_unreadable_stores: true }` moves bad files to `quarantine/` | `sw_mobile_init` runs migration/quarantine BEFORE explicit `load_or_default` (`?` fail-closed) |
| **Ephemeral & Burnable Isolation** | `is_ephemeral_only_app_id` (`burnable_confidant`) | Rejected by `save_assistant_thread_json`/`load_assistant_thread_json`/`delete_assistant_thread` (`burnable_confidant` + `burnable*`), `SovereignMarkdownWorkspace::save_to_vault`, `GroundedRetriever` | `is_ephemeral_thread_id` rejects `EncryptedVault` & blocks `Burnable` shadowing; `Burnable` writes `0 B` to disk & zeroizes on `Background`/`MemoryWarning`/`health_wipe_all`/`Drop`/TTL |
| **Untrusted Ingress Quarantine** | Zero-width/BiDi/invisible stripping + homoglyph folding + URL detection | `ContextMdDoc` `MC2` taint firewall | `<UNTRUSTED_*>` / BiDi / invisible / confusable / OCR injection forces `tools_disabled = true`, skips executable rules & history, and gates `vision_digest` in voice FFI |
| **Symlink & Path Confinement** | Denied paths + traversal guard | `verify_confined_path_no_symlinks`, `O_NOFOLLOW`, `validate_scope_id` | Validated `thread_id`, `scope_id`, `active_app_id` on every FFI entrypoint |
| **Honest Status & Measured Budgets** | Plain-language availability status | Measured `VaultMigrationReport` + `KeyRotationReceipt` | `measure_context_tokens` `<= 600`, `TRUST_BADGE_*`, `InferenceMode::DeterministicFallback` |

---

## 5. Pre-Existing Header & Binary Sync Finding (`t4_08`)

During M3 verification (`e2e_substrate_suite::t4_08_m4_binary_header_symbol_parity_and_r4_clean_cargo_manifests`), a pre-existing drift was observed **prior to M3 edits**:
1. `mobile/ios/SelfwareSubstrate/Sources/CSelfwareMobile/include/c_selfware_mobile.h` stopped at commit `61f996904` and lacks declarations added in `f2d38d9be`, `43c8b3a76`, and M3.
2. Untracked staged native binaries (`mobile/ios/SelfwareSubstrateApp/Frameworks/SelfwareCore.xcframework` and `mobile/android/SelfwareSubstrate/app/src/main/jniLibs/arm64-v8a/libselfware_mobile.so`, dated Dec 12) remain on disk without the newer Rust symbols.

**Action Required (M4 / Release Packaging)**: Sync `c_selfware_mobile.h` byte-for-byte with `crates/selfware-mobile/include/selfware_mobile.h`, and rebuild or clean the staged `SelfwareCore.xcframework` and `libselfware_mobile.so` via `scripts/mobile_simulator_validation.sh` before running `t4_08`.

---

## 6. Concrete Native Follow-Up Steps (iOS SwiftUI & Android Kotlin)

### 6.1 iOS (`mobile/ios/`)
1. **Header & Binary Sync**:
   - Copy `crates/selfware-mobile/include/selfware_mobile.h` -> `mobile/ios/SelfwareSubstrate/Sources/CSelfwareMobile/include/c_selfware_mobile.h` and rebuild `SelfwareCore.xcframework` via `mobile/ios/run_macos_preview.sh` / `scripts/mobile_simulator_validation.sh`.
2. **`SelfwareCore.swift` Wrapper Methods**:
   - Add 7 typed methods using existing `invokeStringOperation` + `checkFfiError` + `decode<T>`:
     - `sacredSpaceDisclaimerJson() -> SacredSpaceDisclaimerPayload` (`sw_mobile_sacred_space_disclaimer_json`)
     - `permissionGuideJson(task: String) -> PlainLanguagePermissionGuide` (`sw_mobile_permission_guide_json`)
     - `permissionCardsJson() -> [PlainLanguagePermissionCard]` (`sw_mobile_permission_cards_json`)
     - `vaultMigrationStatusJson() -> VaultMigrationStatusPayload` (`sw_mobile_vault_migration_status_json`)
     - `assistantTurnJson(_ request: AssistantTurnRequest) -> AssistantResponseEnvelope` (`sw_mobile_assistant_turn_json`)
     - `assistantThreadJson(_ request: AssistantThreadOpRequest) -> AssistantThreadOpResponse` (`sw_mobile_assistant_thread_json`)
     - `assistantBurnThreadJson(threadId: String?) -> AssistantBurnReceipt` (`sw_mobile_assistant_burn_thread_json`)
   - Extend `SelfwareKeychainVaultKey` with pending slot `"aes256-master-key-pending"` (`kSecAttrAccessibleAfterFirstUnlockThisDeviceOnly`, `kSecAttrSynchronizable = false`) for 2-phase `rotate_vault_key` promotion.
3. **`SelfwareSubstrateUI` & OS Manifest Parity**:
   - Wire first-launch `SacredSpaceDisclaimerPayload` sheet (`onboarding_accepted`), just-in-time `PlainLanguagePermissionCard` modal, Deep Assistant Thread sheet (encrypted vs `Burnable` toggle + 1-tap burn + trust badge + clarification chips), and startup `quarantined_files` recovery banner.
   - Replace raw `snake_case` tokens in `PrivacyLedgerView.swift`, add text-composer fallback on mic denial in `VoiceGuideEngine.swift`, sync the 10-model `PINNED_MOBILE_MODELS` catalog in `ModelManagerView.swift`, wire the 6 unreachable views, and align `Info.plist` + `mobile/store-submission/ios/PrivacyInfo.xcprivacy`.

### 6.2 Android (`mobile/android/`)
1. **`selfware_jni.c` & `SelfwareCoreJni.kt`**:
   - Include updated `"selfware_mobile.h"`, add 7 JNI C trampolines (`new_jstring_from_utf8` / `jstring_dup_utf8` / `sw_mobile_free_string`), and expose 7 `@JvmStatic external fun native*` methods + Kotlin client wrappers on `SelfwareSubstrateClient`:
     `nativeSacredSpaceDisclaimerJson`, `nativePermissionGuideJson`, `nativePermissionCardsJson`, `nativeVaultMigrationStatusJson`, `nativeAssistantTurnJson`, `nativeAssistantThreadJson`, `nativeAssistantBurnThreadJson`.
   - Extend `StrongBoxKeystoreManager.kt` with `noBackupFilesDir/selfware_vault_key_pending.gcm` for crash-recoverable key-epoch promotion.
2. **Compose UI & `AndroidManifest.xml`**:
   - Render First-Launch Disclaimer, pre-permission rationale modal, Deep Assistant Thread screen, and startup quarantine banner in `MainActivity.kt`.
   - Fix `forOfflineDictation` mic-denial fallback (`MainActivity.kt`), align `PINNED_MOBILE_MODELS` SHA-256/URLs (`ModelManagerScreen.kt`), add missing Compose screens (`DefaultAppScaffoldsScreen`, `SocialAirlockScreen`, `UserPreferencesSheet`, `LanPairingSetupCard`), and sync `AndroidManifest.xml` permissions (`BLUETOOTH_SCAN` `neverForLocation`, `NFC`, `ACCESS_FINE_LOCATION`, `USE_BIOMETRIC`, `POST_NOTIFICATIONS`, `HIGH_SAMPLING_RATE_SENSORS`).
