/*
 * Selfware Android JNI Bridge (`libselfware_mobile_jni.so`)
 *
 * Maps `design.selfware.substrate.bridge.SelfwareCoreJni` external methods 1:1
 * onto the crash-safe C99 ABI in `crates/selfware-mobile/include/selfware_mobile.h`.
 */

#include <jni.h>
#include <stdbool.h>
#include <stdint.h>
#include <stdlib.h>

#include "selfware_mobile.h"

typedef struct {
    JNIEnv *env;
    jobject callback_obj;
    jmethodID on_token_method;
} JniTokenContext;

static size_t decode_utf8_step(const unsigned char *p, uint32_t *out_cp) {
    unsigned char b0 = p[0];
    if (b0 < 0x80u) {
        *out_cp = (uint32_t)b0;
        return 1u;
    }
    if ((b0 & 0xE0u) == 0xC0u) {
        unsigned char b1 = p[1];
        if (b0 >= 0xC2u && (b1 & 0xC0u) == 0x80u) {
            *out_cp = ((uint32_t)(b0 & 0x1Fu) << 6) | (uint32_t)(b1 & 0x3Fu);
            return 2u;
        }
        *out_cp = 0xFFFDu;
        return 1u;
    }
    if ((b0 & 0xF0u) == 0xE0u) {
        unsigned char b1 = p[1];
        if ((b1 & 0xC0u) == 0x80u) {
            unsigned char b2 = p[2];
            if ((b2 & 0xC0u) == 0x80u) {
                uint32_t cp = ((uint32_t)(b0 & 0x0Fu) << 12)
                    | ((uint32_t)(b1 & 0x3Fu) << 6)
                    | (uint32_t)(b2 & 0x3Fu);
                if (cp >= 0x800u && (cp < 0xD800u || cp > 0xDFFFu)) {
                    *out_cp = cp;
                    return 3u;
                }
            }
        }
        *out_cp = 0xFFFDu;
        return 1u;
    }
    if ((b0 & 0xF8u) == 0xF0u && b0 <= 0xF4u) {
        unsigned char b1 = p[1];
        if ((b1 & 0xC0u) == 0x80u) {
            unsigned char b2 = p[2];
            if ((b2 & 0xC0u) == 0x80u) {
                unsigned char b3 = p[3];
                if ((b3 & 0xC0u) == 0x80u) {
                    uint32_t cp = ((uint32_t)(b0 & 0x07u) << 18)
                        | ((uint32_t)(b1 & 0x3Fu) << 12)
                        | ((uint32_t)(b2 & 0x3Fu) << 6)
                        | (uint32_t)(b3 & 0x3Fu);
                    if (cp >= 0x10000u && cp <= 0x10FFFFu) {
                        *out_cp = cp;
                        return 4u;
                    }
                }
            }
        }
        *out_cp = 0xFFFDu;
        return 1u;
    }
    *out_cp = 0xFFFDu;
    return 1u;
}

/*
 * Convert standard UTF-8 (including 4-byte supplementary emojis) to a JNI jstring
 * via UTF-16 NewString so Android ART CheckJNI never rejects 4-byte UTF-8 sequences.
 */
static jstring new_jstring_from_utf8(JNIEnv *env, const char *utf8) {
    if (utf8 == NULL) {
        return NULL;
    }

    const unsigned char *p = (const unsigned char *)utf8;
    int all_ascii = 1;
    size_t utf16_len = 0u;

    while (*p != '\0') {
        if (*p < 0x80u) {
            ++utf16_len;
            ++p;
        } else {
            all_ascii = 0;
            uint32_t cp = 0u;
            p += decode_utf8_step(p, &cp);
            utf16_len += (cp >= 0x10000u) ? 2u : 1u;
        }
    }

    if (all_ascii) {
        return (*env)->NewStringUTF(env, utf8);
    }

    if (utf16_len > (size_t)INT32_MAX) {
        return NULL;
    }

    jchar stack_buf[512];
    jchar *u16 = stack_buf;
    int heap_alloc = 0;
    if (utf16_len > (sizeof(stack_buf) / sizeof(stack_buf[0]))) {
        u16 = (jchar *)malloc(utf16_len * sizeof(jchar));
        if (u16 == NULL) {
            return NULL;
        }
        heap_alloc = 1;
    }

    p = (const unsigned char *)utf8;
    size_t idx = 0u;
    while (*p != '\0') {
        uint32_t cp = 0u;
        p += decode_utf8_step(p, &cp);
        if (cp >= 0x10000u) {
            uint32_t v = cp - 0x10000u;
            u16[idx++] = (jchar)(0xD800u + (v >> 10));
            u16[idx++] = (jchar)(0xDC00u + (v & 0x3FFu));
        } else {
            u16[idx++] = (jchar)cp;
        }
    }

    jstring result = (*env)->NewString(env, u16, (jsize)idx);
    if (heap_alloc) {
        free(u16);
    }
    return result;
}

/*
 * Decode a Java jstring (UTF-16) to a heap-allocated NUL-terminated standard UTF-8 string
 * (converting surrogate pairs into 4-byte UTF-8 instead of JNI's CESU-8 Modified UTF-8).
 */
static char *jstring_dup_utf8(JNIEnv *env, jstring jstr) {
    if (jstr == NULL) {
        return NULL;
    }
    jsize len = (*env)->GetStringLength(env, jstr);
    if (len < 0) {
        return NULL;
    }
    const jchar *u16 = (*env)->GetStringChars(env, jstr, NULL);
    if (u16 == NULL) {
        return NULL;
    }

    size_t utf8_len = 0u;
    for (jsize i = 0; i < len; ++i) {
        uint32_t c = (uint32_t)u16[i];
        if (c == 0u || c < 0x80u) {
            utf8_len += 1u;
        } else if (c < 0x800u) {
            utf8_len += 2u;
        } else if (c >= 0xD800u && c <= 0xDBFFu && (i + 1) < len) {
            uint32_t c2 = (uint32_t)u16[i + 1];
            if (c2 >= 0xDC00u && c2 <= 0xDFFFu) {
                utf8_len += 4u;
                ++i;
            } else {
                utf8_len += 3u;
            }
        } else {
            utf8_len += 3u;
        }
    }

    char *out = (char *)malloc(utf8_len + 1u);
    if (out == NULL) {
        (*env)->ReleaseStringChars(env, jstr, u16);
        return NULL;
    }

    size_t pos = 0u;
    for (jsize i = 0; i < len; ++i) {
        uint32_t c = (uint32_t)u16[i];
        if (c == 0u) {
            out[pos++] = ' ';
        } else if (c < 0x80u) {
            out[pos++] = (char)c;
        } else if (c < 0x800u) {
            out[pos++] = (char)(0xC0u | (c >> 6));
            out[pos++] = (char)(0x80u | (c & 0x3Fu));
        } else if (c >= 0xD800u && c <= 0xDBFFu) {
            if ((i + 1) < len) {
                uint32_t c2 = (uint32_t)u16[i + 1];
                if (c2 >= 0xDC00u && c2 <= 0xDFFFu) {
                    uint32_t cp = 0x10000u + (((c - 0xD800u) << 10) | (c2 - 0xDC00u));
                    out[pos++] = (char)(0xF0u | (cp >> 18));
                    out[pos++] = (char)(0x80u | ((cp >> 12) & 0x3Fu));
                    out[pos++] = (char)(0x80u | ((cp >> 6) & 0x3Fu));
                    out[pos++] = (char)(0x80u | (cp & 0x3Fu));
                    ++i;
                    continue;
                }
            }
            out[pos++] = (char)0xEFu;
            out[pos++] = (char)0xBFu;
            out[pos++] = (char)0xBDu;
        } else if (c >= 0xDC00u && c <= 0xDFFFu) {
            out[pos++] = (char)0xEFu;
            out[pos++] = (char)0xBFu;
            out[pos++] = (char)0xBDu;
        } else {
            out[pos++] = (char)(0xE0u | (c >> 12));
            out[pos++] = (char)(0x80u | ((c >> 6) & 0x3Fu));
            out[pos++] = (char)(0x80u | (c & 0x3Fu));
        }
    }
    out[pos] = '\0';

    (*env)->ReleaseStringChars(env, jstr, u16);
    return out;
}

static void zeroize_and_free_cstr(char *buf) {
    if (buf == NULL) {
        return;
    }
    volatile char *wipe = (volatile char *)buf;
    for (size_t i = 0u; wipe[i] != '\0'; ++i) {
        wipe[i] = '\0';
    }
    free(buf);
}

