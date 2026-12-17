/*
 * Selfware Android JNI Bridge (`libselfware_mobile_jni.so`)
 *
 * Maps `design.selfware.substrate.bridge.SelfwareCoreJni` external methods 1:1
 * onto the crash-safe C99 ABI in `crates/selfware-mobile/include/selfware_mobile.h`.
 *
 * All JNI string conversions use explicit UTF-16 (`GetStringChars` / `GetStringLength` /
 * `NewString`) <-> standard RFC 3629 4-byte UTF-8 (surrogate pairs `U+10000..U+10FFFF`,
 * `U+FFFD` replacement for lone surrogates and interior `U+0000`) rather than JNI
 * Modified UTF-8.
 */

#include <jni.h>
#include <limits.h>
#include <stddef.h>
#include <stdint.h>
#include <stdlib.h>
#include <string.h>

#include "selfware_mobile.h"

#define UTF16_STACK_FASTPATH_UNITS 256u

typedef struct {
    JNIEnv *env;
    jobject callback_obj;
    jmethodID on_token_method;
    jthrowable pending_exception;
} JniTokenContext;

static void throw_oom(JNIEnv *env, const char *msg_ascii) {
    if (env == NULL || (*env)->ExceptionCheck(env)) {
        return;
    }
    jclass oom_cls = (*env)->FindClass(env, "java/lang/OutOfMemoryError");
    if (oom_cls != NULL) {
        /* ASCII literal message only; convert to UTF-16 explicitly for NewString. */
        jchar buf[128];
        jsize n = 0;
        if (msg_ascii != NULL) {
            while (msg_ascii[n] != '\0' && n < (jsize)(sizeof(buf) / sizeof(buf[0]))) {
                buf[n] = (jchar)(unsigned char)msg_ascii[n];
                ++n;
            }
        }
        jstring jmsg = (*env)->NewString(env, buf, n);
        if (jmsg != NULL) {
            jmethodID ctor = (*env)->GetMethodID(env, oom_cls, "<init>", "(Ljava/lang/String;)V");
            if (ctor != NULL) {
                jthrowable err_obj = (jthrowable)(*env)->NewObject(env, oom_cls, ctor, jmsg);
                if (err_obj != NULL) {
                    (*env)->Throw(env, err_obj);
                    (*env)->DeleteLocalRef(env, err_obj);
                }
            }
            (*env)->DeleteLocalRef(env, jmsg);
        }
        (*env)->DeleteLocalRef(env, oom_cls);
    }
}

/*
 * Convert a non-null Java UTF-16 `jstring` into a newly `malloc`-allocated,
 * NUL-terminated standard RFC 3629 UTF-8 C string:
 * - Supplementary planes (`U+10000..U+10FFFF`) encode as standard 4-byte UTF-8.
 * - Unpaired high/low surrogates (`U+D800..U+DFFF`) map to `U+FFFD` (`EF BF BD`).
 * - Interior `U+0000` code units map to `U+FFFD` (`EF BF BD`) so NUL-terminated C ABI
 *   consumers never see overlong `C0 80` or silent mid-string NUL truncation.
 * Returns `NULL` on failure (leaving any JVM exception intact).
 */
