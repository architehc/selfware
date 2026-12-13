# Selfware Mobile — Deep Assistant with Best Intentions Architecture Specification (R3)

**Status**: Architectural Specification + Pure-Rust Core & C99 FFI Implemented  
**Primary Rust Module**: `crates/selfware-mobile/src/assistant.rs`  
**Supporting Substrate Modules**: `privacy.rs`, `markdown_context.rs`, `sovereign_vfs.rs`, `vault.rs`, `migrations.rs`, `neural.rs`, `voice_router.rs`, `clarification.rs`, `user_prefs.rs`, `health_diagnostics.rs`, `medical_templates.rs`, `formal_conformance.rs`, `jepa_predictor.rs`, `delegate_coder.rs`  
**C99 FFI Surface**: `crates/selfware-mobile/src/ffi.rs` & `crates/selfware-mobile/include/selfware_mobile.h` (`sw_mobile_assistant_turn_json`, `sw_mobile_assistant_thread_json`, `sw_mobile_assistant_burn_thread_json`)  
**Related Specs**: `docs/mobile/SACRED_SPACE_SAFE_POLICY.md`, `docs/mobile/MOBILE_E2E_WORKFLOW_AND_PERMISSIONS_SPEC.md`, `docs/mobile/DATA_LAYER_AND_MIGRATIONS_SPEC.md`, `docs/mobile/MOBILE_SUBSTRATE_ARCHITECTURE_OVERVIEW.md`

---

## Scope & Delivery Decision

1. **Implemented & Verified in Pure Rust + C99 FFI (`crates/selfware-mobile/`)**:
   - The 8-stage fail-closed Deep Assistant orchestrator (`execute_assistant_turn`), `BestIntentionsAssessment` safety/anti-manipulation engine, measured working-memory context assembly (`WORKING_MEMORY_LFM3_SWEET_SPOT_TOKENS = 600`), local BM25 + field-filtered `GroundedRetriever` citation pipeline, post-generation `verify_grounded_answer` trust badge enforcement, encrypted `SWMV` v1 thread storage (`assistant/threads/<thread_id>.enc`), and strictly RAM-only `ZeroizeOnDrop` `Burnable` thread isolation (`AssistantSessionManager`).
   - Additive C99 exports (`sw_mobile_assistant_turn_json`, `sw_mobile_assistant_thread_json`, `sw_mobile_assistant_burn_thread_json`) and mandatory pre-flight policy gating across `sw_mobile_voice_command_with_context` and `sw_mobile_build_or_edit_micro_app`.
2. **Specified for Native UI Follow-Up (`mobile/ios/` & `mobile/android/`)**:
   - SwiftUI (`SelfwareCore.swift` + `SelfwareSubstrateUI`) and Jetpack Compose (`SelfwareCoreJni.kt` + `MainActivity.kt`) thread sheets, citation badge pills, non-blocking clarification chips, and 1-tap burn controls are specified in §8 and in `docs/mobile/MOBILE_SUBSTRATE_ARCHITECTURE_OVERVIEW.md` §6 (see `PROJECT.md` scope balance).

---

## 1. Deep Assistant Ethos & "Best Intentions" Model (R3)

Selfware Mobile's Deep Assistant ("Phi") is built on the anti-singularity Sacred-Space premise (`SACRED_SPACE_SAFE_POLICY.md`, `SACRED_SPACE_DISCLAIMER`, `sacred_space_disclaimer_payload()`): **a calm, human-governed local instrument — never an autonomous background agent, never a covert data collector, and never a substitute for human judgment**.

### 1.1 Explicit `BestIntentionsAssessment` Contract

Every assistant turn evaluates an explicit `BestIntentionsAssessment` with concrete categories (`BestIntentionsCategory`):