static void jni_token_trampoline(const char *token_utf8, void *user_data) {
    if (token_utf8 == NULL || user_data == NULL) {
        return;
    }
    JniTokenContext *ctx = (JniTokenContext *)user_data;
    if (ctx->env == NULL || ctx->callback_obj == NULL || ctx->on_token_method == NULL) {
        return;
    }
    if ((*ctx->env)->ExceptionCheck(ctx->env)) {
        return;
    }
    jstring jtoken = new_jstring_from_utf8(ctx->env, token_utf8);
    if (jtoken == NULL) {
        return;
    }
    (void)(*ctx->env)->CallBooleanMethod(ctx->env, ctx->callback_obj, ctx->on_token_method, jtoken);
    (*ctx->env)->DeleteLocalRef(ctx->env, jtoken);
    if ((*ctx->env)->ExceptionCheck(ctx->env)) {
        return;
    }
}

static void init_token_context(
    JNIEnv *env,
    jobject callback,
    JniTokenContext *ctx,
    SwMobileTokenCallback *out_fn,
    void **out_user_data
) {
    ctx->env = NULL;
    ctx->callback_obj = NULL;
    ctx->on_token_method = NULL;
    *out_fn = NULL;
    *out_user_data = NULL;

    if (callback == NULL) {
        return;
    }
    jclass cb_cls = (*env)->GetObjectClass(env, callback);
    if (cb_cls == NULL) {
        if ((*env)->ExceptionCheck(env)) {
            (*env)->ExceptionClear(env);
        }
        return;
    }
    jmethodID mid = (*env)->GetMethodID(env, cb_cls, "onToken", "(Ljava/lang/String;)Z");
    (*env)->DeleteLocalRef(env, cb_cls);
    if (mid == NULL) {
        if ((*env)->ExceptionCheck(env)) {
            (*env)->ExceptionClear(env);
        }
        return;
    }
    ctx->env = env;
    ctx->callback_obj = callback;
    ctx->on_token_method = mid;
    *out_fn = jni_token_trampoline;
    *out_user_data = ctx;
}

static jstring take_rust_json_to_jstring(JNIEnv *env, char *raw) {
    if (raw == NULL) {
        return NULL;
    }
    if ((*env)->ExceptionCheck(env)) {
        sw_mobile_free_string(raw);
        return NULL;
    }
    jstring result = new_jstring_from_utf8(env, raw);
    sw_mobile_free_string(raw);
    return result;
}

static SwMobileHandle *handle_from_jlong(jlong raw_handle) {
    if (raw_handle == 0) {
        return NULL;
    }
    return (SwMobileHandle *)(uintptr_t)raw_handle;
}

JNIEXPORT jlong JNICALL
Java_design_selfware_substrate_bridge_SelfwareCoreJni_nativeInit(
    JNIEnv *env,
    jclass clazz,
    jstring vault_dir,
    jbyteArray device_key_32,
    jbyte privacy_mode
) {
    (void)clazz;
    if (vault_dir == NULL || device_key_32 == NULL) {
        return 0;
    }

    jsize key_len = (*env)->GetArrayLength(env, device_key_32);
    if (key_len != (jsize)SW_MOBILE_KEY_LEN) {
        return 0;
    }

    char *vault_utf8 = jstring_dup_utf8(env, vault_dir);
    if (vault_utf8 == NULL) {
        return 0;
    }

    jbyte key_buf[SW_MOBILE_KEY_LEN];
    (*env)->GetByteArrayRegion(env, device_key_32, 0, SW_MOBILE_KEY_LEN, key_buf);
    if ((*env)->ExceptionCheck(env)) {
        zeroize_and_free_cstr(vault_utf8);
        return 0;
    }

    SwMobileHandle *handle = sw_mobile_init(
        vault_utf8,
        (const uint8_t *)key_buf,
        (size_t)SW_MOBILE_KEY_LEN,
        (uint8_t)privacy_mode
    );

    /* Scrub transient stack copy of the 32-byte vault key. */
    volatile uint8_t *wipe = (volatile uint8_t *)key_buf;
    for (size_t i = 0; i < SW_MOBILE_KEY_LEN; ++i) {
        wipe[i] = 0;
    }
    zeroize_and_free_cstr(vault_utf8);

    return (jlong)(uintptr_t)handle;
}

JNIEXPORT jstring JNICALL
Java_design_selfware_substrate_bridge_SelfwareCoreJni_nativeProbeDeviceJson(
    JNIEnv *env,
    jclass clazz,
    jlong handle
) {
    (void)clazz;
    return take_rust_json_to_jstring(
        env,
        sw_mobile_probe_device_json(handle_from_jlong(handle))
    );
}

JNIEXPORT jstring JNICALL
Java_design_selfware_substrate_bridge_SelfwareCoreJni_nativeRouteVoiceIntent(
    JNIEnv *env,
    jclass clazz,
    jlong handle,
    jstring transcript_utf8
) {
    (void)clazz;
    if (transcript_utf8 == NULL) {
        return NULL;
    }
    char *transcript_c = jstring_dup_utf8(env, transcript_utf8);
    if (transcript_c == NULL) {
        return NULL;
    }
    char *raw = sw_mobile_route_voice_intent(handle_from_jlong(handle), transcript_c);
    zeroize_and_free_cstr(transcript_c);
    return take_rust_json_to_jstring(env, raw);
}

JNIEXPORT jstring JNICALL
Java_design_selfware_substrate_bridge_SelfwareCoreJni_nativeBuildOrEditMicroApp(
    JNIEnv *env,
    jclass clazz,
    jlong handle,
    jstring prompt_utf8,
    jstring target_app_id_utf8,
    jstring neural_bundle_json_utf8,
    jobject callback
) {
    (void)clazz;
    if (prompt_utf8 == NULL) {
        return NULL;
    }
    char *prompt_c = jstring_dup_utf8(env, prompt_utf8);
    if (prompt_c == NULL) {
        return NULL;
    }
    char *target_c = NULL;
    if (target_app_id_utf8 != NULL) {
        target_c = jstring_dup_utf8(env, target_app_id_utf8);
        if (target_c == NULL) {
            zeroize_and_free_cstr(prompt_c);
            return NULL;
        }
    }
    char *neural_c = NULL;
    if (neural_bundle_json_utf8 != NULL) {
        neural_c = jstring_dup_utf8(env, neural_bundle_json_utf8);
        if (neural_c == NULL) {
            zeroize_and_free_cstr(target_c);
            zeroize_and_free_cstr(prompt_c);
            return NULL;
        }
    }

    JniTokenContext token_ctx;
    SwMobileTokenCallback cb_fn = NULL;
    void *cb_user_data = NULL;
    init_token_context(env, callback, &token_ctx, &cb_fn, &cb_user_data);

    char *raw = sw_mobile_build_or_edit_micro_app(
        handle_from_jlong(handle),
        prompt_c,
        target_c,
        neural_c,
        cb_fn,
        cb_user_data
    );

    zeroize_and_free_cstr(neural_c);
    zeroize_and_free_cstr(target_c);
    zeroize_and_free_cstr(prompt_c);

    return take_rust_json_to_jstring(env, raw);
}

JNIEXPORT jstring JNICALL
Java_design_selfware_substrate_bridge_SelfwareCoreJni_nativeListMicroAppsJson(
    JNIEnv *env,
    jclass clazz,
    jlong handle
) {
    (void)clazz;
    return take_rust_json_to_jstring(
        env,
        sw_mobile_list_micro_apps_json(handle_from_jlong(handle))
    );
}

JNIEXPORT jstring JNICALL
Java_design_selfware_substrate_bridge_SelfwareCoreJni_nativeGetMicroAppJson(
    JNIEnv *env,
    jclass clazz,
    jlong handle,
    jstring app_id
) {
    (void)clazz;
    if (app_id == NULL) {
        return NULL;
    }
    char *app_id_c = jstring_dup_utf8(env, app_id);
    if (app_id_c == NULL) {
        return NULL;
    }
    char *raw = sw_mobile_get_micro_app_json(handle_from_jlong(handle), app_id_c);
    zeroize_and_free_cstr(app_id_c);
    return take_rust_json_to_jstring(env, raw);
}

JNIEXPORT jstring JNICALL
Java_design_selfware_substrate_bridge_SelfwareCoreJni_nativeRollbackMicroApp(
    JNIEnv *env,
    jclass clazz,
    jlong handle,
    jstring app_id,
    jlong target_version
) {
    (void)clazz;
    if (app_id == NULL || target_version < 0) {
        return NULL;
    }
    char *app_id_c = jstring_dup_utf8(env, app_id);
    if (app_id_c == NULL) {
        return NULL;
    }
    char *raw = sw_mobile_rollback_micro_app(
        handle_from_jlong(handle),
        app_id_c,
        (uint64_t)target_version
    );
    zeroize_and_free_cstr(app_id_c);
    return take_rust_json_to_jstring(env, raw);
}