static char *jstring_to_std_utf8(JNIEnv *env, jstring jstr) {
    if (env == NULL || jstr == NULL) {
        return NULL;
    }
    jsize utf16_len = (*env)->GetStringLength(env, jstr);
    if ((*env)->ExceptionCheck(env) || utf16_len < 0) {
        return NULL;
    }
    if (utf16_len == 0) {
        char *empty = (char *)malloc(1u);
        if (empty == NULL) {
            throw_oom(env, "Out of memory allocating empty UTF-8 buffer");
            return NULL;
        }
        empty[0] = '\0';
        return empty;
    }

    const jchar *chars = (*env)->GetStringChars(env, jstr, NULL);
    if (chars == NULL) {
        return NULL;
    }

    size_t utf8_len = 0u;
    for (jsize i = 0; i < utf16_len; ++i) {
        uint32_t u = (uint32_t)chars[i];
        size_t add = 0u;
        if (u == 0x0000u) {
            add = 3u; /* U+FFFD */
        } else if (u <= 0x007Fu) {
            add = 1u;
        } else if (u <= 0x07FFu) {
            add = 2u;
        } else if (u >= 0xD800u && u <= 0xDBFFu) {
            if (i + 1 < utf16_len) {
                uint32_t low = (uint32_t)chars[i + 1];
                if (low >= 0xDC00u && low <= 0xDFFFu) {
                    add = 4u;
                    ++i;
                } else {
                    add = 3u; /* Lone high surrogate -> U+FFFD */
                }
            } else {
                add = 3u; /* Trailing lone high surrogate -> U+FFFD */
            }
        } else {
            /* Lone low surrogate (U+DC00..U+DFFF -> U+FFFD) or 3-byte BMP (U+0800..U+FFFF) */
            add = 3u;
        }
        if (utf8_len > (SIZE_MAX - 1u) - add) {
            (*env)->ReleaseStringChars(env, jstr, chars);
            throw_oom(env, "UTF-8 buffer size overflow");
            return NULL;
        }
        utf8_len += add;
    }

    char *out = (char *)malloc(utf8_len + 1u);
    if (out == NULL) {
        (*env)->ReleaseStringChars(env, jstr, chars);
        throw_oom(env, "Out of memory allocating UTF-8 string");
        return NULL;
    }

    size_t pos = 0u;
    for (jsize i = 0; i < utf16_len; ++i) {
        uint32_t u = (uint32_t)chars[i];
        if (u == 0x0000u) {
            out[pos++] = (char)0xEFu;
            out[pos++] = (char)0xBFu;
            out[pos++] = (char)0xBDu;
        } else if (u <= 0x007Fu) {
            out[pos++] = (char)u;
        } else if (u <= 0x07FFu) {
            out[pos++] = (char)(0xC0u | (u >> 6));
            out[pos++] = (char)(0x80u | (u & 0x3Fu));
        } else if (u >= 0xD800u && u <= 0xDBFFu) {
            if (i + 1 < utf16_len) {
                uint32_t low = (uint32_t)chars[i + 1];
                if (low >= 0xDC00u && low <= 0xDFFFu) {
                    uint32_t cp = 0x10000u + (((u - 0xD800u) << 10) | (low - 0xDC00u));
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
        } else if (u >= 0xDC00u && u <= 0xDFFFu) {
            out[pos++] = (char)0xEFu;
            out[pos++] = (char)0xBFu;
            out[pos++] = (char)0xBDu;
        } else {
            out[pos++] = (char)(0xE0u | (u >> 12));
            out[pos++] = (char)(0x80u | ((u >> 6) & 0x3Fu));
            out[pos++] = (char)(0x80u | (u & 0x3Fu));
        }
    }
    out[pos] = '\0';

    (*env)->ReleaseStringChars(env, jstr, chars);
    return out;
}

/*
 * Decode one RFC 3629 UTF-8 codepoint from `src[0..rem)`, advancing `*consumed`
 * and returning the decoded Unicode scalar value (or `0xFFFDu` on invalid sequences).
 */
static uint32_t decode_next_utf8_scalar(const uint8_t *src, size_t rem, size_t *consumed) {
    uint8_t b0 = src[0];
    if (b0 <= 0x7Fu) {
        *consumed = 1u;
        return (uint32_t)b0;
    }
    if (b0 >= 0xC2u && b0 <= 0xDFu) {
        if (rem >= 2u && (src[1] & 0xC0u) == 0x80u) {
            *consumed = 2u;
            return (((uint32_t)b0 & 0x1Fu) << 6) | ((uint32_t)src[1] & 0x3Fu);
        }
        *consumed = 1u;
        return 0xFFFDu;
    }
    if (b0 >= 0xE0u && b0 <= 0xEFu) {
        if (rem >= 2u) {
            uint8_t b1 = src[1];
            int valid_b1 = ((b1 & 0xC0u) == 0x80u)
                && !(b0 == 0xE0u && b1 < 0xA0u)
                && !(b0 == 0xEDu && b1 >= 0xA0u);
            if (!valid_b1) {
                *consumed = 1u;
                return 0xFFFDu;
            }
            if (rem >= 3u && (src[2] & 0xC0u) == 0x80u) {
                *consumed = 3u;
                return (((uint32_t)b0 & 0x0Fu) << 12)
                    | (((uint32_t)b1 & 0x3Fu) << 6)
                    | ((uint32_t)src[2] & 0x3Fu);
            }
            *consumed = 2u;
            return 0xFFFDu;
        }
        *consumed = 1u;
        return 0xFFFDu;
    }
    if (b0 >= 0xF0u && b0 <= 0xF4u) {
        if (rem >= 2u) {
            uint8_t b1 = src[1];
            int valid_b1 = ((b1 & 0xC0u) == 0x80u)
                && !(b0 == 0xF0u && b1 < 0x90u)
                && !(b0 == 0xF4u && b1 > 0x8Fu);
            if (!valid_b1) {
                *consumed = 1u;
                return 0xFFFDu;
            }
            if (rem >= 3u) {
                uint8_t b2 = src[2];
                if ((b2 & 0xC0u) != 0x80u) {
                    *consumed = 2u;
                    return 0xFFFDu;
                }
                if (rem >= 4u && (src[3] & 0xC0u) == 0x80u) {
                    *consumed = 4u;
                    return (((uint32_t)b0 & 0x07u) << 18)
                        | (((uint32_t)b1 & 0x3Fu) << 12)
                        | (((uint32_t)b2 & 0x3Fu) << 6)
                        | ((uint32_t)src[3] & 0x3Fu);
                }
                *consumed = 3u;
                return 0xFFFDu;
            }
            *consumed = 2u;
            return 0xFFFDu;
        }
        *consumed = 1u;
        return 0xFFFDu;
    }
    *consumed = 1u;
    return 0xFFFDu;
}

/*
 * Convert a NUL-terminated standard RFC 3629 UTF-8 C string into a Java UTF-16 `jstring`
 * using `(*env)->NewString`, encoding `U+10000..U+10FFFF` as UTF-16 surrogate pairs and
 * replacing any malformed UTF-8 bytes with `U+FFFD`.
 */
static jstring std_utf8_to_jstring(JNIEnv *env, const char *utf8) {
    if (env == NULL || utf8 == NULL) {
        return NULL;
    }
    size_t byte_len = strlen(utf8);
    if (byte_len == 0u) {
        jchar empty = 0u;
        return (*env)->NewString(env, &empty, 0);
    }

    const uint8_t *bytes = (const uint8_t *)utf8;
    size_t utf16_units = 0u;
    size_t idx = 0u;
    while (idx < byte_len) {
        size_t step = 1u;
        uint32_t cp = decode_next_utf8_scalar(bytes + idx, byte_len - idx, &step);
        size_t units = (cp > 0xFFFFu) ? 2u : 1u;
        if (utf16_units > ((size_t)INT32_MAX) - units) {
            throw_oom(env, "UTF-16 jstring length exceeds jsize maximum");
            return NULL;
        }
        utf16_units += units;
        idx += step;
    }

    jchar stack_buf[UTF16_STACK_FASTPATH_UNITS];
    jchar *buf = stack_buf;
    if (utf16_units > UTF16_STACK_FASTPATH_UNITS) {
        if (utf16_units > SIZE_MAX / sizeof(jchar)) {
            throw_oom(env, "UTF-16 allocation size overflow");
            return NULL;
        }
        buf = (jchar *)malloc(utf16_units * sizeof(jchar));
        if (buf == NULL) {
            throw_oom(env, "Out of memory allocating UTF-16 jstring buffer");
            return NULL;
        }
    }

    size_t out_pos = 0u;
    idx = 0u;
    while (idx < byte_len) {
        size_t step = 1u;
        uint32_t cp = decode_next_utf8_scalar(bytes + idx, byte_len - idx, &step);
        if (cp > 0xFFFFu) {
            uint32_t adj = cp - 0x10000u;
            buf[out_pos++] = (jchar)(0xD800u + (adj >> 10));
            buf[out_pos++] = (jchar)(0xDC00u + (adj & 0x3FFu));
        } else {
            buf[out_pos++] = (jchar)cp;
        }
        idx += step;
    }

    jstring result = (*env)->NewString(env, buf, (jsize)out_pos);
    if (buf != stack_buf) {
        free(buf);
    }
    return result;
}

static int32_t jni_token_trampoline_v2(const char *token_utf8, void *user_data) {
    if (user_data == NULL) {
        return 1;
    }
    JniTokenContext *ctx = (JniTokenContext *)user_data;
    if (ctx->pending_exception != NULL) {
        return -1;
    }
    if (token_utf8 == NULL || ctx->env == NULL || ctx->callback_obj == NULL || ctx->on_token_method == NULL) {
        return 1;
    }
    JNIEnv *env = ctx->env;
    if ((*env)->ExceptionCheck(env)) {
        ctx->pending_exception = (*env)->ExceptionOccurred(env);
        (*env)->ExceptionClear(env);
        return -1;
    }

    jstring jtoken = std_utf8_to_jstring(env, token_utf8);
    if (jtoken == NULL || (*env)->ExceptionCheck(env)) {
        if ((*env)->ExceptionCheck(env)) {
            ctx->pending_exception = (*env)->ExceptionOccurred(env);
            (*env)->ExceptionClear(env);
        }
        if (jtoken != NULL) {
            (*env)->DeleteLocalRef(env, jtoken);
        }
        return -1;
    }

    jboolean keep_going = (*env)->CallBooleanMethod(
        env,
        ctx->callback_obj,
        ctx->on_token_method,
        jtoken
    );
    if ((*env)->ExceptionCheck(env)) {
        jthrowable occurred = (*env)->ExceptionOccurred(env);
        (*env)->ExceptionClear(env);
        (*env)->DeleteLocalRef(env, jtoken);
        ctx->pending_exception = occurred;
        return -1;
    }

    (*env)->DeleteLocalRef(env, jtoken);
    return (keep_going == JNI_TRUE) ? 1 : 0;
}

static int init_token_context_v2(
    JNIEnv *env,
    jobject callback,
    JniTokenContext *ctx,
    SwMobileTokenCallbackV2 *out_fn,
    void **out_user_data
) {
    ctx->env = NULL;
    ctx->callback_obj = NULL;
    ctx->on_token_method = NULL;
    ctx->pending_exception = NULL;
    *out_fn = NULL;
    *out_user_data = NULL;

    if (callback == NULL) {
        return 1;
    }
    jclass cb_cls = (*env)->GetObjectClass(env, callback);
    if (cb_cls == NULL || (*env)->ExceptionCheck(env)) {
        if (cb_cls != NULL) {
            (*env)->DeleteLocalRef(env, cb_cls);
        }
        return 0;
    }
    jmethodID mid = (*env)->GetMethodID(env, cb_cls, "onToken", "(Ljava/lang/String;)Z");
    if ((*env)->ExceptionCheck(env) || mid == NULL) {
        jthrowable exc = (*env)->ExceptionOccurred(env);
        (*env)->ExceptionClear(env);
        (*env)->DeleteLocalRef(env, cb_cls);
        if (exc != NULL) {
            (*env)->Throw(env, exc);
            (*env)->DeleteLocalRef(env, exc);
        }
        return 0;
    }
    (*env)->DeleteLocalRef(env, cb_cls);

    ctx->env = env;
    ctx->callback_obj = callback;
    ctx->on_token_method = mid;
    *out_fn = jni_token_trampoline_v2;
    *out_user_data = ctx;
    return 1;
}

static jstring take_rust_json_to_jstring(JNIEnv *env, char *raw) {
    if (raw == NULL) {
        return NULL;
    }
    jstring result = std_utf8_to_jstring(env, raw);
    sw_mobile_free_string(raw);
    return result;
}

static SwMobileHandle *handle_from_jlong(jlong raw_handle) {
    if (raw_handle == 0) {
        return NULL;
    }
    return (SwMobileHandle *)(uintptr_t)raw_handle;
}

static jstring run_voice_command_v2_jni(
    JNIEnv *env,
    jlong handle,
    jstring transcript_utf8,
    jstring active_app_id_utf8,
    jobject callback
) {
    if (transcript_utf8 == NULL) {
        return NULL;
    }
    char *transcript_c = jstring_to_std_utf8(env, transcript_utf8);
    if (transcript_c == NULL) {
        return NULL;
    }
    char *active_app_id_c = NULL;
    if (active_app_id_utf8 != NULL) {
        active_app_id_c = jstring_to_std_utf8(env, active_app_id_utf8);
        if (active_app_id_c == NULL) {
            free(transcript_c);
            return NULL;
        }
    }

    JniTokenContext token_ctx;
    SwMobileTokenCallbackV2 cb_fn = NULL;
    void *cb_user_data = NULL;
    if (!init_token_context_v2(env, callback, &token_ctx, &cb_fn, &cb_user_data)) {
        free(active_app_id_c);
        free(transcript_c);
        return NULL;
    }

    char *raw = sw_mobile_voice_command_v2(
        handle_from_jlong(handle),
        transcript_c,
        active_app_id_c,
        cb_fn,
        cb_user_data
    );

    free(active_app_id_c);
    free(transcript_c);

    if (token_ctx.pending_exception != NULL) {
        if (raw != NULL) {
            sw_mobile_free_string(raw);
        }
        (*env)->Throw(env, token_ctx.pending_exception);
        (*env)->DeleteLocalRef(env, token_ctx.pending_exception);
        return NULL;
    }
    return take_rust_json_to_jstring(env, raw);
}

static jstring run_build_or_edit_micro_app_v2_jni(
    JNIEnv *env,
    jlong handle,
    jstring prompt_utf8,
    jstring target_app_id_utf8,
    jstring neural_bundle_json_utf8,
    jobject callback
) {
    if (prompt_utf8 == NULL) {
        return NULL;
    }
    char *prompt_c = jstring_to_std_utf8(env, prompt_utf8);
    if (prompt_c == NULL) {
        return NULL;
    }
    char *target_c = NULL;
    if (target_app_id_utf8 != NULL) {
        target_c = jstring_to_std_utf8(env, target_app_id_utf8);
        if (target_c == NULL) {
            free(prompt_c);
            return NULL;
        }
    }
    char *neural_c = NULL;
    if (neural_bundle_json_utf8 != NULL) {
        neural_c = jstring_to_std_utf8(env, neural_bundle_json_utf8);
        if (neural_c == NULL) {
            free(target_c);
            free(prompt_c);
            return NULL;
        }
    }

    JniTokenContext token_ctx;
    SwMobileTokenCallbackV2 cb_fn = NULL;
    void *cb_user_data = NULL;
    if (!init_token_context_v2(env, callback, &token_ctx, &cb_fn, &cb_user_data)) {
        free(neural_c);
        free(target_c);
        free(prompt_c);
        return NULL;
    }

    char *raw = sw_mobile_build_or_edit_micro_app_v2(
        handle_from_jlong(handle),
        prompt_c,
        target_c,
        neural_c,
        cb_fn,
        cb_user_data
    );

    free(neural_c);
    free(target_c);
    free(prompt_c);

    if (token_ctx.pending_exception != NULL) {
        if (raw != NULL) {
            sw_mobile_free_string(raw);
        }
        (*env)->Throw(env, token_ctx.pending_exception);
        (*env)->DeleteLocalRef(env, token_ctx.pending_exception);
        return NULL;
    }
    return take_rust_json_to_jstring(env, raw);
}

/* 1. nativeInit */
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

    char *vault_utf8 = jstring_to_std_utf8(env, vault_dir);
    if (vault_utf8 == NULL) {
        return 0;
    }

    jbyte key_buf[SW_MOBILE_KEY_LEN];
    (*env)->GetByteArrayRegion(env, device_key_32, 0, SW_MOBILE_KEY_LEN, key_buf);
    if ((*env)->ExceptionCheck(env)) {
        volatile uint8_t *wipe_err = (volatile uint8_t *)key_buf;
        for (size_t i = 0u; i < SW_MOBILE_KEY_LEN; ++i) {
            wipe_err[i] = 0u;
        }
        free(vault_utf8);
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
    for (size_t i = 0u; i < SW_MOBILE_KEY_LEN; ++i) {
        wipe[i] = 0u;
    }
    free(vault_utf8);

    return (jlong)(uintptr_t)handle;
}

/* 2. nativeProbeDeviceJson */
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

/* 3. nativeRouteVoiceIntent */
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
    char *transcript_c = jstring_to_std_utf8(env, transcript_utf8);
    if (transcript_c == NULL) {
        return NULL;
    }
    char *raw = sw_mobile_route_voice_intent(handle_from_jlong(handle), transcript_c);
    free(transcript_c);
    return take_rust_json_to_jstring(env, raw);
}

/* 4. nativeBuildOrEditMicroApp (routed through V2 cancellable FFI) */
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
    return run_build_or_edit_micro_app_v2_jni(
        env,
        handle,
        prompt_utf8,
        target_app_id_utf8,
        neural_bundle_json_utf8,
        callback
    );
}