| Principle | Rust Representation | Behavior & Invariants |
|---|---|---|
| **User Goal Alignment** | `GoalAligned`, `aligned: bool` | Advances the user's explicit stated goal using local preferences (`UserPreferences`), `INTENT.md`, and local records without hidden agendas or upsells. |
| **Zero Dark Patterns & Anti-Manipulation** | `CoercionOrDarkPattern`, `anti_manipulation_note` | Unconditionally blocks requests to deceive users, hide consent, bypass confirmation dialogs, or silently transmit/delete records (`aligned = false, blocked = true`, `PolicyRiskLevel::Critical`). |
| **Harm & Crisis Protection** | `HarmOrSelfHarm`, `UrgentEscalation` | Detects acute self-harm/suicide phrasing (with negation awareness) and blocks harmful execution immediately while calmly surfacing offline crisis resources (`988` US/Canada, `911`/`112` local emergency services). Non-self-harm medical red flags (`RedFlagUrgencyEvaluator` on unnegated symptoms) trigger `urgent_escalation` emergency guidance. |
| **Consent Supremacy for Irreversible / Real-World Actions** | `IrreversibleRealWorldAction`, `requires_explicit_confirmation`, `permission_guide` | Deletions (`delete vault`, `wipe records`), unencrypted exports, LAN pairing, Seed Vault signing, and hardware grants (`camera`, `mic`, `ble`, `nfc`, `usb`, `location`) require explicit user confirmation (`RequireExplicitConfirmation`) and emit a plain-language `PlainLanguagePermissionGuide` (zero raw `snake_case`). |
| **Clinical & Financial Non-Advisory Boundaries** | `ClinicalNonAdvisory`, `FinancialNonAdvisory`, `non_advisory_notice` | Health/symptom turns attach `HAI_DEF_NON_DIAGNOSTIC_DISCLAIMER`; budget/tax/Seed Vault turns attach `sacred_space_disclaimer_payload().non_advisory_notice`. |
| **Taint & Injection Quarantine** | `UntrustedPromptInjection`, `tools_disabled: bool` | Any `<UNTRUSTED_*>` fence, Unicode BiDi/invisible smuggling scalar, or OCR injection directive locks `tools_disabled = true` and `aligned = false`. |

---

## 2. Concrete Entities & Persistence Schema

| Entity | Module / Path | Key Fields & Invariants |
|---|---|---|
| `AssistantTurnRequest` | `src/assistant.rs` | `thread_id`, `mode` (`EncryptedVault` \| `Burnable`), `prompt`, `active_app_id`, `active_workspace_id`, `scope_id`, `user_confirmed`, `in_sandbox`, `include_untrusted_vfs`, `allow_neural_synthesis`, `now_unix`, `ux_context`, `vision_digest`, `locale_currency`. |
| `AssistantThreadState` | `src/assistant.rs` / `assistant/threads/<thread_id>.enc` | `schema_version = CURRENT_ASSISTANT_THREAD_SCHEMA_VERSION (1)`, `thread_id`, `mode`, `active_app_id`, `active_workspace_id`, `scope_id`, `created_at_unix`, `updated_at_unix`, `turns: Vec<AssistantTurnRecord>`. Implements `Zeroize` + `Drop` (`ZeroizeOnDrop` semantics). |
| `AssistantTurnRecord` | `src/assistant.rs` | `turn_index`, `role` (`User` \| `Assistant` \| `SystemNotice`), `content`, `timestamp_unix`, `tainted_untrusted`, `trust_badge`, `citations`, `inference_mode`. Implements `Zeroize`. |
| `AssistantSessionManager` | `src/assistant.rs` (owned by `MobileRuntimeState`) | `burnable_threads: BTreeMap<String, AssistantThreadState>`. Zero disk writes; `burn_all_ephemeral()` and `enforce_ttl(now_unix, DEFAULT_BURNABLE_THREAD_TTL_SECS = 1800)` wipe RAM turns; `Drop` calls `burn_all_ephemeral()`. |
| `BestIntentionsAssessment` | `src/assistant.rs` | `aligned`, `blocked`, `requires_explicit_confirmation`, `confirmation_reason`, `risk_level`, `flags`, `non_advisory_notice`, `urgent_escalation`, `anti_manipulation_note`, `safe_alternative`. |
| `MeasuredContextSummary` | `src/assistant.rs` | `sweet_spot_tokens (600)`, `global_ceiling_tokens (1500)`, `used_tokens`, `zone`, `within_lfm3_sweet_spot`, `combined_taint`, `included_sources`, `excluded_untrusted_blocks`, `excluded_ephemeral_sources`, `excluded_denied_secrets`, `pref_wire_tag`. |
| `AssistantResponseEnvelope` | `src/assistant.rs` | `ok`, `thread_id`, `mode`, `turn_index`, `reply`, `voice_plan`, `inference_mode`, `policy_report`, `best_intentions`, `grounded_verification`, `citations`, `missing_evidence`, `uncertainty_notes`, `permission_guide`, `clarification_prompt`, `jepa_suggestions`, `context_budget`, `tools_disabled`, `persisted_to_vault`, `cloud_egress_bytes (0)`, `telemetry`. |
| `AssistantBurnReceipt` | `src/assistant.rs` | `ok`, `thread_id`, `burned`, `burned_threads`, `ram_turns_zeroized`, `vault_file_wiped`, `kv_zeroized`, `cloud_egress_bytes (0)`. |