JNIEXPORT jstring JNICALL
Java_design_selfware_substrate_bridge_SelfwareCoreJni_nativePrivacyLedgerJson(
    JNIEnv *env,
    jclass clazz,
    jlong handle
) {
    (void)clazz;
    return take_rust_json_to_jstring(
        env,
        sw_mobile_privacy_ledger_json(handle_from_jlong(handle))
    );
}

JNIEXPORT jint JNICALL
Java_design_selfware_substrate_bridge_SelfwareCoreJni_nativeOnLifecycleEvent(
    JNIEnv *env,
    jclass clazz,
    jlong handle,
    jint event_code
) {
    (void)env;
    (void)clazz;
    if (event_code < 0) {
        return -1;
    }
    return (jint)sw_mobile_on_lifecycle_event(handle_from_jlong(handle), (uint32_t)event_code);
}

JNIEXPORT jstring JNICALL
Java_design_selfware_substrate_bridge_SelfwareCoreJni_nativeLoadModels(
    JNIEnv *env,
    jclass clazz,
    jlong handle,
    jstring models_dir_utf8
) {
    (void)clazz;
    if (models_dir_utf8 == NULL) {
        return NULL;
    }
    char *models_dir_c = jstring_dup_utf8(env, models_dir_utf8);
    if (models_dir_c == NULL) {
        return NULL;
    }
    char *raw = sw_mobile_load_models(handle_from_jlong(handle), models_dir_c);
    zeroize_and_free_cstr(models_dir_c);
    return take_rust_json_to_jstring(env, raw);
}

JNIEXPORT jstring JNICALL
Java_design_selfware_substrate_bridge_SelfwareCoreJni_nativeVoiceCommand(
    JNIEnv *env,
    jclass clazz,
    jlong handle,
    jstring transcript_utf8,
    jstring active_app_id_utf8,
    jobject callback
) {
    (void)clazz;
    if (transcript_utf8 == NULL) {
        return NULL;
    }
    char *transcript_c = jstring_dup_utf8(env, transcript_utf8);
    if (transcript_c == NULL) {
        return NULL;
    }
    char *active_app_id_c = NULL;
    if (active_app_id_utf8 != NULL) {
        active_app_id_c = jstring_dup_utf8(env, active_app_id_utf8);
        if (active_app_id_c == NULL) {
            zeroize_and_free_cstr(transcript_c);
            return NULL;
        }
    }

    JniTokenContext token_ctx;
    SwMobileTokenCallback cb_fn = NULL;
    void *cb_user_data = NULL;
    init_token_context(env, callback, &token_ctx, &cb_fn, &cb_user_data);

    char *raw = sw_mobile_voice_command(
        handle_from_jlong(handle),
        transcript_c,
        active_app_id_c,
        cb_fn,
        cb_user_data
    );

    zeroize_and_free_cstr(active_app_id_c);
    zeroize_and_free_cstr(transcript_c);
    return take_rust_json_to_jstring(env, raw);
}

JNIEXPORT jstring JNICALL
Java_design_selfware_substrate_bridge_SelfwareCoreJni_nativeDispatchAction(
    JNIEnv *env,
    jclass clazz,
    jlong handle,
    jstring app_id_utf8,
    jstring action_payload_json_utf8
) {
    (void)clazz;
    if (app_id_utf8 == NULL || action_payload_json_utf8 == NULL) {
        return NULL;
    }
    char *app_id_c = jstring_dup_utf8(env, app_id_utf8);
    if (app_id_c == NULL) {
        return NULL;
    }
    char *payload_c = jstring_dup_utf8(env, action_payload_json_utf8);
    if (payload_c == NULL) {
        zeroize_and_free_cstr(app_id_c);
        return NULL;
    }

    char *raw = sw_mobile_dispatch_action(
        handle_from_jlong(handle),
        app_id_c,
        payload_c
    );

    zeroize_and_free_cstr(payload_c);
    zeroize_and_free_cstr(app_id_c);
    return take_rust_json_to_jstring(env, raw);
}

JNIEXPORT jstring JNICALL
Java_design_selfware_substrate_bridge_SelfwareCoreJni_nativeJepaSuggestNextSteps(
    JNIEnv *env,
    jclass clazz,
    jlong handle,
    jstring transcript_utf8,
    jstring active_app_id_utf8,
    jint top_k
) {
    (void)clazz;
    char *transcript_c = NULL;
    if (transcript_utf8 != NULL) {
        transcript_c = jstring_dup_utf8(env, transcript_utf8);
        if (transcript_c == NULL) {
            return NULL;
        }
    }
    char *active_c = NULL;
    if (active_app_id_utf8 != NULL) {
        active_c = jstring_dup_utf8(env, active_app_id_utf8);
        if (active_c == NULL) {
            zeroize_and_free_cstr(transcript_c);
            return NULL;
        }
    }
    uint32_t k = top_k > 0 ? (uint32_t)top_k : 0u;
    char *raw = sw_mobile_jepa_suggest_next_steps(
        handle_from_jlong(handle),
        transcript_c,
        active_c,
        k
    );
    zeroize_and_free_cstr(active_c);
    zeroize_and_free_cstr(transcript_c);
    return take_rust_json_to_jstring(env, raw);
}

JNIEXPORT jstring JNICALL
Java_design_selfware_substrate_bridge_SelfwareCoreJni_nativePeripheralsUpdateInventory(
    JNIEnv *env,
    jclass clazz,
    jlong handle,
    jstring inventory_json_utf8
) {
    (void)clazz;
    if (inventory_json_utf8 == NULL) {
        return NULL;
    }
    char *inv_c = jstring_dup_utf8(env, inventory_json_utf8);
    if (inv_c == NULL) {
        return NULL;
    }
    char *raw = sw_mobile_peripherals_update_inventory(handle_from_jlong(handle), inv_c);
    zeroize_and_free_cstr(inv_c);
    return take_rust_json_to_jstring(env, raw);
}

JNIEXPORT jstring JNICALL
Java_design_selfware_substrate_bridge_SelfwareCoreJni_nativePeripheralsAuthorize(
    JNIEnv *env,
    jclass clazz,
    jlong handle,
    jstring grant_json_utf8
) {
    (void)clazz;
    if (grant_json_utf8 == NULL) {
        return NULL;
    }
    char *grant_c = jstring_dup_utf8(env, grant_json_utf8);
    if (grant_c == NULL) {
        return NULL;
    }
    char *raw = sw_mobile_peripherals_authorize(handle_from_jlong(handle), grant_c);
    zeroize_and_free_cstr(grant_c);
    return take_rust_json_to_jstring(env, raw);
}

JNIEXPORT jstring JNICALL
Java_design_selfware_substrate_bridge_SelfwareCoreJni_nativePeripheralsAuthorizeCommand(
    JNIEnv *env,
    jclass clazz,
    jlong handle,
    jstring app_id_utf8,
    jstring command_json_utf8,
    jlong now_ms,
    jboolean is_foreground,
    jint usb_vid_i32
) {
    (void)clazz;
    if (app_id_utf8 == NULL || command_json_utf8 == NULL || now_ms < 0) {
        return NULL;
    }
    char *app_c = jstring_dup_utf8(env, app_id_utf8);
    if (app_c == NULL) {
        return NULL;
    }
    char *cmd_c = jstring_dup_utf8(env, command_json_utf8);
    if (cmd_c == NULL) {
        zeroize_and_free_cstr(app_c);
        return NULL;
    }
    char *raw = sw_mobile_peripherals_authorize_command(
        handle_from_jlong(handle),
        app_c,
        cmd_c,
        (uint64_t)now_ms,
        is_foreground == JNI_TRUE ? (uint8_t)1 : (uint8_t)0,
        (int32_t)usb_vid_i32
    );
    zeroize_and_free_cstr(cmd_c);
    zeroize_and_free_cstr(app_c);
    return take_rust_json_to_jstring(env, raw);
}

JNIEXPORT jstring JNICALL
Java_design_selfware_substrate_bridge_SelfwareCoreJni_nativePeripheralsRevoke(
    JNIEnv *env,
    jclass clazz,
    jlong handle,
    jstring app_id_utf8
) {
    (void)clazz;
    char *app_c = NULL;
    if (app_id_utf8 != NULL) {
        app_c = jstring_dup_utf8(env, app_id_utf8);
        if (app_c == NULL) {
            return NULL;
        }
    }
    char *raw = sw_mobile_peripherals_revoke(handle_from_jlong(handle), app_c);
    zeroize_and_free_cstr(app_c);
    return take_rust_json_to_jstring(env, raw);
}