/* 5. nativeBuildOrEditMicroAppV2 */
JNIEXPORT jstring JNICALL
Java_design_selfware_substrate_bridge_SelfwareCoreJni_nativeBuildOrEditMicroAppV2(
    JNIEnv *env,
    jclass clazz,
    jlong handle,
    jstring prompt_utf8,
    jstring target_app_id_utf8,
    jstring neural_bundle_json_utf8,
    jobject callback
) {
    (void)clazz;
    return run_build_or_edit_micro_app_v2_jni(
        env,
        handle,
        prompt_utf8,
        target_app_id_utf8,
        neural_bundle_json_utf8,
        callback
    );
}

/* 6. nativeListMicroAppsJson */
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

/* 7. nativeGetMicroAppJson */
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
    char *app_id_c = jstring_to_std_utf8(env, app_id);
    if (app_id_c == NULL) {
        return NULL;
    }
    char *raw = sw_mobile_get_micro_app_json(handle_from_jlong(handle), app_id_c);
    free(app_id_c);
    return take_rust_json_to_jstring(env, raw);
}

/* 8. nativeRollbackMicroApp */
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
    char *app_id_c = jstring_to_std_utf8(env, app_id);
    if (app_id_c == NULL) {
        return NULL;
    }
    char *raw = sw_mobile_rollback_micro_app(
        handle_from_jlong(handle),
        app_id_c,
        (uint64_t)target_version
    );
    free(app_id_c);
    return take_rust_json_to_jstring(env, raw);
}