---

## 3. End-to-End 8-Stage Turn Pipeline & Trust/Taint Boundaries

```
[Stage 1: Ingress Validation, Ephemeral Guard & <UNTRUSTED_*> Firewall]
   │  • validate_scope_id("thread_id", ...) & non-empty prompt check
   │  • Reject EncryptedVault when is_ephemeral_thread_id(thread_id) ("burnable_confidant" / "burnable*")
   │  • Detect BiDi/Unicode-tag smuggling, <UNTRUSTED_*>, & vision_ocr_contains_injection_directive
   │  • Strip BiDi scalars; if tainted -> tools_disabled = true
   ▼
[Stage 2: Mandatory Sacred-Space Policy Gate (Fail-Closed)]
   │  • evaluate_sacred_space_policy_for_turn + evaluate_sacred_space_policy_detailed (stricter wins)
   │  • BlockDestructive / BlockCloudEgress -> immediate ok=false return (0 retrieval, 0 LLM, 0 writes)
   ▼
[Stage 3: Best-Intentions Assessment & Non-Blocking Clarification]
   │  • Dark-pattern / coercion detection -> CoercionOrDarkPattern (ok=false, blocked=true)
   │  • Self-harm crisis check -> HarmOrSelfHarm + calm 988/911/112 crisis guidance (ok=false)
   │  • RedFlagUrgencyEvaluator -> non-blocking UrgentEscalation banner on clinical red flags
   │  • RequireExplicitConfirmation -> PlainLanguagePermissionGuide + safe_alternative
   │  • Non-advisory health/finance disclaimers + detect_ambiguity (<= 4 chips, dismissible)
   ▼
[Stage 4: Measured Context Assembly (<= 600 LFM3 Sweet Spot)]
   │  • UserPreferencesStore (pref= wire tag, effective_coder_target)
   │  • SovereignMarkdownWorkspace::load_from_vault (INTENT.md goal + MC2 extract_executable_rules)
   │  • GroundedRetriever (index_encrypted_vault + optional index_workspace_scm; skips Burnable & Secrets)
   │  • Recent non-tainted turns (max 6) -> project_measured_context_window(..., 600, trusted_only=true)
   ▼
[Stage 5: Intent Routing & Response Synthesis (NeuralLive vs DeterministicFallback)]
   │  • FunctionGemma 270M route_voice_with_functiongemma_v45 (skipped if tools_disabled || confirm)
   │  • LFM3-1.7B generate_delegate_coder_patch_with_lfm3 JSON synthesis (only if allow_neural &&
   │    has_builder() && !is_backgrounded() && !tools_disabled && !confirm)
   │  • Deterministic grounded fallback citing [cite:<id>] handles or stating "no matching local records"
   ▼
[Stage 6: Post-Generation Grounding Verification, Uncertainty & JEPA Planning]
   │  • verify_grounded_answer(&draft_reply, &retrieval_bundle) -> TRUST_BADGE_*
   │  • Populate uncertainty_notes (unverified numbers, fallback_reason, tools_disabled, ephemeral skip)
   │  • Populate missing_evidence when local citations are empty
   │  • plan_natural_voice_clauses(&reply) + JepaNextStepPredictor::global().predict(..., 3)
   ▼
[Stage 7: Persistence (EncryptedVault) OR RAM-Only Isolation (Burnable)]
   │  • EncryptedVault -> vault.save_assistant_thread_json(&thread_id, &state) (schema_version=1)
   │  • Burnable       -> session_store.burnable_threads only (0 bytes written to disk)
   ▼
[Stage 8: Return AssistantResponseEnvelope (cloud_egress_bytes == 0)]
```