JNIEXPORT jstring JNICALL
Java_design_selfware_substrate_bridge_SelfwareCoreJni_nativePeripheralsAuditJson(
    JNIEnv *env,
    jclass clazz,
    jlong handle
) {
    (void)clazz;
    return take_rust_json_to_jstring(
        env,
        sw_mobile_peripherals_audit_json(handle_from_jlong(handle))
    );
}

JNIEXPORT jstring JNICALL
Java_design_selfware_substrate_bridge_SelfwareCoreJni_nativePeripheralsRecommendJson(
    JNIEnv *env,
    jclass clazz,
    jstring prompt_utf8
) {
    (void)clazz;
    if (prompt_utf8 == NULL) {
        return NULL;
    }
    char *prompt_c = jstring_dup_utf8(env, prompt_utf8);
    if (prompt_c == NULL) {
        return NULL;
    }
    char *raw = sw_mobile_peripherals_recommend_json(prompt_c);
    zeroize_and_free_cstr(prompt_c);
    return take_rust_json_to_jstring(env, raw);
}

JNIEXPORT jstring JNICALL
Java_design_selfware_substrate_bridge_SelfwareCoreJni_nativePeripheralsDecodeBleJson(
    JNIEnv *env,
    jclass clazz,
    jstring char_uuid_utf8,
    jstring payload_hex_utf8
) {
    (void)clazz;
    if (char_uuid_utf8 == NULL || payload_hex_utf8 == NULL) {
        return NULL;
    }
    char *uuid_c = jstring_dup_utf8(env, char_uuid_utf8);
    if (uuid_c == NULL) {
        return NULL;
    }
    char *hex_c = jstring_dup_utf8(env, payload_hex_utf8);
    if (hex_c == NULL) {
        zeroize_and_free_cstr(uuid_c);
        return NULL;
    }
    char *raw = sw_mobile_peripherals_decode_ble_json(uuid_c, hex_c);
    zeroize_and_free_cstr(hex_c);
    zeroize_and_free_cstr(uuid_c);
    return take_rust_json_to_jstring(env, raw);
}

JNIEXPORT jstring JNICALL
Java_design_selfware_substrate_bridge_SelfwareCoreJni_nativePeripheralsDecodeNdefJson(
    JNIEnv *env,
    jclass clazz,
    jstring payload_hex_utf8
) {
    (void)clazz;
    if (payload_hex_utf8 == NULL) {
        return NULL;
    }
    char *hex_c = jstring_dup_utf8(env, payload_hex_utf8);
    if (hex_c == NULL) {
        return NULL;
    }
    char *raw = sw_mobile_peripherals_decode_ndef_json(hex_c);
    zeroize_and_free_cstr(hex_c);
    return take_rust_json_to_jstring(env, raw);
}

JNIEXPORT jstring JNICALL
Java_design_selfware_substrate_bridge_SelfwareCoreJni_nativePeripheralsBenchmarkJson(
    JNIEnv *env,
    jclass clazz,
    jint iterations
) {
    (void)clazz;
    uint32_t iters = iterations > 0 ? (uint32_t)iterations : 0u;
    return take_rust_json_to_jstring(env, sw_mobile_peripherals_benchmark_json(iters));
}

JNIEXPORT jstring JNICALL
Java_design_selfware_substrate_bridge_SelfwareCoreJni_nativeListPersonasJson(
    JNIEnv *env,
    jclass clazz
) {
    (void)clazz;
    return take_rust_json_to_jstring(env, sw_mobile_list_personas_json());
}

JNIEXPORT jstring JNICALL
Java_design_selfware_substrate_bridge_SelfwareCoreJni_nativeSetPersona(
    JNIEnv *env,
    jclass clazz,
    jlong handle,
    jstring persona_id_utf8
) {
    (void)clazz;
    if (persona_id_utf8 == NULL) {
        return NULL;
    }
    char *persona_c = jstring_dup_utf8(env, persona_id_utf8);
    if (persona_c == NULL) {
        return NULL;
    }
    char *raw = sw_mobile_set_persona(handle_from_jlong(handle), persona_c);
    zeroize_and_free_cstr(persona_c);
    return take_rust_json_to_jstring(env, raw);
}

JNIEXPORT jstring JNICALL
Java_design_selfware_substrate_bridge_SelfwareCoreJni_nativeRenderPersonaCopyJson(
    JNIEnv *env,
    jclass clazz,
    jlong handle,
    jstring context_json_utf8
) {
    (void)clazz;
    if (context_json_utf8 == NULL) {
        return NULL;
    }
    char *context_c = jstring_dup_utf8(env, context_json_utf8);
    if (context_c == NULL) {
        return NULL;
    }
    char *raw = sw_mobile_render_persona_copy_json(handle_from_jlong(handle), context_c);
    zeroize_and_free_cstr(context_c);
    return take_rust_json_to_jstring(env, raw);
}

JNIEXPORT jstring JNICALL
Java_design_selfware_substrate_bridge_SelfwareCoreJni_nativeRecordEnergySnapshot(
    JNIEnv *env,
    jclass clazz,
    jlong handle,
    jstring snapshot_json_utf8
) {
    (void)clazz;
    if (snapshot_json_utf8 == NULL) {
        return NULL;
    }
    char *snapshot_c = jstring_dup_utf8(env, snapshot_json_utf8);
    if (snapshot_c == NULL) {
        return NULL;
    }
    char *raw = sw_mobile_record_energy_snapshot(handle_from_jlong(handle), snapshot_c);
    zeroize_and_free_cstr(snapshot_c);
    return take_rust_json_to_jstring(env, raw);
}

JNIEXPORT jstring JNICALL
Java_design_selfware_substrate_bridge_SelfwareCoreJni_nativeBenchmarkModelJson(
    JNIEnv *env,
    jclass clazz,
    jlong handle,
    jstring request_json_utf8
) {
    (void)clazz;
    if (request_json_utf8 == NULL) {
        return NULL;
    }
    char *request_c = jstring_dup_utf8(env, request_json_utf8);
    if (request_c == NULL) {
        return NULL;
    }
    char *raw = sw_mobile_benchmark_model_json(handle_from_jlong(handle), request_c);
    zeroize_and_free_cstr(request_c);
    return take_rust_json_to_jstring(env, raw);
}

JNIEXPORT jstring JNICALL
Java_design_selfware_substrate_bridge_SelfwareCoreJni_nativeHealthCapabilityJson(
    JNIEnv *env,
    jclass clazz,
    jlong handle
) {
    (void)clazz;
    return take_rust_json_to_jstring(
        env,
        sw_mobile_health_capability_json(handle_from_jlong(handle))
    );
}

JNIEXPORT jstring JNICALL
Java_design_selfware_substrate_bridge_SelfwareCoreJni_nativeHealthInteractJson(
    JNIEnv *env,
    jclass clazz,
    jlong handle,
    jstring request_json_utf8
) {
    (void)clazz;
    char *request_c = NULL;
    if (request_json_utf8 != NULL) {
        request_c = jstring_dup_utf8(env, request_json_utf8);
        if (request_c == NULL) {
            return NULL;
        }
    }
    char *raw = sw_mobile_health_interact_json(handle_from_jlong(handle), request_c);
    zeroize_and_free_cstr(request_c);
    return take_rust_json_to_jstring(env, raw);
}

JNIEXPORT jstring JNICALL
Java_design_selfware_substrate_bridge_SelfwareCoreJni_nativeHealthBurnEphemeralJson(
    JNIEnv *env,
    jclass clazz,
    jlong handle
) {
    (void)clazz;
    return take_rust_json_to_jstring(
        env,
        sw_mobile_health_burn_ephemeral_json(handle_from_jlong(handle))
    );
}

JNIEXPORT jstring JNICALL
Java_design_selfware_substrate_bridge_SelfwareCoreJni_nativeHealthListRecordsJson(
    JNIEnv *env,
    jclass clazz,
    jlong handle
) {
    (void)clazz;
    return take_rust_json_to_jstring(
        env,
        sw_mobile_health_list_records_json(handle_from_jlong(handle))
    );
}

JNIEXPORT jstring JNICALL
Java_design_selfware_substrate_bridge_SelfwareCoreJni_nativeHealthDeleteRecordJson(
    JNIEnv *env,
    jclass clazz,
    jlong handle,
    jstring record_id_utf8
) {
    (void)clazz;
    char *record_id_c = NULL;
    if (record_id_utf8 != NULL) {
        record_id_c = jstring_dup_utf8(env, record_id_utf8);
        if (record_id_c == NULL) {
            return NULL;
        }
    }
    char *raw = sw_mobile_health_delete_record_json(handle_from_jlong(handle), record_id_c);
    zeroize_and_free_cstr(record_id_c);
    return take_rust_json_to_jstring(env, raw);
}