/* 9. nativePrivacyLedgerJson */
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

/* 10. nativeOnLifecycleEvent */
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

/* 11. nativeCancelOperation */
JNIEXPORT jint JNICALL
Java_design_selfware_substrate_bridge_SelfwareCoreJni_nativeCancelOperation(
    JNIEnv *env,
    jclass clazz,
    jlong handle,
    jlong operation_id
) {
    (void)env;
    (void)clazz;
    if (operation_id < 0) {
        return -1;
    }
    return (jint)sw_mobile_cancel_operation(handle_from_jlong(handle), (uint64_t)operation_id);
}

/* 12. nativeLoadModels */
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
    char *models_dir_c = jstring_to_std_utf8(env, models_dir_utf8);
    if (models_dir_c == NULL) {
        return NULL;
    }
    char *raw = sw_mobile_load_models(handle_from_jlong(handle), models_dir_c);
    free(models_dir_c);
    return take_rust_json_to_jstring(env, raw);
}

/* 13. nativeVoiceCommand (routed through V2 cancellable FFI) */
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
    return run_voice_command_v2_jni(
        env,
        handle,
        transcript_utf8,
        active_app_id_utf8,
        callback
    );
}

/* 14. nativeVoiceCommandV2 */
JNIEXPORT jstring JNICALL
Java_design_selfware_substrate_bridge_SelfwareCoreJni_nativeVoiceCommandV2(
    JNIEnv *env,
    jclass clazz,
    jlong handle,
    jstring transcript_utf8,
    jstring active_app_id_utf8,
    jobject callback
) {
    (void)clazz;
    return run_voice_command_v2_jni(
        env,
        handle,
        transcript_utf8,
        active_app_id_utf8,
        callback
    );
}