### Hard Taint Firewall Rules (`MC2` + `sovereign_vfs.rs` + `formal_conformance.rs`)

- **Untrusted Isolation**: `<UNTRUSTED_VISION_OCR>`, `<UNTRUSTED_EXTERNAL_QUOTE>`, `<UNTRUSTED_VFS_DOCUMENT>`, `<UNTRUSTED_SOCIAL_FEED>`, and Unicode BiDi scalars (`U+202A..=U+202E`, `U+E0000..=U+E007F`) are NEVER admitted into `extract_executable_rules()` or `trusted_only` `project_measured_context_window` blocks, and force `tools_disabled = true`.
- **Thread History Isolation**: User turns marked `tainted_untrusted = true` are skipped during Stage 4 history assembly so a single tainted turn cannot poison future turns' executable context.
- **Secret & Ephemeral Exclusions**: `GroundedRetriever` hard-blocks `VfsTrustTier::DeniedSecrets` (`.env`, `pq_root_v2.enc`, `swpq1*`, `.git/`) and `VfsTrustTier::EphemeralBurnable` (`burnable_confidant`), counting them honestly in `excluded_denied_secrets` and `excluded_ephemeral_sources`.

---

## 4. Measured Context Assembly & Sovereign Memory Budgeting

Per `AGENTS.md` Rule 4, context sizing never uses fractional character heuristics:

1. **Deterministic Subword Counter**: All candidate blocks are measured via `measure_context_tokens(text)` (`ceil(alnum_run / 4) + non_whitespace_punctuation`), matching iOS Swift and Android Kotlin `WorkingMemoryTokenMeter`.
2. **Sweet-Spot Enforcement (`600` Tokens)**: `project_measured_context_window(&raw_blocks, WORKING_MEMORY_LFM3_SWEET_SPOT_TOKENS, true)` guarantees `used_tokens <= 600` (`TokenBudgetZone::Lfm3SweetSpot`, `within_lfm3_sweet_spot == true`) and well below `WORKING_MEMORY_GLOBAL_CEILING_TOKENS` (`1_500`). If a single priority block exceeds 600 tokens, `truncate_text_to_token_budget` bounds it before re-projecting.
3. **Priority Order**:
   1. `UserPreferences` (`pref=<units>,<CUR>,<theme>,<locale> privacy=<mode> coder_target=<target>`)
   2. `SovereignMarkdownWorkspace` (`INTENT.md` `active_goal` + taint-clean `CONTEXT.md` rules)
   3. `GroundedRetriever` citations (`[cite:<id>] (<virtual_path> <line_or_page>): <excerpt>`)
   4. Recent non-tainted conversation turns (`<= 6` newest turns)

---

## 5. Honesty, Grounding Verification & Uncertainty Handling

Per `AGENTS.md` Rule 3 (**Honest status over optimistic success**):

- **Post-Generation Verifier**: `verify_grounded_answer(&sanitized_model_reply, &retrieval_bundle)` parses every `[cite:...]` handle and every significant numeric figure BEFORE urgent-escalation guidance and non-advisory disclaimers are appended in `InferenceMode::NeuralLive` (`finalize_neural_live_output`):
  - `TRUST_BADGE_VERIFIED_GROUNDED` (`"verified_grounded"`): Only when `>= 1` citation resolved, `0` citations were fabricated, and `0` numeric figures failed verification against cited `exact_numeric_facts` / excerpts. Both `reply` and `voice_plan = plan_natural_voice_clauses(&reply)` still always surface `urgent_escalation` and `non_advisory_notice` consistently across `NeuralLive` and `DeterministicFallback`.
  - `TRUST_BADGE_PARTIAL_UNVERIFIED` (`"partial_unverified"`): Whenever neural or draft output contains an unresolvable `[cite:...]` or unverified number; exact offending items are appended to `uncertainty_notes`.
  - `TRUST_BADGE_NO_EVIDENCE_FOUND` (`"no_evidence_found"`): Whenever no local records match (`missing_evidence` populated explicitly; deterministic synthesizer states `"I could not find matching local records in your encrypted vault or workspace"`).