JNIEXPORT jstring JNICALL
Java_design_selfware_substrate_bridge_SelfwareCoreJni_nativeHealthRegenerateOverviewJson(
    JNIEnv *env,
    jclass clazz,
    jlong handle
) {
    (void)clazz;
    return take_rust_json_to_jstring(
        env,
        sw_mobile_health_regenerate_overview_json(handle_from_jlong(handle))
    );
}

JNIEXPORT jstring JNICALL
Java_design_selfware_substrate_bridge_SelfwareCoreJni_nativeHealthWipeAllJson(
    JNIEnv *env,
    jclass clazz,
    jlong handle
) {
    (void)clazz;
    return take_rust_json_to_jstring(
        env,
        sw_mobile_health_wipe_all_json(handle_from_jlong(handle))
    );
}

JNIEXPORT jstring JNICALL
Java_design_selfware_substrate_bridge_SelfwareCoreJni_nativeHealthExportSnapshotJson(
    JNIEnv *env,
    jclass clazz,
    jlong handle,
    jstring recovery_key_hex_utf8
) {
    (void)clazz;
    char *key_c = NULL;
    if (recovery_key_hex_utf8 != NULL) {
        key_c = jstring_dup_utf8(env, recovery_key_hex_utf8);
        if (key_c == NULL) {
            return NULL;
        }
    }
    char *raw = sw_mobile_health_export_snapshot_json(handle_from_jlong(handle), key_c);
    zeroize_and_free_cstr(key_c);
    return take_rust_json_to_jstring(env, raw);
}

JNIEXPORT jstring JNICALL
Java_design_selfware_substrate_bridge_SelfwareCoreJni_nativeHealthRestoreSnapshotJson(
    JNIEnv *env,
    jclass clazz,
    jlong handle,
    jstring snapshot_json_utf8,
    jstring recovery_key_hex_utf8
) {
    (void)clazz;
    char *snap_c = NULL;
    char *key_c = NULL;
    if (snapshot_json_utf8 != NULL) {
        snap_c = jstring_dup_utf8(env, snapshot_json_utf8);
        if (snap_c == NULL) {
            return NULL;
        }
    }
    if (recovery_key_hex_utf8 != NULL) {
        key_c = jstring_dup_utf8(env, recovery_key_hex_utf8);
        if (key_c == NULL) {
            zeroize_and_free_cstr(snap_c);
            return NULL;
        }
    }
    char *raw = sw_mobile_health_restore_snapshot_json(handle_from_jlong(handle), snap_c, key_c);
    zeroize_and_free_cstr(key_c);
    zeroize_and_free_cstr(snap_c);
    return take_rust_json_to_jstring(env, raw);
}

JNIEXPORT jstring JNICALL
Java_design_selfware_substrate_bridge_SelfwareCoreJni_nativeSetInterfaceEnabled(
    JNIEnv *env,
    jclass clazz,
    jlong handle,
    jstring app_id_utf8,
    jstring interface_id_utf8,
    jboolean enabled
) {
    (void)clazz;
    if (interface_id_utf8 == NULL) {
        return NULL;
    }
    char *app_c = NULL;
    if (app_id_utf8 != NULL) {
        app_c = jstring_dup_utf8(env, app_id_utf8);
        if (app_c == NULL) {
            return NULL;
        }
    }
    char *iface_c = jstring_dup_utf8(env, interface_id_utf8);
    if (iface_c == NULL) {
        zeroize_and_free_cstr(app_c);
        return NULL;
    }
    char *raw = sw_mobile_set_interface_enabled(
        handle_from_jlong(handle),
        app_c,
        iface_c,
        enabled == JNI_TRUE
    );
    zeroize_and_free_cstr(iface_c);
    zeroize_and_free_cstr(app_c);
    return take_rust_json_to_jstring(env, raw);
}

JNIEXPORT jstring JNICALL
Java_design_selfware_substrate_bridge_SelfwareCoreJni_nativeGetInterfaceTogglesJson(
    JNIEnv *env,
    jclass clazz,
    jlong handle,
    jstring app_id_utf8
) {
    (void)clazz;
    char *app_c = NULL;
    if (app_id_utf8 != NULL) {
        app_c = jstring_dup_utf8(env, app_id_utf8);
        if (app_c == NULL) {
            return NULL;
        }
    }
    char *raw = sw_mobile_get_interface_toggles_json(handle_from_jlong(handle), app_c);
    zeroize_and_free_cstr(app_c);
    return take_rust_json_to_jstring(env, raw);
}

JNIEXPORT jstring JNICALL
Java_design_selfware_substrate_bridge_SelfwareCoreJni_nativeBuildDevicePromptJson(
    JNIEnv *env,
    jclass clazz,
    jlong handle,
    jstring capability_map_json_utf8,
    jstring app_id_utf8
) {
    (void)clazz;
    char *map_c = NULL;
    if (capability_map_json_utf8 != NULL) {
        map_c = jstring_dup_utf8(env, capability_map_json_utf8);
        if (map_c == NULL) {
            return NULL;
        }
    }
    char *app_c = NULL;
    if (app_id_utf8 != NULL) {
        app_c = jstring_dup_utf8(env, app_id_utf8);
        if (app_c == NULL) {
            zeroize_and_free_cstr(map_c);
            return NULL;
        }
    }
    char *raw = sw_mobile_build_device_prompt_json(handle_from_jlong(handle), map_c, app_c);
    zeroize_and_free_cstr(app_c);
    zeroize_and_free_cstr(map_c);
    return take_rust_json_to_jstring(env, raw);
}

JNIEXPORT jstring JNICALL
Java_design_selfware_substrate_bridge_SelfwareCoreJni_nativeWorkspaceCreate(
    JNIEnv *env,
    jclass clazz,
    jlong handle,
    jstring workspace_id_utf8,
    jstring description_utf8
) {
    (void)clazz;
    if (workspace_id_utf8 == NULL) {
        return NULL;
    }
    char *ws_c = jstring_dup_utf8(env, workspace_id_utf8);
    if (ws_c == NULL) {
        return NULL;
    }
    char *desc_c = NULL;
    if (description_utf8 != NULL) {
        desc_c = jstring_dup_utf8(env, description_utf8);
        if (desc_c == NULL) {
            zeroize_and_free_cstr(ws_c);
            return NULL;
        }
    }
    char *raw = sw_mobile_workspace_create(handle_from_jlong(handle), ws_c, desc_c);
    zeroize_and_free_cstr(desc_c);
    zeroize_and_free_cstr(ws_c);
    return take_rust_json_to_jstring(env, raw);
}

JNIEXPORT jstring JNICALL
Java_design_selfware_substrate_bridge_SelfwareCoreJni_nativeWorkspaceListJson(
    JNIEnv *env,
    jclass clazz,
    jlong handle
) {
    (void)clazz;
    return take_rust_json_to_jstring(
        env,
        sw_mobile_workspace_list_json(handle_from_jlong(handle))
    );
}

JNIEXPORT jstring JNICALL
Java_design_selfware_substrate_bridge_SelfwareCoreJni_nativeWorkspaceSwitch(
    JNIEnv *env,
    jclass clazz,
    jlong handle,
    jstring workspace_id_utf8
) {
    (void)clazz;
    if (workspace_id_utf8 == NULL) {
        return NULL;
    }
    char *ws_c = jstring_dup_utf8(env, workspace_id_utf8);
    if (ws_c == NULL) {
        return NULL;
    }
    char *raw = sw_mobile_workspace_switch(handle_from_jlong(handle), ws_c);
    zeroize_and_free_cstr(ws_c);
    return take_rust_json_to_jstring(env, raw);
}

JNIEXPORT jstring JNICALL
Java_design_selfware_substrate_bridge_SelfwareCoreJni_nativeWorkspaceWriteFile(
    JNIEnv *env,
    jclass clazz,
    jlong handle,
    jstring workspace_id_utf8,
    jstring rel_path_utf8,
    jstring content_utf8
) {
    (void)clazz;
    if (workspace_id_utf8 == NULL || rel_path_utf8 == NULL || content_utf8 == NULL) {
        return NULL;
    }
    char *ws_c = jstring_dup_utf8(env, workspace_id_utf8);
    if (ws_c == NULL) {
        return NULL;
    }
    char *path_c = jstring_dup_utf8(env, rel_path_utf8);
    if (path_c == NULL) {
        zeroize_and_free_cstr(ws_c);
        return NULL;
    }
    char *content_c = jstring_dup_utf8(env, content_utf8);
    if (content_c == NULL) {
        zeroize_and_free_cstr(path_c);
        zeroize_and_free_cstr(ws_c);
        return NULL;
    }
    char *raw = sw_mobile_workspace_write_file(handle_from_jlong(handle), ws_c, path_c, content_c);
    zeroize_and_free_cstr(content_c);
    zeroize_and_free_cstr(path_c);
    zeroize_and_free_cstr(ws_c);
    return take_rust_json_to_jstring(env, raw);
}