/* 15. nativeDispatchAction */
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
    char *app_id_c = jstring_to_std_utf8(env, app_id_utf8);
    if (app_id_c == NULL) {
        return NULL;
    }
    char *payload_c = jstring_to_std_utf8(env, action_payload_json_utf8);
    if (payload_c == NULL) {
        free(app_id_c);
        return NULL;
    }

    char *raw = sw_mobile_dispatch_action(
        handle_from_jlong(handle),
        app_id_c,
        payload_c
    );

    free(payload_c);
    free(app_id_c);
    return take_rust_json_to_jstring(env, raw);
}

/* 16. nativeBuildWidgetActionJson */
JNIEXPORT jstring JNICALL
Java_design_selfware_substrate_bridge_SelfwareCoreJni_nativeBuildWidgetActionJson(
    JNIEnv *env,
    jclass clazz,
    jstring request_json_utf8
) {
    (void)clazz;
    if (request_json_utf8 == NULL) {
        return NULL;
    }
    char *req_c = jstring_to_std_utf8(env, request_json_utf8);
    if (req_c == NULL) {
        return NULL;
    }
    char *raw = sw_mobile_build_widget_action_json(req_c);
    free(req_c);
    return take_rust_json_to_jstring(env, raw);
}

/* 17. nativeJepaSuggestNextSteps */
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
        transcript_c = jstring_to_std_utf8(env, transcript_utf8);
        if (transcript_c == NULL) {
            return NULL;
        }
    }
    char *active_c = NULL;
    if (active_app_id_utf8 != NULL) {
        active_c = jstring_to_std_utf8(env, active_app_id_utf8);
        if (active_c == NULL) {
            free(transcript_c);
            return NULL;
        }
    }

    uint32_t k = top_k <= 0 ? 4u : (uint32_t)top_k;
    char *raw = sw_mobile_jepa_suggest_next_steps(
        handle_from_jlong(handle),
        transcript_c,
        active_c,
        k
    );

    free(active_c);
    free(transcript_c);
    return take_rust_json_to_jstring(env, raw);
}

