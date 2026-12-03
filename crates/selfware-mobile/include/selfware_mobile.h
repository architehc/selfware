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
 * @param user_data  Opaque caller context pointer passed to `sw_mobile_build_or_edit_micro_app`.
 */
typedef void (*SwMobileTokenCallback)(const char *token_utf8, void *user_data);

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
 * context cap, compute backend, and lifecycle posture as a JSON string.
 *
 * Caller must free the returned string with `sw_mobile_free_string`.
 */
char *sw_mobile_probe_device_json(SwMobileHandle *handle);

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
 * Synthesize a new declarative Micro-App or edit an existing one with automatic
 * pre-mutation encrypted rollback snapshots.
 *
 * @param handle                  Active runtime handle.
 * @param prompt_utf8             NUL-terminated UTF-8 voice/text instruction.
 * @param target_app_id_utf8      NULL/empty to create a new app, or existing `app_id` to edit.
 * @param neural_bundle_json_utf8 NULL/empty for local deterministic synthesis, or raw JSON
 *                                output from on-device LFM3-1.7B GGUF for strict validation.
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
 * List all Micro-Apps persisted in the encrypted vault as JSON.
 *
 * Caller must free the returned string with `sw_mobile_free_string`.
 */
char *sw_mobile_list_micro_apps_json(SwMobileHandle *handle);

/**
 * Decrypt and return a Micro-App bundle, `manifest.swl`, private `data.enc`,
 * and available rollback snapshot versions as JSON.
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