JNIEXPORT jstring JNICALL
Java_design_selfware_substrate_bridge_SelfwareCoreJni_nativeWorkspaceReadFile(
    JNIEnv *env,
    jclass clazz,
    jlong handle,
    jstring workspace_id_utf8,
    jstring rel_path_utf8
) {
    (void)clazz;
    if (workspace_id_utf8 == NULL || rel_path_utf8 == NULL) {
        return NULL;
    }
    char *ws_c = jstring_dup_utf8(env, workspace_id_utf8);
    if (ws_c == NULL) {
        return NULL;
    }
    char *path_c = jstring_dup_utf8(env, rel_path_utf8);
    if (path_c == NULL) {
        zeroize_and_free_cstr(ws_c);
        return NULL;
    }
    char *raw = sw_mobile_workspace_read_file(handle_from_jlong(handle), ws_c, path_c);
    zeroize_and_free_cstr(path_c);
    zeroize_and_free_cstr(ws_c);
    return take_rust_json_to_jstring(env, raw);
}

JNIEXPORT jstring JNICALL
Java_design_selfware_substrate_bridge_SelfwareCoreJni_nativeWorkspaceListFilesJson(
    JNIEnv *env,
    jclass clazz,
    jlong handle,
    jstring workspace_id_utf8
) {
    (void)clazz;
    if (workspace_id_utf8 == NULL) {
        return NULL;
    }
    char *ws_c = jstring_dup_utf8(env, workspace_id_utf8);
    if (ws_c == NULL) {
        return NULL;
    }
    char *raw = sw_mobile_workspace_list_files_json(handle_from_jlong(handle), ws_c);
    zeroize_and_free_cstr(ws_c);
    return take_rust_json_to_jstring(env, raw);
}

JNIEXPORT jstring JNICALL
Java_design_selfware_substrate_bridge_SelfwareCoreJni_nativeWorkspaceCommit(
    JNIEnv *env,
    jclass clazz,
    jlong handle,
    jstring workspace_id_utf8,
    jstring message_utf8
) {
    (void)clazz;
    if (workspace_id_utf8 == NULL || message_utf8 == NULL) {
        return NULL;
    }
    char *ws_c = jstring_dup_utf8(env, workspace_id_utf8);
    if (ws_c == NULL) {
        return NULL;
    }
    char *msg_c = jstring_dup_utf8(env, message_utf8);
    if (msg_c == NULL) {
        zeroize_and_free_cstr(ws_c);
        return NULL;
    }
    char *raw = sw_mobile_workspace_commit(handle_from_jlong(handle), ws_c, msg_c);
    zeroize_and_free_cstr(msg_c);
    zeroize_and_free_cstr(ws_c);
    return take_rust_json_to_jstring(env, raw);
}

JNIEXPORT jstring JNICALL
Java_design_selfware_substrate_bridge_SelfwareCoreJni_nativeWorkspaceBranchCreate(
    JNIEnv *env,
    jclass clazz,
    jlong handle,
    jstring workspace_id_utf8,
    jstring branch_name_utf8
) {
    (void)clazz;
    if (workspace_id_utf8 == NULL || branch_name_utf8 == NULL) {
        return NULL;
    }
    char *ws_c = jstring_dup_utf8(env, workspace_id_utf8);
    if (ws_c == NULL) {
        return NULL;
    }
    char *branch_c = jstring_dup_utf8(env, branch_name_utf8);
    if (branch_c == NULL) {
        zeroize_and_free_cstr(ws_c);
        return NULL;
    }
    char *raw = sw_mobile_workspace_branch_create(handle_from_jlong(handle), ws_c, branch_c);
    zeroize_and_free_cstr(branch_c);
    zeroize_and_free_cstr(ws_c);
    return take_rust_json_to_jstring(env, raw);
}

JNIEXPORT jstring JNICALL
Java_design_selfware_substrate_bridge_SelfwareCoreJni_nativeWorkspaceBranchSwitch(
    JNIEnv *env,
    jclass clazz,
    jlong handle,
    jstring workspace_id_utf8,
    jstring branch_name_utf8
) {
    (void)clazz;
    if (workspace_id_utf8 == NULL || branch_name_utf8 == NULL) {
        return NULL;
    }
    char *ws_c = jstring_dup_utf8(env, workspace_id_utf8);
    if (ws_c == NULL) {
        return NULL;
    }
    char *branch_c = jstring_dup_utf8(env, branch_name_utf8);
    if (branch_c == NULL) {
        zeroize_and_free_cstr(ws_c);
        return NULL;
    }
    char *raw = sw_mobile_workspace_branch_switch(handle_from_jlong(handle), ws_c, branch_c);
    zeroize_and_free_cstr(branch_c);
    zeroize_and_free_cstr(ws_c);
    return take_rust_json_to_jstring(env, raw);
}

JNIEXPORT jstring JNICALL
Java_design_selfware_substrate_bridge_SelfwareCoreJni_nativeWorkspaceRollback(
    JNIEnv *env,
    jclass clazz,
    jlong handle,
    jstring workspace_id_utf8,
    jstring target_ref_utf8
) {
    (void)clazz;
    if (workspace_id_utf8 == NULL || target_ref_utf8 == NULL) {
        return NULL;
    }
    char *ws_c = jstring_dup_utf8(env, workspace_id_utf8);
    if (ws_c == NULL) {
        return NULL;
    }
    char *ref_c = jstring_dup_utf8(env, target_ref_utf8);
    if (ref_c == NULL) {
        zeroize_and_free_cstr(ws_c);
        return NULL;
    }
    char *raw = sw_mobile_workspace_rollback(handle_from_jlong(handle), ws_c, ref_c);
    zeroize_and_free_cstr(ref_c);
    zeroize_and_free_cstr(ws_c);
    return take_rust_json_to_jstring(env, raw);
}

JNIEXPORT jstring JNICALL
Java_design_selfware_substrate_bridge_SelfwareCoreJni_nativeWorkspaceLogJson(
    JNIEnv *env,
    jclass clazz,
    jlong handle,
    jstring workspace_id_utf8
) {
    (void)clazz;
    if (workspace_id_utf8 == NULL) {
        return NULL;
    }
    char *ws_c = jstring_dup_utf8(env, workspace_id_utf8);
    if (ws_c == NULL) {
        return NULL;
    }
    char *raw = sw_mobile_workspace_log_json(handle_from_jlong(handle), ws_c);
    zeroize_and_free_cstr(ws_c);
    return take_rust_json_to_jstring(env, raw);
}

JNIEXPORT jstring JNICALL
Java_design_selfware_substrate_bridge_SelfwareCoreJni_nativeEvaluateModelCompatibilityJson(
    JNIEnv *env,
    jclass clazz,
    jlong handle,
    jstring probe_override_json_utf8,
    jstring models_dir_utf8,
    jint context_len
) {
    (void)clazz;
    char *override_c = NULL;
    if (probe_override_json_utf8 != NULL) {
        override_c = jstring_dup_utf8(env, probe_override_json_utf8);
        if (override_c == NULL) {
            return NULL;
        }
    }
    char *models_c = NULL;
    if (models_dir_utf8 != NULL) {
        models_c = jstring_dup_utf8(env, models_dir_utf8);
        if (models_c == NULL) {
            zeroize_and_free_cstr(override_c);
            return NULL;
        }
    }
    uint32_t ctx = context_len > 0 ? (uint32_t)context_len : 0u;
    char *raw = sw_mobile_evaluate_model_compatibility_json(
        handle_from_jlong(handle),
        override_c,
        models_c,
        ctx
    );
    zeroize_and_free_cstr(models_c);
    zeroize_and_free_cstr(override_c);
    return take_rust_json_to_jstring(env, raw);
}

JNIEXPORT jstring JNICALL
Java_design_selfware_substrate_bridge_SelfwareCoreJni_nativeListMedicalTemplatesJson(
    JNIEnv *env,
    jclass clazz,
    jlong handle
) {
    (void)clazz;
    return take_rust_json_to_jstring(
        env,
        sw_mobile_list_medical_templates_json(handle_from_jlong(handle))
    );
}

