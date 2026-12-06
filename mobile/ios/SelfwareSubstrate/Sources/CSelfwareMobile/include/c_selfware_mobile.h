#ifndef C_SELFWARE_MOBILE_BRIDGE_H
#define C_SELFWARE_MOBILE_BRIDGE_H

#include <stddef.h>
#include <stdint.h>

#if defined(__has_include)
#if __has_include("../../../../../../crates/selfware-mobile/include/selfware_mobile.h")
#include "../../../../../../crates/selfware-mobile/include/selfware_mobile.h"
#define SELFWARE_MOBILE_HEADER_INCLUDED 1
#elif __has_include("selfware_mobile.h")
#include "selfware_mobile.h"
#define SELFWARE_MOBILE_HEADER_INCLUDED 1
#endif
#endif

#ifndef SELFWARE_MOBILE_HEADER_INCLUDED
#ifdef __cplusplus
extern "C" {
#endif

#define SW_MOBILE_KEY_LEN 32u
#define SW_MOBILE_PRIVACY_SOVEREIGN_DEVICE_ONLY 0u
#define SW_MOBILE_PRIVACY_ALLOW_PRIVATE_LAN_PAIRING 1u
#define SW_MOBILE_EVENT_FOREGROUND 0u
#define SW_MOBILE_EVENT_BACKGROUND 1u
#define SW_MOBILE_EVENT_MEMORY_WARNING 2u
#define SW_MOBILE_EVENT_THERMAL_CHANGE 3u

typedef struct SwMobileHandle SwMobileHandle;
typedef void (*SwMobileTokenCallback)(const char *token_utf8, void *user_data);

SwMobileHandle *sw_mobile_init(
    const char *vault_dir_utf8,
    const uint8_t *device_key_32,
    size_t device_key_len,
    uint8_t privacy_mode
);
char *sw_mobile_probe_device_json(SwMobileHandle *handle);
char *sw_mobile_route_voice_intent(SwMobileHandle *handle, const char *transcript_utf8);
char *sw_mobile_build_or_edit_micro_app(
    SwMobileHandle *handle,
    const char *prompt_utf8,
    const char *target_app_id_utf8,
    const char *neural_bundle_json_utf8,
    SwMobileTokenCallback on_token,
    void *user_data
);
char *sw_mobile_list_micro_apps_json(SwMobileHandle *handle);
char *sw_mobile_get_micro_app_json(SwMobileHandle *handle, const char *app_id_utf8);
char *sw_mobile_rollback_micro_app(SwMobileHandle *handle, const char *app_id_utf8, uint64_t target_version);
char *sw_mobile_privacy_ledger_json(SwMobileHandle *handle);
int32_t sw_mobile_on_lifecycle_event(SwMobileHandle *handle, uint32_t event_code);
char *sw_mobile_load_models(
    SwMobileHandle *handle,
    const char *models_dir_utf8
);
char *sw_mobile_voice_command(
    SwMobileHandle *handle,
    const char *transcript_utf8,
    const char *active_app_id_utf8,
    SwMobileTokenCallback on_token,
    void *user_data
);
char *sw_mobile_dispatch_action(
    SwMobileHandle *handle,
    const char *app_id_utf8,
    const char *action_payload_json_utf8
);
void sw_mobile_free_string(char *ptr);
void sw_mobile_destroy(SwMobileHandle *handle);

#ifdef __cplusplus
}
#endif
#endif // SELFWARE_MOBILE_HEADER_INCLUDED

#endif // C_SELFWARE_MOBILE_BRIDGE_H