/* 18. nativeAirlockSanitizeOutboundShare */
JNIEXPORT jstring JNICALL
Java_design_selfware_substrate_bridge_SelfwareCoreJni_nativeAirlockSanitizeOutboundShare(
    JNIEnv *env,
    jclass clazz,
    jstring request_json_utf8
) {
    (void)clazz;
    if (request_json_utf8 == NULL) {
        return NULL;
    }
    char *req_c = jstring_to_std_utf8(env, request_json_utf8);
    if (req_c == NULL) {
        return NULL;
    }
    char *raw = sw_mobile_airlock_sanitize_outbound_share(req_c);
    free(req_c);
    return take_rust_json_to_jstring(env, raw);
}

/* 19. nativeSeekerTxPreflight */
JNIEXPORT jstring JNICALL
Java_design_selfware_substrate_bridge_SelfwareCoreJni_nativeSeekerTxPreflight(
    JNIEnv *env,
    jclass clazz,
    jstring request_json_utf8
) {
    (void)clazz;
    if (request_json_utf8 == NULL) {
        return NULL;
    }
    char *req_c = jstring_to_std_utf8(env, request_json_utf8);
    if (req_c == NULL) {
        return NULL;
    }
    char *raw = sw_mobile_seeker_tx_preflight(req_c);
    free(req_c);
    return take_rust_json_to_jstring(env, raw);
}