JNIEXPORT jstring JNICALL
Java_design_selfware_substrate_bridge_SelfwareCoreJni_nativeClinicalMathJson(
    JNIEnv *env,
    jclass clazz,
    jlong handle,
    jstring request_json_utf8
) {
    (void)clazz;
    if (request_json_utf8 == NULL) {
        return NULL;
    }
    char *req_c = jstring_dup_utf8(env, request_json_utf8);
    if (req_c == NULL) {
        return NULL;
    }
    char *raw = sw_mobile_clinical_math_json(handle_from_jlong(handle), req_c);
    zeroize_and_free_cstr(req_c);
    return take_rust_json_to_jstring(env, raw);
}

JNIEXPORT jstring JNICALL
Java_design_selfware_substrate_bridge_SelfwareCoreJni_nativeSelectClinicalModelTierJson(
    JNIEnv *env,
    jclass clazz,
    jlong handle,
    jstring probe_json_utf8
) {
    (void)clazz;
    char *probe_c = NULL;
    if (probe_json_utf8 != NULL) {
        probe_c = jstring_dup_utf8(env, probe_json_utf8);
        if (probe_c == NULL) {
            return NULL;
        }
    }
    char *raw = sw_mobile_select_clinical_model_tier_json(handle_from_jlong(handle), probe_c);
    zeroize_and_free_cstr(probe_c);
    return take_rust_json_to_jstring(env, raw);
}

JNIEXPORT jstring JNICALL
Java_design_selfware_substrate_bridge_SelfwareCoreJni_nativeDetectClarificationJson(
    JNIEnv *env,
    jclass clazz,
    jstring instruction_utf8,
    jstring app_id_utf8,
    jstring locale_currency_utf8
) {
    (void)clazz;
    char *inst_c = jstring_dup_utf8(env, instruction_utf8);
    char *app_c = jstring_dup_utf8(env, app_id_utf8);
    if (inst_c == NULL || app_c == NULL) {
        zeroize_and_free_cstr(inst_c);
        zeroize_and_free_cstr(app_c);
        return NULL;
    }
    char *locale_c = NULL;
    if (locale_currency_utf8 != NULL) {
        locale_c = jstring_dup_utf8(env, locale_currency_utf8);
    }
    char *raw = sw_mobile_detect_clarification_json(inst_c, app_c, locale_c);
    zeroize_and_free_cstr(inst_c);
    zeroize_and_free_cstr(app_c);
    zeroize_and_free_cstr(locale_c);
    return take_rust_json_to_jstring(env, raw);
}

JNIEXPORT jstring JNICALL
Java_design_selfware_substrate_bridge_SelfwareCoreJni_nativeApplyClarificationJson(
    JNIEnv *env,
    jclass clazz,
    jlong handle,
    jstring app_id_utf8,
    jstring domain_utf8,
    jstring choice_id_utf8
) {
    (void)clazz;
    char *app_c = jstring_dup_utf8(env, app_id_utf8);
    char *domain_c = jstring_dup_utf8(env, domain_utf8);
    char *choice_c = jstring_dup_utf8(env, choice_id_utf8);
    if (app_c == NULL || domain_c == NULL || choice_c == NULL) {
        zeroize_and_free_cstr(app_c);
        zeroize_and_free_cstr(domain_c);
        zeroize_and_free_cstr(choice_c);
        return NULL;
    }
    char *raw = sw_mobile_apply_clarification_json(handle_from_jlong(handle), app_c, domain_c, choice_c);
    zeroize_and_free_cstr(app_c);
    zeroize_and_free_cstr(domain_c);
    zeroize_and_free_cstr(choice_c);
    return take_rust_json_to_jstring(env, raw);
}

JNIEXPORT jstring JNICALL
Java_design_selfware_substrate_bridge_SelfwareCoreJni_nativeComputeAmbientCurveJson(
    JNIEnv *env,
    jclass clazz,
    jstring values_json_utf8,
    jstring subject_utf8,
    jstring window_label_utf8
) {
    (void)clazz;
    char *vals_c = jstring_dup_utf8(env, values_json_utf8);
    if (vals_c == NULL) {
        return NULL;
    }
    char *subj_c = NULL;
    if (subject_utf8 != NULL) {
        subj_c = jstring_dup_utf8(env, subject_utf8);
    }
    char *win_c = NULL;
    if (window_label_utf8 != NULL) {
        win_c = jstring_dup_utf8(env, window_label_utf8);
    }
    char *raw = sw_mobile_compute_ambient_curve_json(vals_c, subj_c, win_c);
    zeroize_and_free_cstr(vals_c);
    zeroize_and_free_cstr(subj_c);
    zeroize_and_free_cstr(win_c);
    return take_rust_json_to_jstring(env, raw);
}

JNIEXPORT jstring JNICALL
Java_design_selfware_substrate_bridge_SelfwareCoreJni_nativeSocialPrepareShareJson(
    JNIEnv *env,
    jclass clazz,
    jlong handle,
    jstring payload_json_utf8
) {
    (void)clazz;
    char *payload_c = jstring_dup_utf8(env, payload_json_utf8);
    if (payload_c == NULL) {
        return NULL;
    }
    char *raw = sw_mobile_social_prepare_share_json(handle_from_jlong(handle), payload_c);
    zeroize_and_free_cstr(payload_c);
    return take_rust_json_to_jstring(env, raw);
}

JNIEXPORT jbyteArray JNICALL
Java_design_selfware_substrate_bridge_SelfwareCoreJni_nativeSocialStripImageMetadata(
    JNIEnv *env,
    jclass clazz,
    jbyteArray image_bytes
) {
    (void)clazz;
    if (image_bytes == NULL) {
        return NULL;
    }
    jsize in_len = (*env)->GetArrayLength(env, image_bytes);
    if (in_len <= 0) {
        return NULL;
    }
    jbyte *in_elems = (*env)->GetByteArrayElements(env, image_bytes, NULL);
    if (in_elems == NULL) {
        return NULL;
    }
    uint8_t *out_ptr = NULL;
    size_t out_len = 0;
    int32_t stripped = sw_mobile_social_strip_image_metadata(
        (const uint8_t *)in_elems,
        (size_t)in_len,
        &out_ptr,
        &out_len
    );
    (*env)->ReleaseByteArrayElements(env, image_bytes, in_elems, JNI_ABORT);
    if (stripped < 0 || out_ptr == NULL || out_len == 0 || out_len > (size_t)INT32_MAX) {
        if (out_ptr != NULL && out_len > 0) {
            sw_mobile_free_bytes(out_ptr, out_len);
        }
        return NULL;
    }
    jbyteArray result = (*env)->NewByteArray(env, (jsize)out_len);
    if (result != NULL) {
        (*env)->SetByteArrayRegion(env, result, 0, (jsize)out_len, (const jbyte *)out_ptr);
    }
    sw_mobile_free_bytes(out_ptr, out_len);
    return result;
}

JNIEXPORT jstring JNICALL
Java_design_selfware_substrate_bridge_SelfwareCoreJni_nativeSocialGrantReadOnlyJson(
    JNIEnv *env,
    jclass clazz,
    jlong handle,
    jstring grant_json_utf8
) {
    (void)clazz;
    char *grant_c = jstring_dup_utf8(env, grant_json_utf8);
    if (grant_c == NULL) {
        return NULL;
    }
    char *raw = sw_mobile_social_grant_readonly_json(handle_from_jlong(handle), grant_c);
    zeroize_and_free_cstr(grant_c);
    return take_rust_json_to_jstring(env, raw);
}

JNIEXPORT jstring JNICALL
Java_design_selfware_substrate_bridge_SelfwareCoreJni_nativeSocialAuthorizeFetchJson(
    JNIEnv *env,
    jclass clazz,
    jlong handle,
    jstring request_json_utf8
) {
    (void)clazz;
    char *req_c = jstring_dup_utf8(env, request_json_utf8);
    if (req_c == NULL) {
        return NULL;
    }
    char *raw = sw_mobile_social_authorize_fetch_json(handle_from_jlong(handle), req_c);
    zeroize_and_free_cstr(req_c);
    return take_rust_json_to_jstring(env, raw);
}

JNIEXPORT jstring JNICALL
Java_design_selfware_substrate_bridge_SelfwareCoreJni_nativeSocialIngestDigestPromptJson(
    JNIEnv *env,
    jclass clazz,
    jlong handle,
    jstring channel_utf8,
    jstring raw_body_utf8
) {
    (void)clazz;
    char *chan_c = jstring_dup_utf8(env, channel_utf8);
    char *body_c = jstring_dup_utf8(env, raw_body_utf8);
    if (chan_c == NULL || body_c == NULL) {
        zeroize_and_free_cstr(chan_c);
        zeroize_and_free_cstr(body_c);
        return NULL;
    }
    char *raw = sw_mobile_social_ingest_and_build_digest_prompt_json(
        handle_from_jlong(handle),
        chan_c,
        body_c
    );
    zeroize_and_free_cstr(chan_c);
    zeroize_and_free_cstr(body_c);
    return take_rust_json_to_jstring(env, raw);
}