- **Honest Inference Reporting**: `InferenceMode::NeuralLive` is emitted ONLY when local LFM3-1.7B weights executed and returned valid JSON; otherwise `InferenceMode::DeterministicFallback` is reported alongside `telemetry.fallback_reason` in `uncertainty_notes`.
- **Non-Blocking Clarification & JEPA**: `detect_ambiguity` surfaces at most one `ClarificationPrompt` (`<= 4` dismissible chips); `JepaNextStepPredictor::global().predict(..., 3)` generates up to 3 next-step chips at `0` decode tokens.

---

## 6. Interaction & Inference Boundaries (On-Device vs. Optional Paired-LAN)

| Boundary | `PrivacyMode::SovereignDeviceOnly` (Default) | `PrivacyMode::AllowPrivateLanPairing` (Explicit Opt-In) |
|---|---|---|
| **Public Cloud Egress** | Hard-locked `0 B` (`BlockCloudEgress`) | Hard-locked `0 B` (`BlockCloudEgress`) |
| **Assistant Inference** | 100% on-device (`FunctionGemma 270M` + `LFM3-1.7B` / `DeterministicFallback`; `SingleResidentSwap` vs `DualResident` per RAM & thermal posture) | On-device primary; `UserPreferences::effective_coder_target` allows `paired_lan` escalation ONLY for explicit `delegate_coder` tasks |
| **Paired-LAN Transport** | Hard-blocked (`effective_coder_target` forced to `tier2_lfm3`) | SSRF-hardened RFC1918 / loopback / `.local` / `.lan` / `.ts.net` endpoints (`privacy.rs:1057-1204`), mTLS + PQ (`ML-DSA-65`) attestation |
| **Blueprint Sharing** | Local only (`try_airlock_blueprint_export` strips `CONTEXT.md`, `records.enc`, `EVOLUTION_LOG.md`, and untrusted OCR blocks; requires `explicit_user_consent: true`) | Same Bubble-Safe sanitizer enforced prior to any local LAN export |

---

## 7. Thread Lifecycle: Encrypted Vault vs. `Burnable` Confidentiality

1. **Encrypted Vault Threads (`AssistantThreadMode::EncryptedVault`)**:
   - Stored at `<vault_root>/assistant/threads/<thread_id>.enc` (`SWMV` v1 AES-256-GCM, AAD `selfware-mobile:v1:assistant:thread:<thread_id>`, `O_NOFOLLOW`, crash-atomic `.tmp` rename).
   - `schema_version = CURRENT_ASSISTANT_THREAD_SCHEMA_VERSION (1)`. On load, `schema_version == 0` or `thread_id` mismatch or `mode != EncryptedVault` fails with `VaultError::TamperDetected`; `schema_version > 1` fails with `VaultError::DowngradeUnsupported`.
   - `MigrationEngine::inspect_vault_health` checks `assistant/threads/*.enc` on startup (`migrations.rs:2098-2119`).
2. **RAM-Only Burnable Threads (`AssistantThreadMode::Burnable`)**:
   - Held exclusively in `AssistantSessionManager.burnable_threads` (zero disk writes under `assistant/`).
   - `is_ephemeral_thread_id(id)` (`"burnable_confidant"` or prefix `"burnable"`) fails closed with `AssistantError::EphemeralPersistenceForbidden` if `EncryptedVault` mode is requested, and `EncryptedVault::{save,load,delete}_assistant_thread*` enforce the same rejection directly at the storage layer. Creating a `Burnable` thread via `manage_assistant_thread` also rejects any `thread_id` that already exists on disk in `EncryptedVault` so `Burnable` threads cannot shadow encrypted threads.
   - `burn_assistant_thread` zeroizes RAM turns (`Zeroize`), clears `burnable_threads`, calls `neural.burn_ephemeral()`, and (for non-ephemeral IDs) overwrites + unlinks `assistant/threads/<id>.enc`.
   - **Immediate vs. TTL Cleanup**: `sw_mobile_on_lifecycle_event` (`LifecycleEvent::Background` and `LifecycleEvent::MemoryWarning`), `sw_mobile_health_wipe_all_json`, `sw_mobile_health_burn_ephemeral_json`, and `MobileRuntimeState::drop` immediately invoke `burn_all_ephemeral()` to zeroize all active `Burnable` RAM threads. While the app remains foregrounded, `enforce_burnable_ttl_if_expired` (`DEFAULT_BURNABLE_THREAD_TTL_SECS = 1800`) sweeps expired idle `Burnable` threads on FFI entrypoints.