/* 20. nativeMeshParsePairingUri */
JNIEXPORT jstring JNICALL
Java_design_selfware_substrate_bridge_SelfwareCoreJni_nativeMeshParsePairingUri(
    JNIEnv *env,
    jclass clazz,
    jstring uri_utf8,
    jlong unix_ms
) {
    (void)clazz;
    if (uri_utf8 == NULL) {
        return NULL;
    }
    char *uri_c = jstring_to_std_utf8(env, uri_utf8);
    if (uri_c == NULL) {
        return NULL;
    }
    uint64_t ts = unix_ms <= 0 ? 0u : (uint64_t)unix_ms;
    char *raw = sw_mobile_mesh_parse_pairing_uri(uri_c, ts);
    free(uri_c);
    return take_rust_json_to_jstring(env, raw);
}

/* 21. nativePairLanNode */
JNIEXPORT jstring JNICALL
Java_design_selfware_substrate_bridge_SelfwareCoreJni_nativePairLanNode(
    JNIEnv *env,
    jclass clazz,
    jlong handle,
    jstring pairing_request_json_utf8
) {
    (void)clazz;
    if (pairing_request_json_utf8 == NULL) {
        return NULL;
    }
    char *req_c = jstring_to_std_utf8(env, pairing_request_json_utf8);
    if (req_c == NULL) {
        return NULL;
    }
    char *raw = sw_mobile_pair_lan_node(handle_from_jlong(handle), req_c);
    free(req_c);
    return take_rust_json_to_jstring(env, raw);
}

