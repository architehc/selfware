/*
 * Selfware Mobile Core C99 ABI Header (selfware-mobile v0.10.0-alpha.1)
 *
 * Crash-safe FFI bridge for iOS (Swift) and Android (JNI / Kotlin).
 * All JSON strings returned by `sw_mobile_*` functions are heap-allocated
 * NUL-terminated UTF-8 strings that MUST be freed via `sw_mobile_free_string`.
 * All functions catch Rust panics internally and never unwind across C ABI.
 */

#ifndef SELFWARE_MOBILE_H
#define SELFWARE_MOBILE_H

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
 * Versioned cancellable streaming token callback.
 * Return `1` to continue generation, `0` to cancel cleanly, or `< 0` on callback exception/error.
 */
typedef int32_t (*SwMobileTokenCallbackV2)(const char *token_utf8, void *user_data);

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
 * Execute a complete on-device voice command turn with lock-free cancellable streaming
 * token callbacks (`SwMobileTokenCallbackV2`). Never holds the runtime state mutex across
 * callback invocation and CAS-commits any Micro-App mutation only if uncancelled.
 */
char *sw_mobile_voice_command_v2(
    SwMobileHandle *handle,
    const char *transcript_utf8,
    const char *active_app_id_utf8,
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
 * Synthesize or edit a declarative Micro-App with lock-free cancellable streaming token
 * callbacks (`SwMobileTokenCallbackV2`) and unlocked generation + CAS vault commit.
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

#ifdef __cplusplus
}
#endif

#endif /* SELFWARE_MOBILE_H */