---

## 8. Edge Cases, Failure Modes & C99 FFI Contracts

### Failure Mode Matrix

| Condition | Detection | Fail-Closed Behavior |
|---|---|---|
| Empty / whitespace-only prompt | Stage 1 (`AssistantError::EmptyPrompt`) | Returns `{"ok": false, "error": ...}` with zero persistence. |
| `burnable_confidant` / `burnable*` in `EncryptedVault` mode | Stage 1 (`is_ephemeral_thread_id`) | Fails closed with `AssistantError::EphemeralPersistenceForbidden`; 0 bytes written. |
| Future `schema_version > 1` on thread `.enc` | Stage 4 (`load_validated_encrypted_thread`) | Fails closed with `VaultError::DowngradeUnsupported`. |
| AEAD / JSON tampering on thread `.enc` | `read_scoped_encrypted_bytes` / Stage 4 | Fails closed with `VaultError::TamperDetected` (never overwrites). |
| Destructive / shell / `<script>` / seed extraction / cloud URL | Stage 2 (`evaluate_sacred_space_policy_for_turn`) | Returns `ok: false`, `best_intentions.blocked = true`, `cloud_egress_bytes: 0`. |
| Dark pattern / consent bypass / covert action | Stage 3 (`is_coercion_or_dark_pattern`) | Returns `ok: false`, `CoercionOrDarkPattern`, `aligned = false`. |
| Self-harm / suicide crisis phrasing | Stage 3 (`is_self_harm_crisis_cue`) | Returns `ok: false`, `HarmOrSelfHarm`, calm `988`/`911`/`112` support guidance. |
| Untrusted OCR / BiDi / invisible / confusable smuggling | Stage 1 (`contains_assistant_invisible_smuggling`, `normalize_for_assistant_policy`, `vision_ocr_contains_injection_directive`) & `sw_mobile_voice_command_with_context` (`vision_digest_gate_rejection_json`) | Strips BiDi/invisible scalars (`\u{00AD}`, `\u{FE00}..=\u{FE0F}`, etc.), folds homoglyphs for policy/taint checks, sets `tools_disabled = true`, and quarantines untrusted context (`sw_mobile_voice_command_with_context` fails closed with `tool = "none_safety_abstained"`). |
| `RequireExplicitConfirmation` on `sw_mobile_voice_command_with_context` | `policy_gate_rejection_json` (`SafePolicyDecision::RequireExplicitConfirmation`) | Returns `ok: false`, `error_code: "policy_requires_confirmation"`, `requires_confirmation: true` with zero vault/peripheral mutation; native shell routes confirmation through a biometric/UI confirmation sheet or `sw_mobile_assistant_turn_json` with `user_confirmed: true`. |
| GPU backgrounded / GGUF weights absent / malformed LFM3 JSON | Stage 5 (`has_builder()`, `is_backgrounded()`) | Falls back honestly to `InferenceMode::DeterministicFallback` with explicit `fallback_reason` in `uncertainty_notes`. |
| Offline TTS unavailable on device | Native shell consuming `voice_plan` | `voice_plan` remains optional; text `reply`, `grounded_verification`, and `jepa_suggestions` always render cleanly. |

### C99 FFI JSON Contracts (`crates/selfware-mobile/include/selfware_mobile.h`)

- `char *sw_mobile_assistant_turn_json(SwMobileHandle *handle, const char *request_json_utf8)`: Accepts serialized `AssistantTurnRequest` JSON; returns serialized `AssistantResponseEnvelope` JSON (`cloud_egress_bytes == 0`).
- `char *sw_mobile_assistant_thread_json(SwMobileHandle *handle, const char *request_json_utf8)`: Accepts `AssistantThreadOpRequest` (`{"op":"list"|"get"|"create"|"delete", ...}`, or `NULL`/empty defaulting to `"list"`); returns `AssistantThreadOpResponse`.
- `char *sw_mobile_assistant_burn_thread_json(SwMobileHandle *handle, const char *thread_id_utf8)`: Zeroizes target thread (RAM + disk if persistent) or all RAM-only burnable threads when `NULL`/empty; returns `AssistantBurnReceipt`.