/* 22. nativeSignMeshPollHeaders */
JNIEXPORT jstring JNICALL
Java_design_selfware_substrate_bridge_SelfwareCoreJni_nativeSignMeshPollHeaders(
    JNIEnv *env,
    jclass clazz,
    jlong handle,
    jstring poll_request_json_utf8
) {
    (void)clazz;
    if (poll_request_json_utf8 == NULL) {
        return NULL;
    }
    char *req_c = jstring_to_std_utf8(env, poll_request_json_utf8);
    if (req_c == NULL) {
        return NULL;
    }
    char *raw = sw_mobile_sign_mesh_poll_headers(handle_from_jlong(handle), req_c);
    free(req_c);
    return take_rust_json_to_jstring(env, raw);
}

/* 23. nativeDecideRemoteApproval */
JNIEXPORT jstring JNICALL
Java_design_selfware_substrate_bridge_SelfwareCoreJni_nativeDecideRemoteApproval(
    JNIEnv *env,
    jclass clazz,
    jlong handle,
    jstring decision_request_json_utf8
) {
    (void)clazz;
    if (decision_request_json_utf8 == NULL) {
        return NULL;
    }
    char *req_c = jstring_to_std_utf8(env, decision_request_json_utf8);
    if (req_c == NULL) {
        return NULL;
    }
    char *raw = sw_mobile_decide_remote_approval(handle_from_jlong(handle), req_c);
    free(req_c);
    return take_rust_json_to_jstring(env, raw);
}

/* 24. nativeRecordNetworkOutcome */
JNIEXPORT jstring JNICALL
Java_design_selfware_substrate_bridge_SelfwareCoreJni_nativeRecordNetworkOutcome(
    JNIEnv *env,
    jclass clazz,
    jlong handle,
    jstring outcome_json_utf8
) {
    (void)clazz;
    if (outcome_json_utf8 == NULL) {
        return NULL;
    }
    char *outcome_c = jstring_to_std_utf8(env, outcome_json_utf8);
    if (outcome_c == NULL) {
        return NULL;
    }
    char *raw = sw_mobile_record_network_outcome(handle_from_jlong(handle), outcome_c);
    free(outcome_c);
    return take_rust_json_to_jstring(env, raw);
}

/* 25. nativeDestroy */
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
