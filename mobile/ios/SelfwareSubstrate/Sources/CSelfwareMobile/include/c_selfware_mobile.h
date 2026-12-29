/*
 * Selfware Mobile Core C99 ABI Header (selfware-mobile v0.9.39)
 *
 * Crash-safe FFI bridge for iOS (Swift) and Android (JNI / Kotlin).
 * All JSON strings returned by `sw_mobile_*` functions are heap-allocated
 * NUL-terminated UTF-8 strings that MUST be freed via `sw_mobile_free_string`.
 * All functions catch Rust panics internally and never unwind across C ABI.
 */

#ifndef SELFWARE_MOBILE_H
#define SELFWARE_MOBILE_H

#include <stdbool.h>
#include <stddef.h>
#include <stdint.h>

#ifdef __cplusplus
extern "C" {
#endif

/** Required byte length of the device encryption key (AES-256-GCM). */
#define SW_MOBILE_KEY_LEN 32u

/** Privacy mode discriminants for `sw_mobile_init`. */
#define SW_MOBILE_PRIVACY_SOVEREIGN_DEVICE_ONLY 0u
#define SW_MOBILE_PRIVACY_ALLOW_PRIVATE_LAN_PAIRING 1u

/** OS lifecycle event codes for `sw_mobile_on_lifecycle_event`. */
#define SW_MOBILE_EVENT_FOREGROUND 0u
#define SW_MOBILE_EVENT_BACKGROUND 1u
#define SW_MOBILE_EVENT_MEMORY_WARNING 2u
#define SW_MOBILE_EVENT_THERMAL_CHANGE 3u

/** Urgent lock-free lifecycle state codes for `sw_mobile_notify_lifecycle_urgent`. */
#define SW_MOBILE_URGENT_LIFECYCLE_ACTIVE 0u
#define SW_MOBILE_URGENT_LIFECYCLE_INACTIVE 1u
#define SW_MOBILE_URGENT_LIFECYCLE_BACKGROUND 2u
#define SW_MOBILE_URGENT_LIFECYCLE_TERMINATING 3u
#define SW_MOBILE_URGENT_LIFECYCLE_KEEP 255u

/** Urgent lock-free thermal posture codes for `sw_mobile_notify_lifecycle_urgent`. */
#define SW_MOBILE_URGENT_THERMAL_NOMINAL 0u
#define SW_MOBILE_URGENT_THERMAL_FAIR 1u
#define SW_MOBILE_URGENT_THERMAL_SERIOUS 2u
#define SW_MOBILE_URGENT_THERMAL_CRITICAL 3u
#define SW_MOBILE_URGENT_THERMAL_UNMEASURED 255u

/** Opaque handle to a thread-safe Selfware Mobile runtime instance. */
typedef struct SwMobileHandle SwMobileHandle;

/**
 * Optional streaming token callback invoked synchronously during Micro-App synthesis.
 *
 * @param token_utf8 Temporary NUL-terminated UTF-8 chunk (valid only during the callback).
 * @param user_data  Opaque caller context pointer passed to the synthesis call.
 */
typedef void (*SwMobileTokenCallback)(const char *token_utf8, void *user_data);

/**
 * Optional streaming token callback v2 supporting synchronous caller-driven cancellation.
 *
 * Return `true` to continue streaming or `false` to abort generation immediately
 * without committing partial mutations to the encrypted vault.
 *
 * @param token_utf8 Temporary NUL-terminated UTF-8 chunk (valid only during the callback).
 * @param user_data  Opaque caller context pointer passed to the synthesis call.
 * @return `true` to continue, `false` to cancel immediately.
 */
typedef bool (*SwMobileTokenCallbackV2)(const char *token_utf8, void *user_data);

/**
 * Initialize a Selfware Mobile runtime instance and open its AES-256-GCM vault.
 *
 * @param vault_dir_utf8 NUL-terminated UTF-8 path to the app sandbox vault directory.
 * @param device_key_32  Pointer to a 32-byte non-zero key from Secure Enclave / StrongBox.
 * @param device_key_len Must equal `SW_MOBILE_KEY_LEN` (32).
 * @param privacy_mode   `SW_MOBILE_PRIVACY_SOVEREIGN_DEVICE_ONLY` (0) or
 *                       `SW_MOBILE_PRIVACY_ALLOW_PRIVATE_LAN_PAIRING` (1).
 * @return Non-null handle on success, or `NULL` on invalid input / initialization error.
 */
SwMobileHandle *sw_mobile_init(
    const char *vault_dir_utf8,
    const uint8_t *device_key_32,
    size_t device_key_len,
    uint8_t privacy_mode
);

/**
 * Probe host device capabilities, recommended mobile model tier, 4-bit `RotatedQ4_0` KV
 * context cap, compute backend, live neural residency, and lifecycle posture as JSON.
 *
 * Caller must free the returned string with `sw_mobile_free_string`.
 */
char *sw_mobile_probe_device_json(SwMobileHandle *handle);

/**
 * Scan `models_dir_utf8` for pinned mobile GGUF weights, cryptographically verify SHA-256
 * digests on the pinned open file descriptor (rejecting tampered/symlinked files), register
 * verified badges in the Privacy Ledger, and load engines according to the host device's RAM
 * residency policy.
 *
 * Caller must free the returned string with `sw_mobile_free_string`.
 */
char *sw_mobile_load_models(
    SwMobileHandle *handle,
    const char *models_dir_utf8
);

/**
 * Route an on-device voice transcript into one of the 7 FunctionGemma mobile tools
 * and emit the corresponding `tool_choice="required"` request payload as JSON.
 *
 * Caller must free the returned string with `sw_mobile_free_string`.
 */
char *sw_mobile_route_voice_intent(
    SwMobileHandle *handle,
    const char *transcript_utf8
);

/**
 * Execute a complete on-device voice command turn (FunctionGemma 270M IT routing +
 * LFM3-1.7B GSQ-RCO Micro-App synthesis/morph, reactive action dispatch, or atomic
 * vault rollback) with optional streaming token callbacks.
 *
 * @param handle              Active runtime handle.
 * @param transcript_utf8     NUL-terminated UTF-8 voice transcript.
 * @param active_app_id_utf8  Optional currently active Micro-App ID (may be NULL or "").
 * @param on_token            Optional streaming callback (may be NULL).
 * @param user_data           Opaque context forwarded to `on_token` (may be NULL).
 * @return Heap-allocated JSON result; free with `sw_mobile_free_string`.
 */
char *sw_mobile_voice_command(
    SwMobileHandle *handle,
    const char *transcript_utf8,
    const char *active_app_id_utf8,
    SwMobileTokenCallback on_token,
    void *user_data
);

/**
 * Execute a complete on-device voice command turn with caller-cancellable streaming
 * callbacks (`SwMobileTokenCallbackV2`; returning `false` cancels immediately without
 * committing partial vault state) and lock-free atomic cancellation observance.
 *
 * @param handle              Active runtime handle.
 * @param transcript_utf8     NUL-terminated UTF-8 voice transcript.
 * @param active_app_id_utf8  Optional currently active Micro-App ID (may be NULL or "").
 * @param on_token_v2         Optional cancellable streaming callback (may be NULL).
 * @param user_data           Opaque context forwarded to `on_token_v2` (may be NULL).
 * @return Heap-allocated JSON result; free with `sw_mobile_free_string`.
 */
char *sw_mobile_voice_command_v2(
    SwMobileHandle *handle,
    const char *transcript_utf8,
    const char *active_app_id_utf8,
    SwMobileTokenCallbackV2 on_token_v2,
    void *user_data
);

/**
 * Execute the full on-device Voice Morph loop with optional active workspace ID,
 * live SwiftUI / Jetpack Compose UX state (`UxContextSnapshot` JSON -> `ux=...`),
 * and strictly local on-device Vision / OCR digest (`VisionContextDigest` JSON ->
 * `vis=...`, including `<UNTRUSTED_VISION_OCR>` quarantine).
 *
 * @param handle                  Active runtime handle.
 * @param transcript_utf8         NUL-terminated UTF-8 voice transcript.
 * @param active_app_id_utf8      Optional active Micro-App ID (may be NULL or "").
 * @param active_ws_id_utf8       Optional active encrypted Workspace ID (may be NULL or "").
 * @param ux_context_json_utf8    Optional `UxContextSnapshot` JSON (may be NULL or "").
 * @param vision_digest_json_utf8 Optional `VisionContextDigest` JSON (may be NULL or "").
 * @param on_token                Optional streaming callback (may be NULL).
 * @param user_data               Opaque context forwarded to `on_token` (may be NULL).
 * @return Heap-allocated JSON result; free with `sw_mobile_free_string`.
 */
char *sw_mobile_voice_command_with_context(
    SwMobileHandle *handle,
    const char *transcript_utf8,
    const char *active_app_id_utf8,
    const char *active_ws_id_utf8,
    const char *ux_context_json_utf8,
    const char *vision_digest_json_utf8,
    SwMobileTokenCallback on_token,
    void *user_data
);

/**
 * Execute the full context-grounded Voice Morph loop with caller-cancellable streaming
 * callbacks (`SwMobileTokenCallbackV2`; returning `false` cancels immediately without
 * committing partial vault state) and lock-free atomic cancellation observance.
 *
 * @return Heap-allocated JSON result; free with `sw_mobile_free_string`.
 */
char *sw_mobile_voice_command_with_context_v2(
    SwMobileHandle *handle,
    const char *transcript_utf8,
    const char *active_app_id_utf8,
    const char *active_ws_id_utf8,
    const char *ux_context_json_utf8,
    const char *vision_digest_json_utf8,
    SwMobileTokenCallbackV2 on_token_v2,
    void *user_data
);

/**
 * Dispatch a declarative UI/workflow action (`ActionDispatchRequest` JSON) against
 * an installed Micro-App's encrypted `data.enc`, enforcing SWL guardrails and optional
 * `(op_generation, app_id, expected_version)` completion fencing before mutation and
 * returning fresh `rendered_state`, optional `spoken_reply`, and optional sandboxed `export_path`.
 *
 * @param handle                    Active runtime handle.
 * @param app_id_utf8               Target installed Micro-App ID.
 * @param action_payload_json_utf8  JSON encoding `ActionDispatchRequest`.
 * @return Heap-allocated JSON result; free with `sw_mobile_free_string`.
 */
char *sw_mobile_dispatch_action(
    SwMobileHandle *handle,
    const char *app_id_utf8,
    const char *action_payload_json_utf8
);

/**
 * Deterministically construct and validate canonical `ActionDispatchRequest` JSON for interactive
 * UI widgets (`KanbanBoard`, `FlashcardDeck`, `Checklist`, `Form`, `Slider`, `Toggle`, `SegmentedControl`,
 * `Button`, etc.) with `(op_generation, app_id, expected_version)` fencing so iOS and Android emit
 * 1:1 identical interactive action payloads.
 */
char *sw_mobile_build_widget_action_json(
    const char *request_json_utf8
);

/**
 * Synthesize a new declarative Micro-App or edit an existing one with automatic
 * pre-mutation encrypted rollback snapshots.
 *
 * @param handle                  Active runtime handle.
 * @param prompt_utf8             NUL-terminated UTF-8 voice/text instruction.
 * @param target_app_id_utf8      NULL/empty to create a new app, or existing `app_id` to edit.
 * @param neural_bundle_json_utf8 NULL/empty for local synthesis (live LFM3 when loaded, else
 *                                deterministic), or raw JSON for strict validation.
 * @param on_token                Optional streaming callback (may be NULL).
 * @param user_data               Opaque context forwarded to `on_token` (may be NULL).
 * @return Heap-allocated JSON result; free with `sw_mobile_free_string`.
 */
char *sw_mobile_build_or_edit_micro_app(
    SwMobileHandle *handle,
    const char *prompt_utf8,
    const char *target_app_id_utf8,
    const char *neural_bundle_json_utf8,
    SwMobileTokenCallback on_token,
    void *user_data
);

/**
 * Synthesize a new declarative Micro-App or edit an existing one with caller-cancellable
 * streaming token callbacks (`SwMobileTokenCallbackV2`; returning `false` cancels immediately
 * without committing partial vault state) and lock-free atomic cancellation observance.
 *
 * @return Heap-allocated JSON result; free with `sw_mobile_free_string`.
 */
char *sw_mobile_build_or_edit_micro_app_v2(
    SwMobileHandle *handle,
    const char *prompt_utf8,
    const char *target_app_id_utf8,
    const char *neural_bundle_json_utf8,
    SwMobileTokenCallbackV2 on_token_v2,
    void *user_data
);

/**
 * Atomically cancel an in-flight operation (`operation_id == 0` cancels all active operations on `handle`).
 * Lock-free: never blocks on the runtime state mutex. Returns `0` on success, `-1` on invalid/destroying handle.
 */
int32_t sw_mobile_cancel_operation(
    SwMobileHandle *handle,
    uint64_t operation_id
);

/**
 * List all Micro-Apps persisted in the encrypted vault as JSON.
 *
 * Caller must free the returned string with `sw_mobile_free_string`.
 */
char *sw_mobile_list_micro_apps_json(SwMobileHandle *handle);

/**
 * Decrypt and return a Micro-App bundle, `manifest.swl`, private `data.enc`,
 * available rollback snapshot versions, and live `rendered_state` as JSON.
 *
 * Caller must free the returned string with `sw_mobile_free_string`.
 */
char *sw_mobile_get_micro_app_json(
    SwMobileHandle *handle,
    const char *app_id_utf8
);

/**
 * Atomically roll back a Micro-App to its previous snapshot (`target_version == 0`)
 * or to a specific immutable snapshot version (`target_version > 0`).
 *
 * Caller must free the returned string with `sw_mobile_free_string`.
 */
char *sw_mobile_rollback_micro_app(
    SwMobileHandle *handle,
    const char *app_id_utf8,
    uint64_t target_version
);

/**
 * Retrieve the Sovereign Air-Gap Privacy Ledger as JSON.
 *
 * Caller must free the returned string with `sw_mobile_free_string`.
 */
char *sw_mobile_privacy_ledger_json(SwMobileHandle *handle);

/**
 * Record actual network socket outcomes (TX/RX bytes, HTTP status, blocked redirect/DNS rebind,
 * Air-Gap Hard Lock quiescence transitions, and verified `POST /api/mesh/pair` `desktop_signature_hex`
 * ack over `selfware-mesh-paired-ack:v1:{device_id}:{pk_lower}:{timestamp_ms}`) into the Privacy Ledger
 * and encrypted paired-session store.
 */
char *sw_mobile_record_network_outcome(
    SwMobileHandle *handle,
    const char *outcome_json_utf8
);

/**
 * Notify the runtime of an OS lifecycle transition:
 * - `0` = Foreground (`SW_MOBILE_EVENT_FOREGROUND`)
 * - `1` = Background (`SW_MOBILE_EVENT_BACKGROUND`)
 * - `2` = MemoryWarning (`SW_MOBILE_EVENT_MEMORY_WARNING`)
 * - `3` = ThermalChange (`SW_MOBILE_EVENT_THERMAL_CHANGE`)
 *
 * @return `0` on success, `-1` on null handle or invalid event code.
 */
int32_t sw_mobile_on_lifecycle_event(
    SwMobileHandle *handle,
    uint32_t event_code
);

/**
 * Lock-free atomic cancellation of any active streaming synthesis or voice command on `handle`.
 *
 * Never blocks on the runtime state mutex (`< 1 ms` even under heavy background work).
 *
 * @return `true` if `handle` is non-null and live, or `false` otherwise.
 */
bool sw_mobile_cancel_active(SwMobileHandle *handle);

/**
 * Lock-free urgent OS lifecycle and thermal notification (`< 1 ms`).
 *
 * - `lifecycle_code`: `0 = active`, `1 = inactive`, `2 = background`, `3 = terminating`
 *   (codes `>= 2` also trigger atomic cancellation of in-flight synthesis/voice turns).
 * - `thermal_code`: `0 = nominal`, `1 = fair`, `2 = serious`, `3 = critical`.
 *
 * @return `true` if `handle` is non-null and live, or `false` otherwise.
 */
bool sw_mobile_notify_lifecycle_urgent(
    SwMobileHandle *handle,
    uint8_t lifecycle_code,
    uint8_t thermal_code
);

/**
 * Predict sub-millisecond next-step Micro-App chips and an immediate natural voice
 * acknowledgment using the encoder-only JEPA predictor (`0` decode tokens, `< 128 KiB`).
 *
 * @param handle              Active runtime handle.
 * @param transcript_utf8     Optional current voice transcript (may be NULL or "").
 * @param active_app_id_utf8  Optional active Micro-App ID (may be NULL or "").
 * @param top_k               Number of suggestions to return (`0` defaults to `4`).
 * @return Heap-allocated JSON result; free with `sw_mobile_free_string`.
 */
char *sw_mobile_jepa_suggest_next_steps(
    SwMobileHandle *handle,
    const char *transcript_utf8,
    const char *active_app_id_utf8,
    uint32_t top_k
);

/**
 * Update the runtime's cached native hardware peripheral inventory reported by iOS or Android.
 *
 * Caller must free the returned string with `sw_mobile_free_string`.
 */
char *sw_mobile_peripherals_update_inventory(
    SwMobileHandle *handle,
    const char *inventory_json_utf8
);

/**
 * Authorize a zero-trust peripheral capability grant (`PeripheralGrant` JSON) for a Micro-App.
 *
 * Caller must free the returned string with `sw_mobile_free_string`.
 */
char *sw_mobile_peripherals_authorize(
    SwMobileHandle *handle,
    const char *grant_json_utf8
);

/**
 * Evaluate whether a Micro-App is authorized to execute a typed `PeripheralCommand` JSON
 * before calling native iOS/Android hardware APIs.
 *
 * @param usb_vid_i32 Negative when not applicable, or `0..=65535` for USB Host commands.
 * Caller must free the returned string with `sw_mobile_free_string`.
 */
char *sw_mobile_peripherals_authorize_command(
    SwMobileHandle *handle,
    const char *app_id_utf8,
    const char *command_json_utf8,
    uint64_t now_ms,
    uint8_t is_foreground,
    int32_t usb_vid_i32
);

/**
 * Revoke peripheral capability grants for a single Micro-App, or pass `NULL`/empty
 * `app_id_utf8` to trigger the instant panic kill-switch across all Micro-Apps.
 *
 * Caller must free the returned string with `sw_mobile_free_string`.
 */
char *sw_mobile_peripherals_revoke(
    SwMobileHandle *handle,
    const char *app_id_utf8
);

/**
 * Return active peripheral grants, cached inventory, and bounded zero-PII audit ledger as JSON.
 *
 * Caller must free the returned string with `sw_mobile_free_string`.
 */
char *sw_mobile_peripherals_audit_json(SwMobileHandle *handle);

/**
 * Enable or disable a hardware peripheral interface globally (`app_id_utf8` is NULL, empty,
 * or `"*"`) or for a specific Micro-App, or pass `"*"` for `interface_id_utf8` to toggle all
 * 12 interfaces at once.
 *
 * Caller must free the returned string with `sw_mobile_free_string`.
 */
char *sw_mobile_set_interface_enabled(
    SwMobileHandle *handle,
    const char *app_id_utf8,
    const char *interface_id_utf8,
    bool enabled
);

/**
 * Inspect all 12 peripheral interface user toggles, active grants, availability statuses,
 * and mapped agent tools (globally or scoped to `app_id_utf8`) as JSON (`0 B` egress).
 *
 * Caller must free the returned string with `sw_mobile_free_string`.
 */
char *sw_mobile_get_interface_toggles_json(
    SwMobileHandle *handle,
    const char *app_id_utf8
);

/**
 * Build a device-specific, policy-aware phone-tooling system prompt and structured capability
 * counts from `capability_map_json_or_null` (or the cached inventory/profile when NULL) merged
 * with live user toggles and grants for `app_id_or_null`.
 *
 * Caller must free the returned string with `sw_mobile_free_string`.
 */
char *sw_mobile_build_device_prompt_json(
    SwMobileHandle *handle,
    const char *capability_map_json_or_null,
    const char *app_id_or_null
);

/**
 * Recommend a least-privilege peripheral capability set for a natural-language prompt.
 *
 * Caller must free the returned string with `sw_mobile_free_string`.
 */
char *sw_mobile_peripherals_recommend_json(const char *prompt_utf8);

/**
 * Decode a Bluetooth SIG GATT characteristic payload (`0x2A37`, `0x2A19`, `0x2A9D`, `0x2A1C`)
 * from hex into typed JSON.
 *
 * Caller must free the returned string with `sw_mobile_free_string`.
 */
char *sw_mobile_peripherals_decode_ble_json(
    const char *char_uuid_utf8,
    const char *payload_hex_utf8
);

/**
 * Decode an NFC Forum NDEF 1.0 binary message from hex into typed JSON records.
 *
 * Caller must free the returned string with `sw_mobile_free_string`.
 */
char *sw_mobile_peripherals_decode_ndef_json(const char *payload_hex_utf8);

/**
 * Run the pure-Rust peripheral HAL micro-benchmark suite (policy checks, panic kill-switch,
 * BLE GATT binary decoders, NFC NDEF codec, USB validation, prompt recommender) and return
 * measured nanosecond latencies (`mean_ns`, `p50_ns`, `p95_ns`, `p99_ns`, `ops_per_sec`) as JSON.
 *
 * Pass `0` for the default iteration count (`1000`).
 * Caller must free the returned string with `sw_mobile_free_string`.
 */
char *sw_mobile_peripherals_benchmark_json(uint32_t iterations);

/**
 * List all 3 built-in persona profiles (`elaine_fox`, `neon`, `sable`) with
 * on-device voice/model system pre-prompts, compact builder tone hints, and
 * Architectural Light + Dark accent hex tokens as JSON.
 *
 * Caller must free the returned string with `sw_mobile_free_string`.
 */
char *sw_mobile_list_personas_json(void);

/**
 * Set the active persona (`"elaine_fox"`, `"neon"`, or `"sable"`) on `handle`
 * and return `{ "ok": true, "active_persona": ..., "profile": { ... } }` JSON.
 *
 * Caller must free the returned string with `sw_mobile_free_string`.
 */
char *sw_mobile_set_persona(
    SwMobileHandle *handle,
    const char *persona_id_utf8
);

/**
 * Render context-aware under-mascot micro-copy (`caption`, `compact_hint`, `voice_ack`,
 * `system_pre_prompt`, `builder_speak_tone_hint`, and accent hex tokens) from a
 * `PersonaCopyRequest` JSON payload.
 *
 * If `handle` is non-null and `"persona_id"` is omitted in `context_json_utf8`, uses
 * the handle's `active_persona`. If `handle` is `NULL`, falls back to `"elaine_fox"`
 * unless `"persona_id"` is specified in `context_json_utf8`.
 *
 * Caller must free the returned string with `sw_mobile_free_string`.
 */
char *sw_mobile_render_persona_copy_json(
    SwMobileHandle *handle,
    const char *context_json_utf8
);

/**
 * Record the latest native OS battery/current/thermal/RAM snapshot inside the runtime handle.
 *
 * Caller must free the returned string with `sw_mobile_free_string`.
 */
char *sw_mobile_record_energy_snapshot(
    SwMobileHandle *handle,
    const char *snapshot_json_utf8
);

/**
 * Evaluate feasibility and (when feasible and GGUF weights exist on disk) benchmark a local
 * model (`functiongemma-270m-it`, `lfm3-1.7b-gsq-1gb`, `lfm3-1.7b-gsq-slq`,
 * `ternary-bonsai-2.5-27b-ptq1`, or `inkling-2-mini-gsq-rco-q2k-xl`).
 *
 * Caller must free the returned string with `sw_mobile_free_string`.
 */
char *sw_mobile_benchmark_model_json(
    SwMobileHandle *handle,
    const char *request_json_utf8
);

/**
 * Inspect and scrub an outbound or inbound share-sheet payload offline (`0 B` network egress)
 * with a strict 16 MiB cap on text and binary JPEG/PNG attachments (`attachment_base64`).
 *
 * @param request_json_utf8 NUL-terminated UTF-8 JSON object (`{ text, strip_exif?, strip_url_trackers?, scrub_pii?, block_on_secrets?, attachment_base64? }`).
 * @return Heap-allocated JSON result (`sanitized_text`, `blocked`, `sanitized_attachment_base64`, `findings`, `haptic_trigger`); free with `sw_mobile_free_string`.
 */
char *sw_mobile_airlock_sanitize_outbound_share(
    const char *request_json_utf8
);

/**
 * Inspect a Solana MWA 2.0 transaction offline before Seed Vault signing (`0 B` network egress),
 * flagging authority hijacks, unlimited `Approve` drainers, unknown programs, and lookalike address poisoning.
 *
 * @param request_json_utf8 NUL-terminated UTF-8 JSON encoding `SeekerTxPreflightRequest`.
 * @return Heap-allocated JSON result; free with `sw_mobile_free_string`.
 */
char *sw_mobile_seeker_tx_preflight(
    const char *request_json_utf8
);

/**
 * Parse and validate a `selfware://mesh/pair?v=1&ep=...&pk=...&sec=...&fp=...` pairing URI,
 * enforcing sovereign loopback/private-LAN SSRF boundaries and computing the current 6-digit TOTP.
 *
 * @param uri_utf8 NUL-terminated UTF-8 pairing URI string.
 * @param unix_ms  Unix millisecond evaluation timestamp (`0` uses current system clock).
 * @return Heap-allocated JSON result; free with `sw_mobile_free_string`.
 */
char *sw_mobile_mesh_parse_pairing_uri(
    const char *uri_utf8,
    uint64_t unix_ms
);

/**
 * Construct and sign a Sovereign Device Mesh pairing handshake (`POST /api/mesh/pair`)
 * using `HMAC-SHA256`, 6-digit `TOTP-SHA256`, a vaulted `Ed25519` device keypair, and optional
 * hardware-attested NIST P-256 (`secp256r1`) biometric key enrollment.
 *
 * @param handle                    Active runtime handle (`AllowPrivateLanPairing` required).
 * @param pairing_request_json_utf8 NUL-terminated UTF-8 JSON pairing parameters.
 * @return Heap-allocated JSON result; free with `sw_mobile_free_string`.
 */
char *sw_mobile_pair_lan_node(
    SwMobileHandle *handle,
    const char *pairing_request_json_utf8
);

/**
 * Authorize and sign authenticated `GET /api/mesh/approvals` polling headers
 * (`x-selfware-mesh-device`, `x-selfware-mesh-ts`, `x-selfware-mesh-sig` over
 * `selfware-mesh-poll-approvals:v1:{device_id}:{timestamp_ms}`) using the vaulted paired mesh identity.
 */
char *sw_mobile_sign_mesh_poll_headers(
    SwMobileHandle *handle,
    const char *poll_request_json_utf8
);

/**
 * Sign a TOCTOU-bound remote tool approval decision (`POST /api/mesh/approvals/:id/decide`)
 * strictly scoped to `"deny"` or `"once"` (never remote YOLO) with hardware-attested NIST P-256
 * biometric `ECDSA-SHA256` assertion over the server-issued `biometric_challenge_nonce`.
 *
 * @param handle                     Active foreground runtime handle (`AllowPrivateLanPairing` required).
 * @param decision_request_json_utf8 NUL-terminated UTF-8 JSON decision parameters.
 * @return Heap-allocated JSON result; free with `sw_mobile_free_string`.
 */
char *sw_mobile_decide_remote_approval(
    SwMobileHandle *handle,
    const char *decision_request_json_utf8
);

/**
 * Free a UTF-8 C string returned by any `sw_mobile_*` function. Safe on `NULL`.
 */
void sw_mobile_free_string(char *ptr);

/**
 * Destroy a `SwMobileHandle` and zeroize its in-memory encryption key. Safe on `NULL`.
 */
void sw_mobile_destroy(SwMobileHandle *handle);

/**
 * Probe MedGemma 2 4B (E4B) hardware RAM/thermal capability, residency policy,
 * inference mode (`neural_live` or `deterministic_fallback`), and HAI-DEF notice
 * (`0 B` cloud egress).
 *
 * Caller must free the returned string with `sw_mobile_free_string`.
 */
char *sw_mobile_health_capability_json(const SwMobileHandle *handle);

/**
 * Execute an on-device MedGemma 2 4B (E4B) private health and self-diagnostics
 * interaction (`ephemeral_burn` or `encrypted_local_timeline`) with `0 B` cloud egress.
 *
 * Caller must free the returned string with `sw_mobile_free_string`.
 */
char *sw_mobile_health_interact_json(
    SwMobileHandle *handle,
    const char *request_json
);

/**
 * Explicitly burn and zeroize any active ephemeral health session, calibration
 * profile, and engine KV/scratch buffers while preserving encrypted timeline records.
 *
 * Caller must free the returned string with `sw_mobile_free_string`.
 */
char *sw_mobile_health_burn_ephemeral_json(SwMobileHandle *handle);

/**
 * List non-destroyed encrypted local health timeline records sorted canonically.
 *
 * Caller must free the returned string with `sw_mobile_free_string`.
 */
char *sw_mobile_health_list_records_json(const SwMobileHandle *handle);

/**
 * Selectively delete one record by `record_id` from the encrypted health timeline,
 * atomically re-encrypting with a fresh nonce and zeroizing plaintext buffers.
 *
 * Caller must free the returned string with `sw_mobile_free_string`.
 */
char *sw_mobile_health_delete_record_json(
    SwMobileHandle *handle,
    const char *record_id
);

/**
 * Deterministically regenerate a boring historical health overview (`temperature=0.0`,
 * `seed=42`, `<|think|>` omitted) over remaining non-destroyed encrypted timeline records.
 *
 * Caller must free the returned string with `sw_mobile_free_string`.
 */
char *sw_mobile_health_regenerate_overview_json(SwMobileHandle *handle);

/**
 * Execute a single decisive cryptographic wipe of all encrypted health records,
 * snapshots, active ephemeral/KV buffers, and the Rust-held 32-byte vault key.
 *
 * Caller must free the returned string with `sw_mobile_free_string`.
 */
char *sw_mobile_health_wipe_all_json(SwMobileHandle *handle);

/**
 * Export an authenticated, encrypted local health timeline snapshot sealed under an
 * offline user-held Post-Quantum recovery key (`0 B` cloud egress, zero cloud escrow).
 *
 * Caller must free the returned string with `sw_mobile_free_string`.
 */
char *sw_mobile_health_export_snapshot_json(
    const SwMobileHandle *handle,
    const char *recovery_key_hex
);

/**
 * Verify and restore an exported Post-Quantum encrypted timeline snapshot onto the
 * current vault handle (`0 B` cloud egress).
 *
 * Caller must free the returned string with `sw_mobile_free_string`.
 */
char *sw_mobile_health_restore_snapshot_json(
    SwMobileHandle *handle,
    const char *snapshot_json,
    const char *recovery_key_hex
);

/**
 * Create a new encrypted virtual workspace initialized on branch `"main"`.
 *
 * Caller must free the returned string with `sw_mobile_free_string`.
 */
char *sw_mobile_workspace_create(
    SwMobileHandle *handle,
    const char *workspace_id,
    const char *description_or_null
);

/**
 * List all encrypted virtual workspaces, their active branch, head commit, and dirty state.
 *
 * Caller must free the returned string with `sw_mobile_free_string`.
 */
char *sw_mobile_workspace_list_json(SwMobileHandle *handle);

/**
 * Switch the active virtual workspace in the encrypted registry.
 *
 * Caller must free the returned string with `sw_mobile_free_string`.
 */
char *sw_mobile_workspace_switch(
    SwMobileHandle *handle,
    const char *workspace_id
);

/**
 * Write UTF-8 content to `rel_path` inside `workspace_id`, encrypting as a content-addressed blob.
 *
 * Caller must free the returned string with `sw_mobile_free_string`.
 */
char *sw_mobile_workspace_write_file(
    SwMobileHandle *handle,
    const char *workspace_id,
    const char *rel_path,
    const char *content_utf8
);

/**
 * Decrypt and read a UTF-8 file from `rel_path` inside `workspace_id`.
 *
 * Caller must free the returned string with `sw_mobile_free_string`.
 */
char *sw_mobile_workspace_read_file(
    SwMobileHandle *handle,
    const char *workspace_id,
    const char *rel_path
);

/**
 * List sorted files currently in the working tree of `workspace_id`.
 *
 * Caller must free the returned string with `sw_mobile_free_string`.
 */
char *sw_mobile_workspace_list_files_json(
    SwMobileHandle *handle,
    const char *workspace_id
);

/**
 * Create an encrypted commit checkpoint on the active branch of `workspace_id`.
 *
 * Caller must free the returned string with `sw_mobile_free_string`.
 */
char *sw_mobile_workspace_commit(
    SwMobileHandle *handle,
    const char *workspace_id,
    const char *message
);

/**
 * Create a new branch in `workspace_id` pointing at the active branch's head commit.
 *
 * Caller must free the returned string with `sw_mobile_free_string`.
 */
char *sw_mobile_workspace_branch_create(
    SwMobileHandle *handle,
    const char *workspace_id,
    const char *branch_name
);

/**
 * Switch the active branch in `workspace_id` (requires a clean working tree).
 *
 * Caller must free the returned string with `sw_mobile_free_string`.
 */
char *sw_mobile_workspace_branch_switch(
    SwMobileHandle *handle,
    const char *workspace_id,
    const char *branch_name
);

/**
 * Atomically roll back `workspace_id` to `target_commit_or_branch`.
 *
 * Caller must free the returned string with `sw_mobile_free_string`.
 */
char *sw_mobile_workspace_rollback(
    SwMobileHandle *handle,
    const char *workspace_id,
    const char *target_commit_or_branch
);

/**
 * Complete any pending standalone `_rollback_wal.enc` undo journal recovery on `handle`,
 * clearing `recovery_pending` only on success and advancing `op_generation` again.
 *
 * Caller must free the returned string with `sw_mobile_free_string`.
 */
char *sw_mobile_recover_pending_rollbacks_json(SwMobileHandle *handle);

/**
 * Retrieve the active branch's commit log (newest-first) for `workspace_id`.
 *
 * Caller must free the returned string with `sw_mobile_free_string`.
 */
char *sw_mobile_workspace_log_json(
    SwMobileHandle *handle,
    const char *workspace_id
);

/**
 * Probe live device metrics (RAM or physical iOS Jetsam, free storage via statvfs,
 * SoC/accelerators, thermal state) and evaluate compatibility across all 10 pinned
 * 4 GB, 27 B, Inkling-2-Mini, and MedGemma 2 E4B artifacts (UD-Q4_K_XL, UD-Q3_K_XL,
 * UD-Q2_K_XL, UD-IQ2_M, and mmproj-F16.gguf).
 *
 * Caller must free the returned string with `sw_mobile_free_string`.
 */
char *sw_mobile_evaluate_model_compatibility_json(
    SwMobileHandle *handle,
    const char *probe_override_json_or_null,
    const char *models_dir_or_null,
    uint32_t context_len
);

/**
 * List all 6 sovereign medical mini-app templates with HAL firewall postures,
 * layout-lock / burn capabilities, deterministic math metadata, and device-specific
 * model tier routing (`MedGemma2E4b` >= 8 GB vs `4 GB` fallback).
 *
 * Caller must free the returned string with `sw_mobile_free_string`.
 */
char *sw_mobile_list_medical_templates_json(const SwMobileHandle *handle);

/**
 * Execute compiled deterministic clinical math (`pediatric_fever_guidance`,
 * `polypharmacy_lockout`, `cardiometabolic_unit_normalize`), Elder EOB HAL
 * firewall/scam inspection (`elder_shield_assess`), or burnable confidant
 * cryptographic wipe (`burn_confidant_session`) with `0 B` cloud egress.
 *
 * Caller must free the returned string with `sw_mobile_free_string`.
 */
char *sw_mobile_clinical_math_json(
    SwMobileHandle *handle,
    const char *request_json
);

/**
 * Select the optimal clinical inference tier (`MedGemma2E4b` on eligible >= 8 GB
 * devices vs `4 GB` small-model fallback below 8 GB / Jetsam / Critical thermal)
 * and report `mmproj-F16.gguf` multimodal co-residency feasibility.
 *
 * Caller must free the returned string with `sw_mobile_free_string`.
 */
char *sw_mobile_select_clinical_model_tier_json(
    const SwMobileHandle *handle,
    const char *probe_json_or_null
);

/**
 * Deterministically detect whether a voice/text creation prompt omitted an important
 * currency, measurement unit, or time window (`< 50 us`, `0 B` cloud egress).
 *
 * Caller must free the returned string with `sw_mobile_free_string`.
 */
char *sw_mobile_detect_clarification_json(
    const char *instruction_utf8,
    const char *app_id_utf8,
    const char *locale_currency_or_null
);

/**
 * Atomically apply a user's quick-pick clarification chip to an installed Micro-App
 * in the encrypted vault (with automatic rollback snapshot and `layout_lock` enforcement).
 *
 * Caller must free the returned string with `sw_mobile_free_string`.
 */
char *sw_mobile_apply_clarification_json(
    SwMobileHandle *handle,
    const char *app_id_utf8,
    const char *domain_utf8,
    const char *choice_id_utf8
);

/**
 * Compute a normalized, contrast-clamped `AmbientCurveBackdrop` JSON object from a
 * local JSON array of finite numbers (`0 B` cloud egress).
 *
 * Caller must free the returned string with `sw_mobile_free_string`.
 */
char *sw_mobile_compute_ambient_curve_json(
    const char *values_json_utf8,
    const char *subject_or_null,
    const char *window_label_or_null
);

/**
 * Free a byte buffer allocated by `sw_mobile_social_strip_image_metadata`.
 * Safe to call with `NULL` or `len == 0`.
 */
void sw_mobile_free_bytes(uint8_t *ptr, size_t len);

/**
 * Scrub outbound text and optional JPEG/PNG image attachment for air-gapped OS Share Sheet
 * handoff (`0 B` egress), hard-blocking BIP-39 seeds, private keys, Bearer/API tokens,
 * offline PQ recovery keys, and MedGemma clinical transcripts/PHI.
 *
 * Caller must free the returned string with `sw_mobile_free_string`.
 */
char *sw_mobile_social_prepare_share_json(
    const SwMobileHandle *handle,
    const char *payload_json_utf8
);

/**
 * Strip JPEG EXIF/GPS/XMP/IPTC/COM and PNG `eXIf`/`tEXt`/`zTXt`/`iTXt`/`tIME` metadata
 * chunks in pure Rust (`0 B` egress).
 *
 * Returns stripped chunk count (`>= 0`) on success, or `< 0` on error.
 * Caller must free `*out_bytes` with `sw_mobile_free_bytes(*out_bytes, *out_len)`.
 */
int32_t sw_mobile_social_strip_image_metadata(
    const uint8_t *bytes,
    size_t len,
    uint8_t **out_bytes,
    size_t *out_len
);

/**
 * Register a bounded, user-confirmed read-only `SocialReadOnlyGrant` (and optional
 * `Zeroizing` RAM-only BYO Bearer token) in the Sacred-Space Social Airlock.
 *
 * Caller must free the returned string with `sw_mobile_free_string`.
 */
char *sw_mobile_social_grant_readonly_json(
    SwMobileHandle *handle,
    const char *grant_json_utf8
);

/**
 * Validate a strict `GET`-only Social Airlock fetch request against grant expiry,
 * daily anti-addiction pull cap, channel endpoint allowlist, and SSRF hardening.
 *
 * Caller must free the returned string with `sw_mobile_free_string`.
 */
char *sw_mobile_social_authorize_fetch_json(
    SwMobileHandle *handle,
    const char *request_json_utf8
);

/**
 * Parse raw untrusted feed bytes (X API v2 JSON, RSS/Atom XML, Bluesky JSON, Nostr JSON),
 * strip prompt-injection/BiDi/ZWSP/Tag/tracking artifacts into RAM quarantine, and return
 * a strictly `tools = []` calm-digest prompt envelope.
 *
 * Caller must free the returned string with `sw_mobile_free_string`.
 */
char *sw_mobile_social_ingest_and_build_digest_prompt_json(
    SwMobileHandle *handle,
    const char *channel_utf8,
    const char *raw_body_utf8
);

/**
 * Instant Panic Kill-Switch & Shred for the Social Airlock: zeroes all in-RAM `Zeroizing`
 * BYO tokens, revokes all social grants, and wipes `SocialQuarantineStore` (`0 B` egress).
 *
 * Caller must free the returned string with `sw_mobile_free_string`.
 */
char *sw_mobile_social_panic_wipe(SwMobileHandle *handle);

/**
 * Load or provision the device's persistent NIST FIPS 203 (`ML-KEM-768`) + FIPS 204
 * (`ML-DSA-65`) Post-Quantum identity sealed inside the encrypted vault (`0 B` cloud egress).
 *
 * Caller must free the returned string with `sw_mobile_free_string`.
 */
char *sw_mobile_pq_identity_get_or_create_json(SwMobileHandle *handle);

/**
 * Export the offline user-held BIP-350 Bech32m Post-Quantum recovery key (`swpq1...`)
 * for this device's persistent identity (`0 B` cloud egress, zero cloud escrow).
 *
 * Caller must free the returned string with `sw_mobile_free_string`.
 */
char *sw_mobile_pq_export_recovery_key_json(SwMobileHandle *handle);

/**
 * Validate an offline `swpq1...` Bech32m recovery key checksum and return its non-secret
 * fingerprint and derived public-key SHA-256 digests (`0 B` cloud egress).
 *
 * Caller must free the returned string with `sw_mobile_free_string`.
 */
char *sw_mobile_pq_verify_recovery_key_json(const char *swpq_key_utf8);

/**
 * Deterministically recover a FIPS 203/204 Post-Quantum device identity from an offline
 * `swpq1...` Bech32m key and seal it into the current device's vault (`0 B` cloud egress).
 *
 * Caller must free the returned string with `sw_mobile_free_string`.
 */
char *sw_mobile_pq_recover_identity_json(
    SwMobileHandle *handle,
    const char *swpq_key_utf8
);

/**
 * Sign a UTF-8 challenge with the device's NIST FIPS 204 `ML-DSA-65` key (`3,309 B`).
 *
 * Caller must free the returned string with `sw_mobile_free_string`.
 */
char *sw_mobile_pq_sign_challenge_json(
    SwMobileHandle *handle,
    const char *message_utf8,
    const char *context_or_null
);

/**
 * Verify a NIST FIPS 204 `ML-DSA-65` signature (`0 B` cloud egress).
 *
 * Caller must free the returned string with `sw_mobile_free_string`.
 */
char *sw_mobile_pq_verify_signature_json(
    const char *verifying_key_hex_utf8,
    const char *message_utf8,
    const char *context_or_null,
    const char *signature_hex_utf8
);

/**
 * Seal a UTF-8 payload into a portable `SWMV` v2 envelope (`ML-KEM-768` + `AES-256-GCM` +
 * `ML-DSA-65`, `0 B` cloud egress).
 *
 * Caller must free the returned string with `sw_mobile_free_string`.
 */
char *sw_mobile_pq_seal_backup_json(
    SwMobileHandle *handle,
    const char *plaintext_utf8,
    const char *aad_label_or_null
);

/**
 * Verify and decrypt a portable `SWMV` v2 (`ML-KEM-768` + `AES-256-GCM` + `ML-DSA-65`)
 * backup envelope using the active or recovered Post-Quantum identity (`0 B` cloud egress).
 *
 * Caller must free the returned string with `sw_mobile_free_string`.
 */
char *sw_mobile_pq_open_backup_json(
    SwMobileHandle *handle,
    const char *envelope_json_utf8
);

/**
 * 1-tap cryptographic key shred for the device's Post-Quantum identity root and Social
 * Airlock (`0 B` cloud egress). Caller should also delete platform Keychain/Keystore keys.
 *
 * Caller must free the returned string with `sw_mobile_free_string`.
 */
char *sw_mobile_pq_shred_identity_json(SwMobileHandle *handle);

/**
 * Build capability-tiered Router (`FunctionGemma-270M`), Builder (`LFM3-1.7B`), and
 * Clinical (`MedGemma-2-E4B`) prompts + measured token/widget budgets tailored to the
 * host device's live RAM, thermal pressure, KV precision, and optional probed
 * `DeviceServiceMap` JSON (`0 B` cloud egress).
 *
 * Caller must free the returned string with `sw_mobile_free_string`.
 */
char *sw_mobile_build_capability_prompt_json(
    SwMobileHandle *handle,
    const char *device_service_map_json_or_null,
    const char *app_id_or_null
);

/**
 * Set or reset the active mobile builder KV-cache quantization precision (`"auto"`,
 * `"rotated_q4_0"`, `"gsq_q4_0"`, `"rotated_q4k2v"`, `"turboquant_k3v2"` / `"turboquant"`,
 * `"rotated_q2_0"`, `"q8_0"`, `"f16"`, `"f32"`).
 *
 * Caller must free the returned string with `sw_mobile_free_string`.
 */
char *sw_mobile_set_kv_precision_json(
    SwMobileHandle *handle,
    const char *precision_str_utf8
);

/**
 * List all 10 built-in default iOS/Android replacement Micro-App scaffolds and their
 * 30 composable evolution pathways (`0 B` cloud egress).
 *
 * Caller must free the returned string with `sw_mobile_free_string`.
 */
char *sw_mobile_list_default_app_scaffolds_json(const SwMobileHandle *handle);

/**
 * Install a built-in `v1` default phone app scaffold into the encrypted vault, optionally
 * seeding realistic offline demo records, and return `{ ok, bundle, rendered_state, pathways }`.
 *
 * Caller must free the returned string with `sw_mobile_free_string`.
 */
char *sw_mobile_install_default_app_scaffold_json(
    SwMobileHandle *handle,
    const char *scaffold_id_utf8,
    bool seed_demo_data
);

/**
 * Evolve an installed default phone app scaffold along one of its composable evolution pathways,
 * saving an immutable pre-mutation snapshot while preserving all encrypted user records.
 *
 * Caller must free the returned string with `sw_mobile_free_string`.
 */
char *sw_mobile_evolve_default_app_pathway_json(
    SwMobileHandle *handle,
    const char *scaffold_id_utf8,
    const char *pathway_id_utf8
);

/**
 * Apply a structured direct in-place user edit patch (`DirectAppEditPatch` JSON) to any
 * installed micro-app, saving an immutable rollback snapshot while preserving 100% of records.
 *
 * Caller must free the returned string with `sw_mobile_free_string`.
 */
char *sw_mobile_edit_micro_app_direct_json(
    SwMobileHandle *handle,
    const char *app_id_utf8,
    const char *patch_json_utf8
);

/**
 * Run a real on-device inference, compressed KV-cache (`F16` vs `RotatedQ4_0` vs `TurboQuantK3V2`),
 * ARMv9 SME2 parity, Android Vulkan 10-kernel SPIR-V GPU parity, and OS RSS/Jetsam headroom
 * endurance benchmark with `0 B` cloud egress.
 *
 * Caller must free the returned string with `sw_mobile_free_string`.
 */
char *sw_mobile_benchmark_live_inference_json(
    SwMobileHandle *handle,
    const char *kv_precision_utf8,
    uint32_t num_tokens
);

/**
 * Execute the complete `selfware-device-probe-v2` verified hardware, backend, 6-mode KV,
 * residency, 12-interface peripheral HAL, 10-scaffold + 24-blueprint capability, and
 * NIST FIPS 203/204 Post-Quantum self-test suite, returning a SHA-256-sealed JSON report
 * (`0 B` cloud egress).
 *
 * Caller must free the returned string with `sw_mobile_free_string`.
 */
char *sw_mobile_run_verified_device_probe_json(
    SwMobileHandle *handle,
    const char *host_sensor_json_or_null
);

/**
 * Execute a strictly local read-only cross-app vault query (`query_vault_records`, `0 B` egress).
 * Caller must free the returned string with `sw_mobile_free_string`.
 */
char *sw_mobile_query_vault_records_json(
    SwMobileHandle *handle,
    const char *request_json_utf8
);

/**
 * Manage or evaluate offline local trigger rules (`schedule_local_trigger`, `0 B` egress).
 * Caller must free the returned string with `sw_mobile_free_string`.
 */
char *sw_mobile_local_triggers_json(
    SwMobileHandle *handle,
    const char *request_json_utf8
);

/**
 * Confirm and seal a biometric-gated PQ-wrapped `swbk1` offline vault backup (`0 B` egress).
 * Caller must free the returned string with `sw_mobile_free_string`.
 */
char *sw_mobile_confirm_export_encrypted_backup_json(
    SwMobileHandle *handle,
    const char *request_json_utf8,
    const char *biometric_proof_json_utf8
);

/**
 * Read or update local encrypted user preferences (`manage_local_memory_and_prefs`, `0 B` egress).
 * Caller must free the returned string with `sw_mobile_free_string`.
 */
char *sw_mobile_user_prefs_json(
    SwMobileHandle *handle,
    const char *request_json_utf8
);

/**
 * Split the device's 256-bit `R_pq` sovereign root into `M`-of-`N` pure-Rust `GF(256)` Shamir
 * Bech32m `swpqs1...` shares (`2 <= M <= N <= 7`, `0 B` egress).
 * Caller must free the returned string with `sw_mobile_free_string`.
 */
char *sw_mobile_pq_split_shamir_json(
    SwMobileHandle *handle,
    uint8_t threshold_m,
    uint8_t total_n
);

/**
 * Statelessly decode non-secret metadata from a `swpqs1...` Shamir share (`0 B` egress).
 * Caller must free the returned string with `sw_mobile_free_string`.
 */
char *sw_mobile_pq_decode_shamir_share_json(const char *share_utf8);

/**
 * Reconstruct the device's PQ sovereign identity from `>= M` `swpqs1...` Shamir shares (`0 B` egress).
 * Caller must free the returned string with `sw_mobile_free_string`.
 */
char *sw_mobile_pq_reconstruct_shamir_json(
    SwMobileHandle *handle,
    const char *shares_json_array_utf8,
    bool persist_to_vault
);

/**
 * Verify the SHA-256 + NIST FIPS 204 `ML-DSA-65` commit chain of a local workspace (`0 B` egress).
 * Caller must free the returned string with `sw_mobile_free_string`.
 */
char *sw_mobile_workspace_verify_pq_chain_json(
    SwMobileHandle *handle,
    const char *workspace_id
);

/**
 * Validate a single-use hardware `BiometricApprovalProof` for a pending critical intent (`0 B` egress).
 * Caller must free the returned string with `sw_mobile_free_string`.
 */
char *sw_mobile_confirm_biometric_intent_json(
    SwMobileHandle *handle,
    const char *confirmation_nonce_utf8,
    const char *selected_option_utf8,
    const char *biometric_proof_json_utf8
);

/**
 * Atomically roll back the most recent bounded multi-step chain execution (`0 B` egress).
 * Caller must free the returned string with `sw_mobile_free_string`.
 */
char *sw_mobile_rollback_chain_snapshot_json(
    SwMobileHandle *handle,
    const char *rollback_snapshot_id_utf8
);

/**
 * Package a local `WorkspaceScm` workspace into a DLP-scrubbed, `DENIED_PATHS`-excluded,
 * optionally FIPS 204 `ML-DSA-65` signed `.zip` archive under `<vault_dir>/exports/` (`0 B` egress).
 * Caller must free the returned string with `sw_mobile_free_string`.
 */
char *sw_mobile_package_workspace_zip_json(
    SwMobileHandle *handle,
    const char *request_json_utf8
);

/**
 * Safely inspect a `.zip` workspace archive Central Directory WITHOUT extracting
 * (zip-bomb, traversal, symlink, executable guard + `ML-DSA-65` manifest verification; `0 B` egress).
 * Caller must free the returned string with `sw_mobile_free_string`.
 */
char *sw_mobile_inspect_workspace_zip_json(
    const char *zip_path_utf8
);

/**
 * Execute Sovereign VFS safe viewer classification, BM25 + exact-field grounded retrieval,
 * or post-generation citation/numeric verification (`0 B` egress).
 * Caller must free the returned string with `sw_mobile_free_string`.
 */
char *sw_mobile_vfs_retrieve_and_verify_json(
    SwMobileHandle *handle,
    const char *request_json_utf8
);

/**
 * Audit a declarative `MicroAppBundle` or live rendered viewport geometry snapshot against
 * WCAG 2.1 contrast, Apple HIG (`>= 44pt`), Material 3 (`>= 48dp`), safe areas, non-overlap,
 * destructive spacing, and text overflow guidelines (`0 B` egress).
 * Caller must free the returned string with `sw_mobile_free_string`.
 */
char *sw_mobile_audit_layout_guidelines_json(
    const char *request_json_utf8
);

/**
 * List all 100 canonical parametric app archetypes (or filter by one of the 10 families when
 * `family_filter_or_null` is non-NULL) with default OKLCH palettes, semantic slots, honest
 * device capability bindings, and 4 directly executable 1-click next-step chips (`0 B` egress).
 * Caller must free the returned string with `sw_mobile_free_string`.
 */
char *sw_mobile_list_app_archetypes_json(
    const char *family_filter_or_null
);

/**
 * Instantiate one of the 100 canonical parametric app archetypes with OKLCH WCAG-verified
 * tokens, honest device-specific capability activation/degradation, Stage 1-3 UI oracle report,
 * and 4 directly executable 1-click next-step suggestions (`0 B` egress).
 * `handle` may be NULL for stateless recall or non-NULL to persist into the encrypted vault.
 * Caller must free the returned string with `sw_mobile_free_string`.
 */
char *sw_mobile_recall_app_archetype_json(
    SwMobileHandle *handle,
    const char *request_json_utf8
);

/**
 * Apply live `< 2 ms` deterministic semantic UI sculpting (`sculpt_ui_surface`) or direct
 * 1-click suggestion execution (`suggestion` / `suggestion_index`: 1..=4) with closed-loop
 * OKLCH WCAG solving, 1-tap Undo history, and 4 fresh contextual next-step chips (`0 B` egress).
 * Caller must free the returned string with `sw_mobile_free_string`.
 */
char *sw_mobile_sculpt_ui_surface_json(
    SwMobileHandle *handle,
    const char *request_json_utf8
);

/**
 * Execute a pre-compiled 1-click `OneClickNextStepSuggestion` chip in `< 2 ms` with zero LLM
 * round-trip, returning the updated bundle, WCAG-verified OKLCH tokens, Stage 1-3 UI oracle
 * report, and 4 fresh follow-up suggestions (`0 B` egress).
 * Caller must free the returned string with `sw_mobile_free_string`.
 */
char *sw_mobile_apply_one_click_suggestion_json(
    SwMobileHandle *handle,
    const char *request_json_utf8
);

/**
 * Run the headless 5-viewport Stage 1-3 UI Validation Oracle (schema/security + all 4 WCAG 2.1
 * themes + all 5 viewports incl. `fontScale=2.0` & RTL) on a `MicroAppBundle` or `archetype_id`
 * (`0 B` egress).
 * Caller must free the returned string with `sw_mobile_free_string`.
 */
char *sw_mobile_validate_ui_oracle_json(
    const char *request_json_utf8
);

/**
 * Round-trip, verify, taint-partition, and canonicalize 4-File Sovereign Markdown Context
 * documents (`INTENT.md`, `CANONICAL.md`, `CONTEXT.md`, `EVOLUTION_LOG.md`) and structured
 * `CanonicalDataRecord` tables (`MC1`-`MC4`, `0 B` egress).
 * Caller must free the returned string with `sw_mobile_free_string`.
 */
char *sw_mobile_markdown_context_roundtrip_json(
    const char *request_json_utf8
);

/**
 * Export a Bubble-Safe sanitized blueprint (DLP/PII-scrubbed `INTENT.md` + bijective zero-egress
 * `CANONICAL.md` + canonicalized demo seed), strictly stripping `CONTEXT.md`, `records.enc`,
 * `EVOLUTION_LOG.md`, and untrusted OCR blocks (`MC4`, requires `explicit_user_consent: true`,
 * `0 B` egress).
 * Caller must free the returned string with `sw_mobile_free_string`.
 */
char *sw_mobile_export_sanitized_blueprint_json(
    const char *request_json_utf8
);

/**
 * Return the structured plain-language `SacredSpaceDisclaimerPayload` JSON (`0 B` egress).
 * Safe to call before `sw_mobile_init` during First Launch welcome onboarding.
 * Caller must free the returned string with `sw_mobile_free_string`.
 */
char *sw_mobile_sacred_space_disclaimer_json(void);

/**
 * Build a plain-language `PlainLanguagePermissionGuide` JSON for `task_utf8` using the
 * runtime's effective device capabilities, user toggles, and active `PrivacyMode` (`0 B` egress).
 * Caller must free the returned string with `sw_mobile_free_string`.
 */
char *sw_mobile_permission_guide_json(
    SwMobileHandle *handle,
    const char *task_utf8
);

/**
 * Return plain-language `PlainLanguagePermissionCard` JSON entries for all 12 peripheral
 * interfaces on this device under the active `PrivacyMode` (`0 B` egress).
 * Caller must free the returned string with `sw_mobile_free_string`.
 */
char *sw_mobile_permission_cards_json(SwMobileHandle *handle);

/**
 * Return the runtime's startup `VaultMigrationReport`, live `VaultHealthStatus`, and any
 * quarantined unreadable store receipts (`0 B` egress).
 * Caller must free the returned string with `sw_mobile_free_string`.
 */
char *sw_mobile_vault_migration_status_json(SwMobileHandle *handle);

/**
 * Execute one grounded, policy-gated Deep Assistant turn (`AssistantTurnRequest` JSON)
 * with measured context budgeting, best-intentions alignment, VFS citations, and
 * encrypted or RAM-only burnable thread state (`0 B` egress).
 * Caller must free the returned string with `sw_mobile_free_string`.
 */
char *sw_mobile_assistant_turn_json(
    SwMobileHandle *handle,
    const char *request_json_utf8
);

/**
 * List, inspect, create, or delete Deep Assistant threads (`op`: `"list"`, `"get"`,
 * `"create"`, `"delete"`, `0 B` egress). `Burnable` threads stay strictly in RAM.
 * Caller must free the returned string with `sw_mobile_free_string`.
 */
char *sw_mobile_assistant_thread_json(
    SwMobileHandle *handle,
    const char *request_json_utf8
);

/**
 * Cryptographically burn and zeroize a Deep Assistant thread (or pass `NULL`/empty
 * `thread_id_utf8` to zeroize all active ephemeral/burnable threads; `0 B` egress).
 * Caller must free the returned string with `sw_mobile_free_string`.
 */
char *sw_mobile_assistant_burn_thread_json(
    SwMobileHandle *handle,
    const char *thread_id_utf8
);

/**
 * Execute a bounded, deterministic, zero-egress Invisible Forces scan across RTL-SDR RX
 * (`24-1766 MHz`), 16 kHz acoustic FFT, >=44.1/48 kHz ultrasonic check, 3-axis IMU/EMF,
 * passive BLE/Wi-Fi hygiene, baro/lux comfort radar, or Mirage OCR quarantine (`0 B` egress).
 * Caller must free the returned string with `sw_mobile_free_string`.
 */
char *sw_mobile_invisible_forces_scan_json(
    SwMobileHandle *handle,
    const char *request_json_utf8
);

/**
 * Execute a forgiving, context-aware Smart Coach turn (`parse_or_add`, `snooze`, `complete`,
 * `cancel`, or `list`) with `<= 280` char primary reply, `<= 420` char detail card, `<= 4`
 * quick chips, bounded Undo (`32`), and `L3_BURNABLE` or `EncryptedVault` persistence (`0 B` egress).
 * Caller must free the returned string with `sw_mobile_free_string`.
 */
char *sw_mobile_smart_coach_turn_json(
    SwMobileHandle *handle,
    const char *request_json_utf8
);

/**
 * Revert the most recent Smart Coach mutation (or target `action_id_utf8` when non-NULL/non-empty)
 * from the bounded 32-entry Undo ring buffer (`0 B` egress).
 * Caller must free the returned string with `sw_mobile_free_string`.
 */
char *sw_mobile_smart_coach_undo_json(
    SwMobileHandle *handle,
    const char *action_id_utf8
);

/**
 * Evaluate passive BLE advertisement co-movement persistence (`S = 0.9720`, `tx_requested == true`
 * fails closed, ephemeral `Zeroizing<[u8; 32]>` HMAC-SHA256 salt, `<UNTRUSTED_BLE_ADV>` quarantine,
 * stationary-neighbor suppression under `< 3` zones or `< 15` minutes, `0 B` cloud egress).
 * Caller must free the returned string with `sw_mobile_free_string`.
 */
char *sw_mobile_ble_comovement_score_json(
    const char *request_json_utf8
);

/**
 * Evaluate a strictly read-only NFC / optical-QR eyes-free habit checkpoint (`S = 0.9500`,
 * `nfc_write_requested == true` fails closed, `<UNTRUSTED_NFC_NDEF>` quarantine, honest non-NFC
 * `qr_optical_checkpoint` fallback, `[45, 30, 65]` ms haptic cadence, `<= 40`-word Grice reply,
 * reversible `undo_token`, `0 B` cloud egress).
 * Caller must free the returned string with `sw_mobile_free_string`.
 */
char *sw_mobile_readonly_nfc_checkpoint_json(
    const char *request_json_utf8
);

/**
 * Evaluate rolling-shutter row-luminance LED/OLED PWM flicker (`100..2400 Hz`) via exact DFT
 * (`S = 0.9490`, strict Nyquist `2 * max_freq_hz <= line_readout_hz`, IEEE 1789 comfort band,
 * `0 B` persisted camera frames, `HAI_DEF_NON_DIAGNOSTIC_DISCLAIMER`, `0 B` cloud egress).
 * Caller must free the returned string with `sw_mobile_free_string`.
 */
char *sw_mobile_rolling_shutter_pwm_json(
    const char *request_json_utf8
);

/**
 * Evaluate the hardware-honest `dg5`/`dg6` (`700..1799 MiB` available RAM) low-RAM survival plan
 * (`S = 0.9430`, locks `turboquant_k3v2`, rejects `f16`/`bf16`/`q8_0` fail-closed, clamps
 * `max_loops = 1`, selects `eink_flat` compact layout, quarantines `<UNTRUSTED_VISION_OCR>`
 * locally, `0 B` cloud egress).
 * Caller must free the returned string with `sw_mobile_free_string`.
 */
char *sw_mobile_low_ram_survival_plan_json(
    const char *request_json_utf8
);

/**
 * Evaluate zero-recording `300..3400 Hz` speech-band vs broadband dBA acoustic focus masking
 * and forgiving ultradian Pomodoro break nudges (`S = 0.9405`, `Zeroizing<Vec<f32>>` RAM buffer,
 * `persisted_pcm_bytes == 0`, NIOSH `<= 75 dBA` safe ceiling, quiet hours & `<= 3/day` cap,
 * `0 B` cloud egress).
 * Caller must free the returned string with `sw_mobile_free_string`.
 */
char *sw_mobile_acoustic_pomodoro_masker_json(
    const char *request_json_utf8
);

/**
 * Encode and/or verify `SWQR1` multi-QR (`8..10` frames, `<= 900` chars each) `SWPQP1`
 * post-quantum selective-disclosure proofs (`ML-DSA-65` + `0x00`/`0x01`/`0x02` salted Merkle)
 * 100% offline (`"action":"encode_demo_and_verify"` or `"action":"verify_frames"`, `0 B` network).
 * Caller must free the returned string with `sw_mobile_free_string`.
 */
char *sw_mobile_swpqp1_qr_roundtrip_verify_json(
    const char *request_json_utf8
);

/**
 * Evaluate checkout/fine-print OCR inside `<UNTRUSTED_VISION_OCR>` (`tools_disabled: true`) for
 * hidden auto-renewal, trial-to-paid traps, pre-checked upsells, and roachtel cancel asymmetry,
 * arming a local pre-renewal cancellation cutoff alert (`#06`, `S = 0.9355`, `lead_days >= 3`,
 * reversible `swundo1_*` `undo_token`, `0 B` cloud egress).
 * Caller must free the returned string with `sw_mobile_free_string`.
 */
char *sw_mobile_dark_pattern_roachtel_shield_json(
    const char *request_json_utf8
);

/**
 * Evaluate `>= 44.1/48 kHz` audio over `Zeroizing<Vec<f32>>` (`persisted_pcm_bytes == 0`) for
 * narrowband `18.0..22.0 kHz` cross-device retail/TV beacons or modulated DolphinAttack carriers
 * (`16 kHz` fails closed with `UnobservableNyquistNeeds48k`; `snr_db >= 12.0` triggers
 * `audio_in -> whisper_local` quarantine hot-swap; `#08`, `S = 0.9310`, `0 B` cloud egress).
 * Caller must free the returned string with `sw_mobile_free_string`.
 */
char *sw_mobile_ultrasonic_48khz_beacon_shield_json(
    const char *request_json_utf8
);

/**
 * Fuse barometric pressure tendency (`dp_3h_hpa <= -2.0` rapid drop / `<= -4.0` severe storm front)
 * with 3-axis magnetometer `50/60 Hz` AC mains-hum envelope (`mains_hum_ut < 0.08` grid-dropout
 * detection) inside `Zeroizing` buffers, emitting an offline readiness checklist and flash-vault
 * `osm_emergency_shelters_fts5` waypoint query spec (`#09`, `S = 0.9195`, `0 B` cloud egress).
 * Caller must free the returned string with `sw_mobile_free_string`.
 */
char *sw_mobile_baro_mains_storm_outage_kit_json(
    const char *request_json_utf8
);

/**
 * Evaluate a hardware-honest caregiver check-in for non-NFC tablets (`dg1`, `dg4`, `dg5`, `dg10`),
 * suppressing fake NFC prompts (`nfc_prompt_suppressed: true`, `transport: "qr_optical_care_fallback"`),
 * quarantining QR payloads inside `<UNTRUSTED_QR_PAYLOAD>` (`tools_disabled: true`), enforcing
 * WCAG AAA `relaxed_a11y` (`min_contrast_ratio: 7.0`, `min_hit_target_dp: 48`), and emitting a
 * reversible `swundo1_*` receipt (`#10`, `S = 0.9190`, `0 B` cloud egress).
 * Caller must free the returned string with `sw_mobile_free_string`.
 */
char *sw_mobile_non_nfc_tablet_qr_care_checkin_json(
    const char *request_json_utf8
);

/**
 * Fuse 3-axis contact IMU crest factor (`peak / rms`), magnetic `50/60 Hz` line/slip frequency,
 * and `16 kHz` (`<= 8000 Hz` Nyquist) acoustic FFT bearing harmonic ratio inside `Zeroizing`
 * buffers (`persisted_raw_bytes == 0`), classifying `healthy_baseline`, `early_lubrication_wear`,
 * or `imbalance_or_bearing_fault` with a mandatory non-diagnostic preventive maintenance disclaimer
 * (`#11`, `S = 0.9165`, `0 B` cloud egress).
 * Caller must free the returned string with `sw_mobile_free_string`.
 */
char *sw_mobile_imu_mag_bearing_inspector_json(
    const char *request_json_utf8
);

/**
 * Classify candidate endpoints (`Ollama :11434`, `LM Studio :1234`, `llama.cpp / MLX :8080`,
 * `vLLM :8000`, `SGLang :30000`, `Bundled FunctionGemma :8787`, mTLS RFC1918 / Tailscale LAN peers,
 * `https://openrouter.ai/api/v1`, `https://router.huggingface.co/v1`) into `SovereignLoopback`,
 * `PrivateLanCompute`, `HuggingFaceProvider`, or `ExternalCloud`, blocking spoofed subdomains
 * (`localhost.evil.com`), embedded `user:pass@`, and cloud IMDS (`169.254.169.254`), enforcing
 * `EE1` per-origin API-key isolation, and scoring capability readiness (`0 B` cloud egress).
 * Caller must free the returned string with `sw_mobile_free_string`.
 */
char *sw_mobile_discover_and_probe_endpoints_json(
    const char *request_json_utf8
);

/**
 * Hardware-aware local inference stack planner and command/config builder across `in_process_rust`
 * (`selfware-rust-native`), `llama_server`, `mlx_lm_server`, `ollama_serve`, and `strata_engine`,
 * enforcing `EE3`: `127.0.0.1:<port>` loopback bind, RAM budget gate (`LocalStackRamExceeded`),
 * 4-bit KV (`gsq_q4_0` / `rotated_q4_0` / `turboquant_k3v2`) when `total_ram_mb <= 8192`, optional
 * `--ple` n-gram SSD mmap & `--mmproj`, and thermal downshift/refusal at `thermal_level >= 3`.
 * Caller must free the returned string with `sw_mobile_free_string`.
 */
char *sw_mobile_spawn_local_inference_stack_json(
    const char *request_json_utf8
);

/**
 * Connect and filter the OpenRouter Zero-Data-Retention (`data_collection == "deny"`) catalog,
 * enforcing `EE2`: fails closed with `OpenRouterAirgapBlocked` when `airgap_hard_lock == true` or
 * `user_airlock_consented == false`, holds key material in `Zeroizing<String>`
 * (`persisted_plaintext_key_bytes == 0`, `key_storage: "os_keychain_or_strongbox"`), filters for
 * `tool_calling == true` & budget/context bounds, and attaches mandatory L3 PII redaction policy.
 * Caller must free the returned string with `sw_mobile_free_string`.
 */
char *sw_mobile_connect_openrouter_catalog_json(
    const char *request_json_utf8
);

/**
 * Generate a validated `[models.<alias>]` TOML snippet and mobile vault endpoint profile with
 * family-tuned sampling defaults (`Qwen`, `FunctionGemma`, `Ouro`, `Nanbeige`, `Llama`), enforcing
 * `EE4`: fails closed if any raw secret/API key appears in TOML (`plaintext_secret_bytes == 0`)
 * and emits a deterministic `swcfg_undo_<hash>` rollback token plus prior snapshot hash.
 * Caller must free the returned string with `sw_mobile_free_string`.
 */
char *sw_mobile_configure_and_register_endpoint_json(
    const char *request_json_utf8
);

/**
 * Bind verified endpoints across the 7 canonical workload slots (`router_270m`, `mechanical`,
 * `edit`, `planning`, `synthesis`, `private_vault_l3`, and `warden_verify`), enforcing `EE5`:
 * rejects assigning `ExternalCloud` to `private_vault_l3` or `warden_verify`
 * (`WorkloadPrivacyViolation`).
 * Caller must free the returned string with `sw_mobile_free_string`.
 */
char *sw_mobile_bind_workload_routing_matrix_json(
    const char *request_json_utf8
);

/**
 * Validate `llm-doctor` smoke checks (`health_ok`, `models_ok`, `tool_call_ok`, `sse_stream_ok`,
 * `measured_tok_per_s`), detect cycle-free ordered failover chains (`Local Stack -> LAN
 * Workstation -> Consented OpenRouter ZDR -> Bundled 270M Offline`), and guarantee non-empty
 * offline loopback termination (`EE6`, `0 B` cloud egress).
 * Caller must free the returned string with `sw_mobile_free_string`.
 */
char *sw_mobile_verify_endpoint_doctor_and_failover_json(
    const char *request_json_utf8
);

/**
 * Enable or disable debug/test-only P-256 software root and host-injected UID socket counter
 * seams (`false` on every default production `sw_mobile_init` handle).
 * Caller must free the returned string with `sw_mobile_free_string`.
 */
char *sw_mobile_set_debug_test_seams_json(
    SwMobileHandle *handle,
    bool allow_debug_seams
);

/**
 * Poll and record a whole-app / UID cumulative OS socket counter sample into the Rust privacy
 * ledger (`2`-sample lock-engaged baseline -> witness `delta == 0` required before
 * `whole_app_zero_egress_verified` can become `true`). Pass `< 0` when unsupported.
 * Caller must free the returned string with `sw_mobile_free_string`.
 */
char *sw_mobile_poll_os_uid_socket_witness_json(
    SwMobileHandle *handle,
    bool air_gap_hard_lock,
    int64_t os_uid_tx_bytes,
    int64_t os_uid_rx_bytes,
    bool from_os_kernel_reader
);

/**
 * Evaluate a raw FunctionGemma model proposal strictly outside the mobile trust boundary
 * (`max_calls = 1`, hard capability deny-list for Keychain/Keystore, attestation, arbitrary
 * network/SSRF, filesystem traversal, and shell/exec; deterministic domain/schema validation,
 * capability policy classification, and non-model-authored `approval_descriptor` synthesis
 * with zero side effects and `0 B` cloud egress).
 *
 * `handle` may be `NULL` for stateless evaluation or a valid handle from `sw_mobile_init`.
 * Caller must free the returned string with `sw_mobile_free_string`.
 */
char *sw_mobile_evaluate_bounded_functiongemma_proposal_json(
    const SwMobileHandle *handle,
    const char *raw_model_output_utf8,
    const char *user_transcript_utf8,
    bool active_app_present
);

/**
 * Commit a guarded Micro-App mutation fenced by `expected_op_generation`, persisting an encrypted
 * pre-commit WAL (`mutation_checkpoint_wal.enc`), verifying on-disk `bundle.enc` SHA-256, and
 * durably advancing monotonic `op_generation` (Omni CPU partial-mutation & stale-completion fence).
 * Caller must free the returned string with `sw_mobile_free_string`.
 */
char *sw_mobile_commit_guarded_mutation_json(
    SwMobileHandle *handle,
    const char *req_json_utf8
);

/**
 * Inspect and reconcile any interrupted partial-mutation checkpoint WAL (`mutation_checkpoint_wal.enc`)
 * and verify checkpoint state, durable `op_generation`, and on-disk `bundle.enc` SHA-256 agreement.
 * Caller must free the returned string with `sw_mobile_free_string`.
 */
char *sw_mobile_reconcile_mutation_checkpoints_json(
    SwMobileHandle *handle
);

/**
 * Propose a model fallback explicitly (never silently substituting models!), enforcing role-specific
 * policy (FunctionGemma router-only, Bonsai/Inkling blocked, SLQ/Omni gated) and staging a single-use
 * payload-and-`op_generation`-bound approval descriptor requiring user consent.
 * Caller must free the returned string with `sw_mobile_free_string`.
 */
char *sw_mobile_propose_model_fallback_json(
    SwMobileHandle *handle,
    const char *req_json_utf8
);

/**
 * Record an offline/online connectivity transition while preserving the selected model, privacy
 * posture, and pending task across connectivity recovery and process restart.
 * Caller must free the returned string with `sw_mobile_free_string`.
 */
char *sw_mobile_notify_connectivity_transition_json(
    SwMobileHandle *handle,
    const char *req_json_utf8
);

/**
 * Return the authoritative mobile role-specific model policy table and active model policy.
 * `handle` may be `NULL` or a valid handle from `sw_mobile_init`.
 * Caller must free the returned string with `sw_mobile_free_string`.
 */
char *sw_mobile_model_role_policy_json(
    SwMobileHandle *handle
);

#ifdef __cplusplus
}
#endif

#endif /* SELFWARE_MOBILE_H */