JNIEXPORT jstring JNICALL
Java_design_selfware_substrate_bridge_SelfwareCoreJni_nativeSocialPanicWipeJson(
    JNIEnv *env,
    jclass clazz,
    jlong handle
) {
    (void)clazz;
    return take_rust_json_to_jstring(
        env,
        sw_mobile_social_panic_wipe(handle_from_jlong(handle))
    );
}

JNIEXPORT jstring JNICALL
Java_design_selfware_substrate_bridge_SelfwareCoreJni_nativePqIdentityGetOrCreateJson(
    JNIEnv *env,
    jclass clazz,
    jlong handle
) {
    (void)clazz;
    return take_rust_json_to_jstring(
        env,
        sw_mobile_pq_identity_get_or_create_json(handle_from_jlong(handle))
    );
}

JNIEXPORT jstring JNICALL
Java_design_selfware_substrate_bridge_SelfwareCoreJni_nativePqExportRecoveryKeyJson(
    JNIEnv *env,
    jclass clazz,
    jlong handle
) {
    (void)clazz;
    return take_rust_json_to_jstring(
        env,
        sw_mobile_pq_export_recovery_key_json(handle_from_jlong(handle))
    );
}

JNIEXPORT jstring JNICALL
Java_design_selfware_substrate_bridge_SelfwareCoreJni_nativePqVerifyRecoveryKeyJson(
    JNIEnv *env,
    jclass clazz,
    jstring swpq_key_utf8
) {
    (void)clazz;
    char *key_c = jstring_dup_utf8(env, swpq_key_utf8);
    if (key_c == NULL) {
        return NULL;
    }
    char *raw = sw_mobile_pq_verify_recovery_key_json(key_c);
    zeroize_and_free_cstr(key_c);
    return take_rust_json_to_jstring(env, raw);
}

JNIEXPORT jstring JNICALL
Java_design_selfware_substrate_bridge_SelfwareCoreJni_nativePqRecoverIdentityJson(
    JNIEnv *env,
    jclass clazz,
    jlong handle,
    jstring swpq_key_utf8
) {
    (void)clazz;
    char *key_c = jstring_dup_utf8(env, swpq_key_utf8);
    if (key_c == NULL) {
        return NULL;
    }
    char *raw = sw_mobile_pq_recover_identity_json(handle_from_jlong(handle), key_c);
    zeroize_and_free_cstr(key_c);
    return take_rust_json_to_jstring(env, raw);
}

JNIEXPORT jstring JNICALL
Java_design_selfware_substrate_bridge_SelfwareCoreJni_nativePqSignChallengeJson(
    JNIEnv *env,
    jclass clazz,
    jlong handle,
    jstring message_utf8,
    jstring context_utf8
) {
    (void)clazz;
    char *msg_c = jstring_dup_utf8(env, message_utf8);
    if (msg_c == NULL) {
        return NULL;
    }
    char *ctx_c = NULL;
    if (context_utf8 != NULL) {
        ctx_c = jstring_dup_utf8(env, context_utf8);
    }
    char *raw = sw_mobile_pq_sign_challenge_json(handle_from_jlong(handle), msg_c, ctx_c);
    zeroize_and_free_cstr(msg_c);
    zeroize_and_free_cstr(ctx_c);
    return take_rust_json_to_jstring(env, raw);
}

JNIEXPORT jstring JNICALL
Java_design_selfware_substrate_bridge_SelfwareCoreJni_nativePqVerifySignatureJson(
    JNIEnv *env,
    jclass clazz,
    jstring verifying_key_hex_utf8,
    jstring message_utf8,
    jstring context_utf8,
    jstring signature_hex_utf8
) {
    (void)clazz;
    char *vk_c = jstring_dup_utf8(env, verifying_key_hex_utf8);
    char *msg_c = jstring_dup_utf8(env, message_utf8);
    char *sig_c = jstring_dup_utf8(env, signature_hex_utf8);
    if (vk_c == NULL || msg_c == NULL || sig_c == NULL) {
        zeroize_and_free_cstr(vk_c);
        zeroize_and_free_cstr(msg_c);
        zeroize_and_free_cstr(sig_c);
        return NULL;
    }
    char *ctx_c = NULL;
    if (context_utf8 != NULL) {
        ctx_c = jstring_dup_utf8(env, context_utf8);
    }
    char *raw = sw_mobile_pq_verify_signature_json(vk_c, msg_c, ctx_c, sig_c);
    zeroize_and_free_cstr(vk_c);
    zeroize_and_free_cstr(msg_c);
    zeroize_and_free_cstr(ctx_c);
    zeroize_and_free_cstr(sig_c);
    return take_rust_json_to_jstring(env, raw);
}

JNIEXPORT jstring JNICALL
Java_design_selfware_substrate_bridge_SelfwareCoreJni_nativePqSealBackupJson(
    JNIEnv *env,
    jclass clazz,
    jlong handle,
    jstring plaintext_utf8,
    jstring aad_label_utf8
) {
    (void)clazz;
    char *plain_c = jstring_dup_utf8(env, plaintext_utf8);
    if (plain_c == NULL) {
        return NULL;
    }
    char *aad_c = NULL;
    if (aad_label_utf8 != NULL) {
        aad_c = jstring_dup_utf8(env, aad_label_utf8);
    }
    char *raw = sw_mobile_pq_seal_backup_json(handle_from_jlong(handle), plain_c, aad_c);
    zeroize_and_free_cstr(plain_c);
    zeroize_and_free_cstr(aad_c);
    return take_rust_json_to_jstring(env, raw);
}

JNIEXPORT jstring JNICALL
Java_design_selfware_substrate_bridge_SelfwareCoreJni_nativePqOpenBackupJson(
    JNIEnv *env,
    jclass clazz,
    jlong handle,
    jstring envelope_json_utf8
) {
    (void)clazz;
    char *env_c = jstring_dup_utf8(env, envelope_json_utf8);
    if (env_c == NULL) {
        return NULL;
    }
    char *raw = sw_mobile_pq_open_backup_json(handle_from_jlong(handle), env_c);
    zeroize_and_free_cstr(env_c);
    return take_rust_json_to_jstring(env, raw);
}

JNIEXPORT jstring JNICALL
Java_design_selfware_substrate_bridge_SelfwareCoreJni_nativePqShredIdentityJson(
    JNIEnv *env,
    jclass clazz,
    jlong handle
) {
    (void)clazz;
    return take_rust_json_to_jstring(
        env,
        sw_mobile_pq_shred_identity_json(handle_from_jlong(handle))
    );
}

JNIEXPORT jstring JNICALL
Java_design_selfware_substrate_bridge_SelfwareCoreJni_nativeBuildCapabilityPromptJson(
    JNIEnv *env,
    jclass clazz,
    jlong handle,
    jstring device_service_map_json_or_null,
    jstring app_id_or_null
) {
    (void)clazz;
    char *map_c = device_service_map_json_or_null != NULL
        ? jstring_dup_utf8(env, device_service_map_json_or_null)
        : NULL;
    char *app_c = app_id_or_null != NULL
        ? jstring_dup_utf8(env, app_id_or_null)
        : NULL;
    char *raw = sw_mobile_build_capability_prompt_json(
        handle_from_jlong(handle),
        map_c,
        app_c
    );
    if (map_c != NULL) {
        zeroize_and_free_cstr(map_c);
    }
    if (app_c != NULL) {
        zeroize_and_free_cstr(app_c);
    }
    return take_rust_json_to_jstring(env, raw);
}

JNIEXPORT jstring JNICALL
Java_design_selfware_substrate_bridge_SelfwareCoreJni_nativeSetKvPrecisionJson(
    JNIEnv *env,
    jclass clazz,
    jlong handle,
    jstring precision_str_utf8
) {
    (void)clazz;
    char *prec_c = jstring_dup_utf8(env, precision_str_utf8);
    if (prec_c == NULL) {
        return NULL;
    }
    char *raw = sw_mobile_set_kv_precision_json(handle_from_jlong(handle), prec_c);
    zeroize_and_free_cstr(prec_c);
    return take_rust_json_to_jstring(env, raw);
}

JNIEXPORT void JNICALL
Java_design_selfware_substrate_bridge_SelfwareCoreJni_nativeDestroy(
    JNIEnv *env,
    jclass clazz,
    jlong handle
) {
    (void)env;
    (void)clazz;
    sw_mobile_destroy(handle_from_jlong(handle));
}
