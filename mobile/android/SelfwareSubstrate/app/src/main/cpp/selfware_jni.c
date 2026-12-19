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
#include <stdarg.h>
#include <stdbool.h>
#include <stddef.h>
#include <stdint.h>
#include <stdio.h>
#include <stdlib.h>
#include <string.h>
#include <dlfcn.h>
#include <sys/time.h>
#include <unistd.h>
#if defined(__linux__) && defined(__aarch64__)
#include <sys/auxv.h>
#include <asm/hwcap.h>
#endif

#include "selfware_mobile.h"

#define UTF16_STACK_FASTPATH_UNITS 512u

static void zeroize_bytes_volatile(void *buf, size_t byte_len) {
    if (buf == NULL || byte_len == 0u) {
        return;
    }
    volatile uint8_t *wipe = (volatile uint8_t *)buf;
    for (size_t i = 0u; i < byte_len; ++i) {
        wipe[i] = 0u;
    }
}

static void zeroize_jchar_volatile(jchar *buf, size_t units) {
    if (buf == NULL || units == 0u) {
        return;
    }
    volatile jchar *wipe = (volatile jchar *)buf;
    for (size_t i = 0u; i < units; ++i) {
        wipe[i] = (jchar)0u;
    }
}

typedef struct {
    JNIEnv *env;
    jobject callback_obj;
    jmethodID on_token_method;
    jthrowable pending_exception;
    bool cancelled_by_callback;
    bool jni_exception_occurred;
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
        zeroize_jchar_volatile(buf, (size_t)n);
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
static jstring new_jstring_from_utf8(JNIEnv *env, const char *utf8) {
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
    zeroize_jchar_volatile(buf, utf16_units);
    if (buf != stack_buf) {
        free(buf);
    }
    return result;
}

/*
 * Convert a non-null Java UTF-16 `jstring` into a newly `malloc`-allocated,
 * NUL-terminated standard RFC 3629 UTF-8 C string:
 * - Supplementary planes (`U+10000..U+10FFFF`) encode as standard 4-byte UTF-8.
 * - Unpaired high/low surrogates (`U+D800..U+DFFF`) map to `U+FFFD` (`EF BF BD`).
 * - Interior `U+0000` code units map to `U+FFFD` (`EF BF BD`) so NUL-terminated C ABI
 *   consumers never see overlong `C0 80` or silent mid-string NUL truncation.
 */
static char *jstring_to_utf8_alloc(JNIEnv *env, jstring jstr) {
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
                    add = 3u;
                }
            } else {
                add = 3u;
            }
        } else {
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

static inline char *jstring_dup_utf8(JNIEnv *env, jstring jstr) {
    return jstring_to_utf8_alloc(env, jstr);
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

static int32_t jni_token_trampoline_v2_i32(const char *token_utf8, void *user_data) {
    if (user_data == NULL) {
        return 0;
    }
    JniTokenContext *ctx = (JniTokenContext *)user_data;
    if (ctx->jni_exception_occurred || ctx->pending_exception != NULL) {
        return -1;
    }
    if (ctx->cancelled_by_callback) {
        return 0;
    }
    if (ctx->env == NULL || ctx->callback_obj == NULL || ctx->on_token_method == NULL) {
        return 0;
    }
    if (token_utf8 == NULL) {
        return 1;
    }
    JNIEnv *env = ctx->env;
    if ((*env)->ExceptionCheck(env)) {
        ctx->jni_exception_occurred = true;
        ctx->pending_exception = (*env)->ExceptionOccurred(env);
        (*env)->ExceptionClear(env);
        return -1;
    }
    jstring jtoken = new_jstring_from_utf8(env, token_utf8);
    if (jtoken == NULL || (*env)->ExceptionCheck(env)) {
        ctx->jni_exception_occurred = true;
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
        ctx->jni_exception_occurred = true;
        ctx->pending_exception = (*env)->ExceptionOccurred(env);
        (*env)->ExceptionClear(env);
        (*env)->DeleteLocalRef(env, jtoken);
        return -1;
    }
    (*env)->DeleteLocalRef(env, jtoken);
    if (keep_going == JNI_FALSE) {
        ctx->cancelled_by_callback = true;
        return 0;
    }
    return 1;
}

_Static_assert(
    __builtin_types_compatible_p(SwMobileTokenCallback, void (*)(const char *, void *)),
    "SwMobileTokenCallback C ABI must be void (*)(const char *, void *)"
);

_Static_assert(
    __builtin_types_compatible_p(SwMobileTokenCallbackV2, int32_t (*)(const char *, void *)),
    "SwMobileTokenCallbackV2 C ABI must be int32_t (*)(const char *, void *)"
);

static void init_token_context_v2(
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
    ctx->cancelled_by_callback = false;
    ctx->jni_exception_occurred = false;
    *out_fn = NULL;
    *out_user_data = NULL;

    if (callback == NULL) {
        return;
    }
    jclass cb_cls = (*env)->GetObjectClass(env, callback);
    if (cb_cls == NULL || (*env)->ExceptionCheck(env)) {
        ctx->jni_exception_occurred = true;
        if ((*env)->ExceptionCheck(env)) {
            ctx->pending_exception = (*env)->ExceptionOccurred(env);
            (*env)->ExceptionClear(env);
        }
        if (cb_cls != NULL) {
            (*env)->DeleteLocalRef(env, cb_cls);
        }
        *out_fn = jni_token_trampoline_v2_i32;
        *out_user_data = ctx;
        return;
    }
    jmethodID mid = (*env)->GetMethodID(env, cb_cls, "onToken", "(Ljava/lang/String;)Z");
    (*env)->DeleteLocalRef(env, cb_cls);
    if (mid == NULL || (*env)->ExceptionCheck(env)) {
        ctx->jni_exception_occurred = true;
        if ((*env)->ExceptionCheck(env)) {
            ctx->pending_exception = (*env)->ExceptionOccurred(env);
            (*env)->ExceptionClear(env);
        }
        *out_fn = jni_token_trampoline_v2_i32;
        *out_user_data = ctx;
        return;
    }
    ctx->env = env;
    ctx->callback_obj = callback;
    ctx->on_token_method = mid;
    *out_fn = jni_token_trampoline_v2_i32;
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

static jstring finalize_token_call_result(JNIEnv *env, JniTokenContext *ctx, char *raw) {
    if (ctx != NULL && ctx->jni_exception_occurred) {
        if (raw != NULL) {
            sw_mobile_free_string(raw);
        }
        if (ctx->pending_exception != NULL) {
            (*env)->Throw(env, ctx->pending_exception);
            (*env)->DeleteLocalRef(env, ctx->pending_exception);
            ctx->pending_exception = NULL;
        }
        return NULL;
    }
    return take_rust_json_to_jstring(env, raw);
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
        volatile uint8_t *wipe_err = (volatile uint8_t *)key_buf;
        for (size_t i = 0u; i < SW_MOBILE_KEY_LEN; ++i) {
            wipe_err[i] = 0u;
        }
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
    SwMobileTokenCallbackV2 cb_fn = NULL;
    void *cb_user_data = NULL;
    init_token_context_v2(env, callback, &token_ctx, &cb_fn, &cb_user_data);
    if (token_ctx.jni_exception_occurred) {
        zeroize_and_free_cstr(neural_c);
        zeroize_and_free_cstr(target_c);
        zeroize_and_free_cstr(prompt_c);
        return finalize_token_call_result(env, &token_ctx, NULL);
    }

    char *raw = sw_mobile_build_or_edit_micro_app_v2(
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

    return finalize_token_call_result(env, &token_ctx, raw);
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

JNIEXPORT jboolean JNICALL
Java_design_selfware_substrate_bridge_SelfwareCoreJni_nativeCancelActive(
    JNIEnv *env,
    jclass clazz,
    jlong handle
) {
    (void)env;
    (void)clazz;
    return sw_mobile_cancel_active(handle_from_jlong(handle)) ? JNI_TRUE : JNI_FALSE;
}

JNIEXPORT jboolean JNICALL
Java_design_selfware_substrate_bridge_SelfwareCoreJni_nativeNotifyLifecycleUrgent(
    JNIEnv *env,
    jclass clazz,
    jlong handle,
    jint lifecycle_code,
    jint thermal_code
) {
    (void)env;
    (void)clazz;
    if (lifecycle_code < 0 || thermal_code < 0) {
        return JNI_FALSE;
    }
    uint8_t lc = lifecycle_code > 3 ? 3u : (uint8_t)lifecycle_code;
    uint8_t tc = thermal_code > 3 ? 3u : (uint8_t)thermal_code;
    return sw_mobile_notify_lifecycle_urgent(handle_from_jlong(handle), lc, tc)
        ? JNI_TRUE
        : JNI_FALSE;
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
    SwMobileTokenCallbackV2 cb_fn = NULL;
    void *cb_user_data = NULL;
    init_token_context_v2(env, callback, &token_ctx, &cb_fn, &cb_user_data);
    if (token_ctx.jni_exception_occurred) {
        zeroize_and_free_cstr(active_app_id_c);
        zeroize_and_free_cstr(transcript_c);
        return finalize_token_call_result(env, &token_ctx, NULL);
    }

    char *raw = sw_mobile_voice_command_v2(
        handle_from_jlong(handle),
        transcript_c,
        active_app_id_c,
        cb_fn,
        cb_user_data
    );

    zeroize_and_free_cstr(active_app_id_c);
    zeroize_and_free_cstr(transcript_c);
    return finalize_token_call_result(env, &token_ctx, raw);
}

JNIEXPORT jstring JNICALL
Java_design_selfware_substrate_bridge_SelfwareCoreJni_nativeVoiceCommandWithContext(
    JNIEnv *env,
    jclass clazz,
    jlong handle,
    jstring transcript_utf8,
    jstring active_app_id_utf8,
    jstring active_ws_id_utf8,
    jstring ux_context_json_utf8,
    jstring vision_digest_json_utf8,
    jobject callback
) {
    (void)clazz;
    if (transcript_utf8 == NULL) {
        return NULL;
    }
    char *transcript_c = jstring_to_utf8_alloc(env, transcript_utf8);
    if (transcript_c == NULL) {
        return NULL;
    }
    char *active_app_id_c = NULL;
    if (active_app_id_utf8 != NULL) {
        active_app_id_c = jstring_to_utf8_alloc(env, active_app_id_utf8);
        if (active_app_id_c == NULL) {
            zeroize_and_free_cstr(transcript_c);
            return NULL;
        }
    }
    char *active_ws_id_c = NULL;
    if (active_ws_id_utf8 != NULL) {
        active_ws_id_c = jstring_to_utf8_alloc(env, active_ws_id_utf8);
        if (active_ws_id_c == NULL) {
            zeroize_and_free_cstr(active_app_id_c);
            zeroize_and_free_cstr(transcript_c);
            return NULL;
        }
    }
    char *ux_c = NULL;
    if (ux_context_json_utf8 != NULL) {
        ux_c = jstring_to_utf8_alloc(env, ux_context_json_utf8);
        if (ux_c == NULL) {
            zeroize_and_free_cstr(active_ws_id_c);
            zeroize_and_free_cstr(active_app_id_c);
            zeroize_and_free_cstr(transcript_c);
            return NULL;
        }
    }
    char *vis_c = NULL;
    if (vision_digest_json_utf8 != NULL) {
        vis_c = jstring_to_utf8_alloc(env, vision_digest_json_utf8);
        if (vis_c == NULL) {
            zeroize_and_free_cstr(ux_c);
            zeroize_and_free_cstr(active_ws_id_c);
            zeroize_and_free_cstr(active_app_id_c);
            zeroize_and_free_cstr(transcript_c);
            return NULL;
        }
    }

    JniTokenContext token_ctx;
    SwMobileTokenCallbackV2 cb_fn = NULL;
    void *cb_user_data = NULL;
    init_token_context_v2(env, callback, &token_ctx, &cb_fn, &cb_user_data);
    if (token_ctx.jni_exception_occurred) {
        zeroize_and_free_cstr(vis_c);
        zeroize_and_free_cstr(ux_c);
        zeroize_and_free_cstr(active_ws_id_c);
        zeroize_and_free_cstr(active_app_id_c);
        zeroize_and_free_cstr(transcript_c);
        return finalize_token_call_result(env, &token_ctx, NULL);
    }

    char *raw = sw_mobile_voice_command_with_context_v2(
        handle_from_jlong(handle),
        transcript_c,
        active_app_id_c,
        active_ws_id_c,
        ux_c,
        vis_c,
        cb_fn,
        cb_user_data
    );

    zeroize_and_free_cstr(vis_c);
    zeroize_and_free_cstr(ux_c);
    zeroize_and_free_cstr(active_ws_id_c);
    zeroize_and_free_cstr(active_app_id_c);
    zeroize_and_free_cstr(transcript_c);
    return finalize_token_call_result(env, &token_ctx, raw);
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
        locale_c = jstring_to_utf8_alloc(env, locale_currency_utf8);
        if (locale_c == NULL) {
            zeroize_and_free_cstr(inst_c);
            zeroize_and_free_cstr(app_c);
            return NULL;
        }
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
        subj_c = jstring_to_utf8_alloc(env, subject_utf8);
        if (subj_c == NULL) {
            zeroize_and_free_cstr(vals_c);
            return NULL;
        }
    }
    char *win_c = NULL;
    if (window_label_utf8 != NULL) {
        win_c = jstring_to_utf8_alloc(env, window_label_utf8);
        if (win_c == NULL) {
            zeroize_and_free_cstr(subj_c);
            zeroize_and_free_cstr(vals_c);
            return NULL;
        }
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
        if (out_ptr != NULL) {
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
        ctx_c = jstring_to_utf8_alloc(env, context_utf8);
        if (ctx_c == NULL) {
            zeroize_and_free_cstr(msg_c);
            return NULL;
        }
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
        ctx_c = jstring_to_utf8_alloc(env, context_utf8);
        if (ctx_c == NULL) {
            zeroize_and_free_cstr(vk_c);
            zeroize_and_free_cstr(msg_c);
            zeroize_and_free_cstr(sig_c);
            return NULL;
        }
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
        aad_c = jstring_to_utf8_alloc(env, aad_label_utf8);
        if (aad_c == NULL) {
            zeroize_and_free_cstr(plain_c);
            return NULL;
        }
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
        ? jstring_to_utf8_alloc(env, device_service_map_json_or_null)
        : NULL;
    if (device_service_map_json_or_null != NULL && map_c == NULL) {
        return NULL;
    }
    char *app_c = app_id_or_null != NULL
        ? jstring_to_utf8_alloc(env, app_id_or_null)
        : NULL;
    if (app_id_or_null != NULL && app_c == NULL) {
        zeroize_and_free_cstr(map_c);
        return NULL;
    }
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

JNIEXPORT jstring JNICALL
Java_design_selfware_substrate_bridge_SelfwareCoreJni_nativeListDefaultAppScaffoldsJson(
    JNIEnv *env,
    jclass clazz,
    jlong handle
) {
    (void)clazz;
    char *raw = sw_mobile_list_default_app_scaffolds_json(handle_from_jlong(handle));
    return take_rust_json_to_jstring(env, raw);
}

JNIEXPORT jstring JNICALL
Java_design_selfware_substrate_bridge_SelfwareCoreJni_nativeInstallDefaultAppScaffoldJson(
    JNIEnv *env,
    jclass clazz,
    jlong handle,
    jstring scaffold_id_utf8,
    jboolean seed_demo_data
) {
    (void)clazz;
    char *id_c = jstring_dup_utf8(env, scaffold_id_utf8);
    if (id_c == NULL) {
        return NULL;
    }
    char *raw = sw_mobile_install_default_app_scaffold_json(
        handle_from_jlong(handle),
        id_c,
        seed_demo_data == JNI_TRUE
    );
    zeroize_and_free_cstr(id_c);
    return take_rust_json_to_jstring(env, raw);
}

JNIEXPORT jstring JNICALL
Java_design_selfware_substrate_bridge_SelfwareCoreJni_nativeEvolveDefaultAppPathwayJson(
    JNIEnv *env,
    jclass clazz,
    jlong handle,
    jstring scaffold_id_utf8,
    jstring pathway_id_utf8
) {
    (void)clazz;
    char *id_c = jstring_dup_utf8(env, scaffold_id_utf8);
    if (id_c == NULL) {
        return NULL;
    }
    char *pw_c = jstring_dup_utf8(env, pathway_id_utf8);
    if (pw_c == NULL) {
        zeroize_and_free_cstr(id_c);
        return NULL;
    }
    char *raw = sw_mobile_evolve_default_app_pathway_json(
        handle_from_jlong(handle),
        id_c,
        pw_c
    );
    zeroize_and_free_cstr(pw_c);
    zeroize_and_free_cstr(id_c);
    return take_rust_json_to_jstring(env, raw);
}

JNIEXPORT jstring JNICALL
Java_design_selfware_substrate_bridge_SelfwareCoreJni_nativeEditMicroAppDirectJson(
    JNIEnv *env,
    jclass clazz,
    jlong handle,
    jstring app_id_utf8,
    jstring patch_json_utf8
) {
    (void)clazz;
    char *id_c = jstring_dup_utf8(env, app_id_utf8);
    if (id_c == NULL) {
        return NULL;
    }
    char *patch_c = jstring_dup_utf8(env, patch_json_utf8);
    if (patch_c == NULL) {
        zeroize_and_free_cstr(id_c);
        return NULL;
    }
    char *raw = sw_mobile_edit_micro_app_direct_json(
        handle_from_jlong(handle),
        id_c,
        patch_c
    );
    zeroize_and_free_cstr(patch_c);
    zeroize_and_free_cstr(id_c);
    return take_rust_json_to_jstring(env, raw);
}

JNIEXPORT jstring JNICALL
Java_design_selfware_substrate_bridge_SelfwareCoreJni_nativeBenchmarkLiveInferenceJson(
    JNIEnv *env,
    jclass clazz,
    jlong handle,
    jstring kv_precision_utf8,
    jint num_tokens
) {
    (void)clazz;
    char *kv_c = kv_precision_utf8 != NULL ? jstring_to_utf8_alloc(env, kv_precision_utf8) : NULL;
    if (kv_precision_utf8 != NULL && kv_c == NULL) {
        return NULL;
    }
    uint32_t toks = num_tokens > 0 ? (uint32_t)num_tokens : 512u;
    char *raw = sw_mobile_benchmark_live_inference_json(
        handle_from_jlong(handle),
        kv_c,
        toks
    );
    if (kv_c != NULL) {
        zeroize_and_free_cstr(kv_c);
    }
    return take_rust_json_to_jstring(env, raw);
}

JNIEXPORT jstring JNICALL
Java_design_selfware_substrate_bridge_SelfwareCoreJni_nativeRunVerifiedDeviceProbeJson(
    JNIEnv *env,
    jclass clazz,
    jlong handle,
    jstring host_sensor_json_or_null
) {
    (void)clazz;
    char *sensor_c = host_sensor_json_or_null != NULL
        ? jstring_to_utf8_alloc(env, host_sensor_json_or_null)
        : NULL;
    if (host_sensor_json_or_null != NULL && sensor_c == NULL) {
        return NULL;
    }
    char *raw = sw_mobile_run_verified_device_probe_json(
        handle_from_jlong(handle),
        sensor_c
    );
    if (sensor_c != NULL) {
        zeroize_and_free_cstr(sensor_c);
    }
    return take_rust_json_to_jstring(env, raw);
}

JNIEXPORT jstring JNICALL
Java_design_selfware_substrate_bridge_SelfwareCoreJni_nativeQueryVaultRecordsJson(
    JNIEnv *env,
    jclass clazz,
    jlong handle,
    jstring request_json
) {
    (void)clazz;
    char *req_c = jstring_dup_utf8(env, request_json);
    char *raw = sw_mobile_query_vault_records_json(handle_from_jlong(handle), req_c);
    if (req_c != NULL) zeroize_and_free_cstr(req_c);
    return take_rust_json_to_jstring(env, raw);
}

JNIEXPORT jstring JNICALL
Java_design_selfware_substrate_bridge_SelfwareCoreJni_nativeLocalTriggersJson(
    JNIEnv *env,
    jclass clazz,
    jlong handle,
    jstring request_json
) {
    (void)clazz;
    char *req_c = jstring_dup_utf8(env, request_json);
    char *raw = sw_mobile_local_triggers_json(handle_from_jlong(handle), req_c);
    if (req_c != NULL) zeroize_and_free_cstr(req_c);
    return take_rust_json_to_jstring(env, raw);
}

JNIEXPORT jstring JNICALL
Java_design_selfware_substrate_bridge_SelfwareCoreJni_nativeConfirmExportEncryptedBackupJson(
    JNIEnv *env,
    jclass clazz,
    jlong handle,
    jstring request_json,
    jstring proof_json
) {
    (void)clazz;
    char *req_c = jstring_dup_utf8(env, request_json);
    char *proof_c = jstring_dup_utf8(env, proof_json);
    char *raw = sw_mobile_confirm_export_encrypted_backup_json(handle_from_jlong(handle), req_c, proof_c);
    if (req_c != NULL) zeroize_and_free_cstr(req_c);
    if (proof_c != NULL) zeroize_and_free_cstr(proof_c);
    return take_rust_json_to_jstring(env, raw);
}

JNIEXPORT jstring JNICALL
Java_design_selfware_substrate_bridge_SelfwareCoreJni_nativeUserPrefsJson(
    JNIEnv *env,
    jclass clazz,
    jlong handle,
    jstring request_json
) {
    (void)clazz;
    char *req_c = jstring_dup_utf8(env, request_json);
    char *raw = sw_mobile_user_prefs_json(handle_from_jlong(handle), req_c);
    if (req_c != NULL) zeroize_and_free_cstr(req_c);
    return take_rust_json_to_jstring(env, raw);
}

JNIEXPORT jstring JNICALL
Java_design_selfware_substrate_bridge_SelfwareCoreJni_nativePqSplitShamirJson(
    JNIEnv *env,
    jclass clazz,
    jlong handle,
    jint threshold_m,
    jint total_n
) {
    (void)clazz;
    char *raw = sw_mobile_pq_split_shamir_json(
        handle_from_jlong(handle),
        (uint8_t)threshold_m,
        (uint8_t)total_n
    );
    return take_rust_json_to_jstring(env, raw);
}

JNIEXPORT jstring JNICALL
Java_design_selfware_substrate_bridge_SelfwareCoreJni_nativePqDecodeShamirShareJson(
    JNIEnv *env,
    jclass clazz,
    jstring share_utf8
) {
    (void)clazz;
    char *sh_c = jstring_dup_utf8(env, share_utf8);
    char *raw = sw_mobile_pq_decode_shamir_share_json(sh_c);
    if (sh_c != NULL) zeroize_and_free_cstr(sh_c);
    return take_rust_json_to_jstring(env, raw);
}

JNIEXPORT jstring JNICALL
Java_design_selfware_substrate_bridge_SelfwareCoreJni_nativePqReconstructShamirJson(
    JNIEnv *env,
    jclass clazz,
    jlong handle,
    jstring shares_json_array,
    jboolean persist_to_vault
) {
    (void)clazz;
    char *arr_c = jstring_dup_utf8(env, shares_json_array);
    char *raw = sw_mobile_pq_reconstruct_shamir_json(
        handle_from_jlong(handle),
        arr_c,
        persist_to_vault == JNI_TRUE
    );
    if (arr_c != NULL) zeroize_and_free_cstr(arr_c);
    return take_rust_json_to_jstring(env, raw);
}

JNIEXPORT jstring JNICALL
Java_design_selfware_substrate_bridge_SelfwareCoreJni_nativeWorkspaceVerifyPqChainJson(
    JNIEnv *env,
    jclass clazz,
    jlong handle,
    jstring workspace_id
) {
    (void)clazz;
    char *ws_c = jstring_dup_utf8(env, workspace_id);
    char *raw = sw_mobile_workspace_verify_pq_chain_json(handle_from_jlong(handle), ws_c);
    if (ws_c != NULL) zeroize_and_free_cstr(ws_c);
    return take_rust_json_to_jstring(env, raw);
}

JNIEXPORT jstring JNICALL
Java_design_selfware_substrate_bridge_SelfwareCoreJni_nativeConfirmBiometricIntentJson(
    JNIEnv *env,
    jclass clazz,
    jlong handle,
    jstring nonce_utf8,
    jstring selected_option_utf8,
    jstring proof_json_utf8
) {
    (void)clazz;
    char *nonce_c = nonce_utf8 != NULL ? jstring_to_utf8_alloc(env, nonce_utf8) : NULL;
    if (nonce_utf8 != NULL && nonce_c == NULL) {
        return NULL;
    }
    char *opt_c = selected_option_utf8 != NULL ? jstring_to_utf8_alloc(env, selected_option_utf8) : NULL;
    if (selected_option_utf8 != NULL && opt_c == NULL) {
        zeroize_and_free_cstr(nonce_c);
        return NULL;
    }
    char *proof_c = proof_json_utf8 != NULL ? jstring_to_utf8_alloc(env, proof_json_utf8) : NULL;
    if (proof_json_utf8 != NULL && proof_c == NULL) {
        zeroize_and_free_cstr(opt_c);
        zeroize_and_free_cstr(nonce_c);
        return NULL;
    }
    char *raw = sw_mobile_confirm_biometric_intent_json(
        handle_from_jlong(handle),
        nonce_c,
        opt_c,
        proof_c
    );
    if (nonce_c != NULL) zeroize_and_free_cstr(nonce_c);
    if (opt_c != NULL) zeroize_and_free_cstr(opt_c);
    if (proof_c != NULL) zeroize_and_free_cstr(proof_c);
    return take_rust_json_to_jstring(env, raw);
}

JNIEXPORT jstring JNICALL
Java_design_selfware_substrate_bridge_SelfwareCoreJni_nativeRollbackChainSnapshotJson(
    JNIEnv *env,
    jclass clazz,
    jlong handle,
    jstring snapshot_id_utf8
) {
    (void)clazz;
    char *snap_c = jstring_dup_utf8(env, snapshot_id_utf8);
    char *raw = sw_mobile_rollback_chain_snapshot_json(handle_from_jlong(handle), snap_c);
    if (snap_c != NULL) zeroize_and_free_cstr(snap_c);
    return take_rust_json_to_jstring(env, raw);
}

JNIEXPORT jstring JNICALL
Java_design_selfware_substrate_bridge_SelfwareCoreJni_nativeInvisibleForcesScanJson(
    JNIEnv *env,
    jclass clazz,
    jlong handle,
    jstring request_json_utf8
) {
    (void)clazz;
    char *req_c = request_json_utf8 != NULL ? jstring_dup_utf8(env, request_json_utf8) : NULL;
    if (request_json_utf8 != NULL && req_c == NULL) {
        return NULL;
    }
    char *raw = sw_mobile_invisible_forces_scan_json(handle_from_jlong(handle), req_c);
    zeroize_and_free_cstr(req_c);
    return take_rust_json_to_jstring(env, raw);
}

JNIEXPORT jstring JNICALL
Java_design_selfware_substrate_bridge_SelfwareCoreJni_nativeSmartCoachTurnJson(
    JNIEnv *env,
    jclass clazz,
    jlong handle,
    jstring request_json_utf8
) {
    (void)clazz;
    char *req_c = request_json_utf8 != NULL ? jstring_dup_utf8(env, request_json_utf8) : NULL;
    if (request_json_utf8 != NULL && req_c == NULL) {
        return NULL;
    }
    char *raw = sw_mobile_smart_coach_turn_json(handle_from_jlong(handle), req_c);
    zeroize_and_free_cstr(req_c);
    return take_rust_json_to_jstring(env, raw);
}

JNIEXPORT jstring JNICALL
Java_design_selfware_substrate_bridge_SelfwareCoreJni_nativeSmartCoachUndoJson(
    JNIEnv *env,
    jclass clazz,
    jlong handle,
    jstring action_id_utf8
) {
    (void)clazz;
    char *action_c = action_id_utf8 != NULL ? jstring_dup_utf8(env, action_id_utf8) : NULL;
    if (action_id_utf8 != NULL && action_c == NULL) {
        return NULL;
    }
    char *raw = sw_mobile_smart_coach_undo_json(handle_from_jlong(handle), action_c);
    zeroize_and_free_cstr(action_c);
    return take_rust_json_to_jstring(env, raw);
}

/* Clamped formatted append helper preventing `cap - *pos` underflow on truncation (`AN-8` / Concurrent #29). */
static void append_snprintf_clamped(char *buf, size_t cap, size_t *pos, const char *fmt, ...) {
    if (buf == NULL || pos == NULL || fmt == NULL || cap == 0u || *pos >= cap - 1u) {
        if (buf != NULL && cap > 0u) {
            buf[cap - 1u] = '\0';
        }
        return;
    }
    size_t rem = cap - *pos;
    va_list args;
    va_start(args, fmt);
    int n = vsnprintf(buf + *pos, rem, fmt, args);
    va_end(args);
    if (n <= 0) {
        buf[*pos] = '\0';
        return;
    }
    if ((size_t)n >= rem) {
        *pos = cap - 1u;
        buf[*pos] = '\0';
    } else {
        *pos += (size_t)n;
    }
}

/* RFC 8259 JSON string content escaper escaping `"`, `\`, and ALL control chars `< 0x20` (`AN-8` / Concurrent #29). */
static void append_json_escaped(char *buf, size_t cap, size_t *pos, const char *s) {
    if (buf == NULL || pos == NULL || s == NULL || cap == 0u || *pos >= cap - 1u) {
        return;
    }
    static const char kHexDigits[16] = {
        '0', '1', '2', '3', '4', '5', '6', '7',
        '8', '9', 'a', 'b', 'c', 'd', 'e', 'f'
    };
    for (const unsigned char *p = (const unsigned char *)s; *p != '\0'; ++p) {
        unsigned char c = *p;
        if (c == '"' || c == '\\') {
            if (*pos + 2u >= cap) break;
            buf[(*pos)++] = '\\';
            buf[(*pos)++] = (char)c;
        } else if (c == '\b') {
            if (*pos + 2u >= cap) break;
            buf[(*pos)++] = '\\';
            buf[(*pos)++] = 'b';
        } else if (c == '\f') {
            if (*pos + 2u >= cap) break;
            buf[(*pos)++] = '\\';
            buf[(*pos)++] = 'f';
        } else if (c == '\n') {
            if (*pos + 2u >= cap) break;
            buf[(*pos)++] = '\\';
            buf[(*pos)++] = 'n';
        } else if (c == '\r') {
            if (*pos + 2u >= cap) break;
            buf[(*pos)++] = '\\';
            buf[(*pos)++] = 'r';
        } else if (c == '\t') {
            if (*pos + 2u >= cap) break;
            buf[(*pos)++] = '\\';
            buf[(*pos)++] = 't';
        } else if (c < 0x20u) {
            if (*pos + 6u >= cap) break;
            buf[(*pos)++] = '\\';
            buf[(*pos)++] = 'u';
            buf[(*pos)++] = '0';
            buf[(*pos)++] = '0';
            buf[(*pos)++] = kHexDigits[(c >> 4) & 0x0Fu];
            buf[(*pos)++] = kHexDigits[c & 0x0Fu];
        } else if (c < 0x7Fu) {
            if (*pos + 1u >= cap) break;
            buf[(*pos)++] = (char)c;
        } else {
            if (*pos + 1u >= cap) break;
            buf[(*pos)++] = ' ';
        }
    }
    buf[*pos] = '\0';
}

/* Live OpenCL 1024f vector-add GPU compute smoke via dlopen (zero compile-time OpenCL SDK dep). */
JNIEXPORT jstring JNICALL
Java_design_selfware_substrate_bridge_SelfwareCoreJni_nativeRunOpenClComputeSmokeJson(
    JNIEnv *env,
    jclass clazz
) {
    (void)clazz;
    static const char *kClLibs[] = {
        "libOpenCL.so",
        "/vendor/lib64/libOpenCL.so",
        "libOpenCL-pixel.so"
    };
    const char *loaded_lib = NULL;
    void *lib = NULL;
    for (size_t i = 0; i < sizeof(kClLibs) / sizeof(kClLibs[0]); ++i) {
        void *h = dlopen(kClLibs[i], RTLD_NOW | RTLD_LOCAL);
        if (h != NULL) {
            lib = h;
            loaded_lib = kClLibs[i];
            break;
        }
    }
    if (!lib) {
        return new_jstring_from_utf8(
            env,
            "{\"ok\":true,\"available\":false,\"passed\":false,\"reason\":\"no OpenCL library loaded\"}"
        );
    }

    typedef int32_t cl_int;
    typedef uint32_t cl_uint;
    typedef uint64_t cl_bitfield;
    typedef void *cl_platform_id;
    typedef void *cl_device_id;
    typedef void *cl_context;
    typedef void *cl_command_queue;
    typedef void *cl_mem;
    typedef void *cl_program;
    typedef void *cl_kernel;

    typedef cl_int (*FnGetPlatformIDs)(cl_uint, cl_platform_id *, cl_uint *);
    typedef cl_int (*FnGetPlatformInfo)(cl_platform_id, cl_uint, size_t, void *, size_t *);
    typedef cl_int (*FnGetDeviceIDs)(cl_platform_id, cl_bitfield, cl_uint, cl_device_id *, cl_uint *);
    typedef cl_int (*FnGetDeviceInfo)(cl_device_id, cl_uint, size_t, void *, size_t *);
    typedef cl_context (*FnCreateContext)(const intptr_t *, cl_uint, const cl_device_id *, void *, void *, cl_int *);
    typedef cl_command_queue (*FnCreateCommandQueue)(cl_context, cl_device_id, cl_bitfield, cl_int *);
    typedef cl_mem (*FnCreateBuffer)(cl_context, cl_bitfield, size_t, void *, cl_int *);
    typedef cl_program (*FnCreateProgramWithSource)(cl_context, cl_uint, const char **, const size_t *, cl_int *);
    typedef cl_int (*FnBuildProgram)(cl_program, cl_uint, const cl_device_id *, const char *, void *, void *);
    typedef cl_kernel (*FnCreateKernel)(cl_program, const char *, cl_int *);
    typedef cl_int (*FnSetKernelArg)(cl_kernel, cl_uint, size_t, const void *);
    typedef cl_int (*FnEnqueueNDRange)(cl_command_queue, cl_kernel, cl_uint, const size_t *, const size_t *, const size_t *, cl_uint, const void *, void *);
    typedef cl_int (*FnEnqueueReadBuffer)(cl_command_queue, cl_mem, cl_uint, size_t, size_t, void *, cl_uint, const void *, void *);
    typedef cl_int (*FnFinish)(cl_command_queue);
    typedef cl_int (*FnReleaseObj)(void *);

    FnGetPlatformIDs pGetPlatforms = (FnGetPlatformIDs)dlsym(lib, "clGetPlatformIDs");
    FnGetPlatformInfo pGetPlatformInfo = (FnGetPlatformInfo)dlsym(lib, "clGetPlatformInfo");
    FnGetDeviceIDs pGetDevices = (FnGetDeviceIDs)dlsym(lib, "clGetDeviceIDs");
    FnGetDeviceInfo pGetDeviceInfo = (FnGetDeviceInfo)dlsym(lib, "clGetDeviceInfo");
    FnCreateContext pCreateContext = (FnCreateContext)dlsym(lib, "clCreateContext");
    FnCreateCommandQueue pCreateQueue = (FnCreateCommandQueue)dlsym(lib, "clCreateCommandQueue");
    FnCreateBuffer pCreateBuffer = (FnCreateBuffer)dlsym(lib, "clCreateBuffer");
    FnCreateProgramWithSource pCreateProgram = (FnCreateProgramWithSource)dlsym(lib, "clCreateProgramWithSource");
    FnBuildProgram pBuildProgram = (FnBuildProgram)dlsym(lib, "clBuildProgram");
    FnCreateKernel pCreateKernel = (FnCreateKernel)dlsym(lib, "clCreateKernel");
    FnSetKernelArg pSetKernelArg = (FnSetKernelArg)dlsym(lib, "clSetKernelArg");
    FnEnqueueNDRange pEnqueueND = (FnEnqueueNDRange)dlsym(lib, "clEnqueueNDRangeKernel");
    FnEnqueueReadBuffer pReadBuf = (FnEnqueueReadBuffer)dlsym(lib, "clEnqueueReadBuffer");
    FnFinish pFinish = (FnFinish)dlsym(lib, "clFinish");
    FnReleaseObj pRelKernel = (FnReleaseObj)dlsym(lib, "clReleaseKernel");
    FnReleaseObj pRelProg = (FnReleaseObj)dlsym(lib, "clReleaseProgram");
    FnReleaseObj pRelMem = (FnReleaseObj)dlsym(lib, "clReleaseMemObject");
    FnReleaseObj pRelQueue = (FnReleaseObj)dlsym(lib, "clReleaseCommandQueue");
    FnReleaseObj pRelCtx = (FnReleaseObj)dlsym(lib, "clReleaseContext");

    char out[2048];
    memset(out, 0, sizeof(out));
    if (!pGetPlatforms || !pGetDevices || !pCreateContext || !pCreateQueue ||
        !pCreateBuffer || !pCreateProgram || !pBuildProgram || !pCreateKernel ||
        !pSetKernelArg || !pEnqueueND || !pReadBuf || !pFinish) {
        size_t pos = 0u;
        append_snprintf_clamped(out, sizeof(out), &pos, "{\"ok\":true,\"available\":false,\"passed\":false,\"library\":\"");
        append_json_escaped(out, sizeof(out), &pos, loaded_lib);
        append_snprintf_clamped(out, sizeof(out), &pos, "\",\"reason\":\"missing OpenCL 1.2 entry points\"}");
        jstring res = new_jstring_from_utf8(env, out);
        zeroize_bytes_volatile(out, sizeof(out));
        return res;
    }

    cl_platform_id plat = NULL;
    cl_uint nplat = 0;
    if (pGetPlatforms(1, &plat, &nplat) != 0 || nplat == 0 || !plat) {
        size_t pos = 0u;
        append_snprintf_clamped(out, sizeof(out), &pos, "{\"ok\":true,\"available\":false,\"passed\":false,\"library\":\"");
        append_json_escaped(out, sizeof(out), &pos, loaded_lib);
        append_snprintf_clamped(out, sizeof(out), &pos, "\",\"reason\":\"no OpenCL platforms\"}");
        jstring res = new_jstring_from_utf8(env, out);
        zeroize_bytes_volatile(out, sizeof(out));
        return res;
    }

    char plat_name[128] = "unknown";
    if (pGetPlatformInfo) {
        pGetPlatformInfo(plat, 0x0902u /* CL_PLATFORM_NAME */, sizeof(plat_name) - 1, plat_name, NULL);
        plat_name[sizeof(plat_name) - 1] = '\0';
    }

    cl_device_id dev = NULL;
    cl_uint ndev = 0;
    /* Try CL_DEVICE_TYPE_GPU (1<<2 = 4), fallback CL_DEVICE_TYPE_ALL (0xFFFFFFFF) */
    if (pGetDevices(plat, 4ull, 1, &dev, &ndev) != 0 || ndev == 0 || !dev) {
        if (pGetDevices(plat, 0xFFFFFFFFull, 1, &dev, &ndev) != 0 || ndev == 0 || !dev) {
            size_t pos = 0u;
            append_snprintf_clamped(out, sizeof(out), &pos, "{\"ok\":true,\"available\":false,\"passed\":false,\"library\":\"");
            append_json_escaped(out, sizeof(out), &pos, loaded_lib);
            append_snprintf_clamped(out, sizeof(out), &pos, "\",\"reason\":\"no OpenCL devices\"}");
            jstring res = new_jstring_from_utf8(env, out);
            zeroize_bytes_volatile(out, sizeof(out));
            return res;
        }
    }

    char dev_name[128] = "unknown";
    if (pGetDeviceInfo) {
        pGetDeviceInfo(dev, 0x102Bu /* CL_DEVICE_NAME */, sizeof(dev_name) - 1, dev_name, NULL);
        dev_name[sizeof(dev_name) - 1] = '\0';
    }

    struct timeval tv0, tv1;
    gettimeofday(&tv0, NULL);

    cl_int err = 0;
    cl_context ctx = pCreateContext(NULL, 1, &dev, NULL, NULL, &err);
    cl_command_queue q = (ctx && err == 0) ? pCreateQueue(ctx, dev, 0, &err) : NULL;

    enum { N_ELEMS = 1024 };
    float a[N_ELEMS], b[N_ELEMS], c[N_ELEMS];
    for (int i = 0; i < N_ELEMS; ++i) {
        a[i] = (float)i * 0.5f + 1.25f;
        b[i] = (float)(N_ELEMS - i) * 0.25f - 0.75f;
        c[i] = 0.0f;
    }

    /* CL_MEM_READ_ONLY (4) | CL_MEM_COPY_HOST_PTR (32) = 36; CL_MEM_WRITE_ONLY = 2 */
    cl_mem buf_a = (q && err == 0) ? pCreateBuffer(ctx, 36ull, sizeof(a), a, &err) : NULL;
    cl_mem buf_b = (buf_a && err == 0) ? pCreateBuffer(ctx, 36ull, sizeof(b), b, &err) : NULL;
    cl_mem buf_c = (buf_b && err == 0) ? pCreateBuffer(ctx, 2ull, sizeof(c), NULL, &err) : NULL;

    const char *src =
        "__kernel void sw_add(__global const float* a, __global const float* b, __global float* o) {"
        "  int i = get_global_id(0);"
        "  if (i < 1024) { o[i] = a[i] + b[i]; }"
        "}";
    cl_program prog = (buf_c && err == 0) ? pCreateProgram(ctx, 1, &src, NULL, &err) : NULL;
    if (prog && err == 0) {
        err = pBuildProgram(prog, 1, &dev, NULL, NULL, NULL);
    }
    cl_kernel kern = (prog && err == 0) ? pCreateKernel(prog, "sw_add", &err) : NULL;
    if (kern && err == 0) {
        err |= pSetKernelArg(kern, 0, sizeof(cl_mem), &buf_a);
        err |= pSetKernelArg(kern, 1, sizeof(cl_mem), &buf_b);
        err |= pSetKernelArg(kern, 2, sizeof(cl_mem), &buf_c);
        size_t gsize = (size_t)N_ELEMS;
        if (err == 0) {
            err = pEnqueueND(q, kern, 1, NULL, &gsize, NULL, 0, NULL, NULL);
        }
        if (err == 0) {
            err = pFinish(q);
        }
        if (err == 0) {
            err = pReadBuf(q, buf_c, 1u /* CL_TRUE */, 0, sizeof(c), c, 0, NULL, NULL);
        }
    }

    gettimeofday(&tv1, NULL);
    double elapsed_ms = ((double)(tv1.tv_sec - tv0.tv_sec) * 1000.0) +
                        ((double)(tv1.tv_usec - tv0.tv_usec) / 1000.0);

    float max_err = 0.0f;
    if (err == 0) {
        for (int i = 0; i < N_ELEMS; ++i) {
            float diff = c[i] - (a[i] + b[i]);
            if (diff < 0.0f) diff = -diff;
            if (diff > max_err) max_err = diff;
        }
    }
    bool passed = (err == 0) && (max_err < 1e-5f);

    if (kern && pRelKernel) pRelKernel(kern);
    if (prog && pRelProg) pRelProg(prog);
    if (buf_c && pRelMem) pRelMem(buf_c);
    if (buf_b && pRelMem) pRelMem(buf_b);
    if (buf_a && pRelMem) pRelMem(buf_a);
    if (q && pRelQueue) pRelQueue(q);
    if (ctx && pRelCtx) pRelCtx(ctx);

    size_t pos = 0u;
    append_snprintf_clamped(
        out, sizeof(out), &pos,
        "{\"ok\":true,\"available\":true,\"passed\":%s,\"cl_err\":%d,\"elements\":%d,"
        "\"elapsed_ms\":%.2f,\"max_abs_err\":%.6f,\"library\":\"",
        passed ? "true" : "false", (int)err, (int)N_ELEMS, elapsed_ms, (double)max_err
    );
    append_json_escaped(out, sizeof(out), &pos, loaded_lib);
    append_snprintf_clamped(out, sizeof(out), &pos, "\",\"platform_name\":\"");
    append_json_escaped(out, sizeof(out), &pos, plat_name);
    append_snprintf_clamped(out, sizeof(out), &pos, "\",\"device_name\":\"");
    append_json_escaped(out, sizeof(out), &pos, dev_name);
    append_snprintf_clamped(out, sizeof(out), &pos, "\"}");
    jstring smoke_res = new_jstring_from_utf8(env, out);
    zeroize_bytes_volatile(out, sizeof(out));
    return smoke_res;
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

/* --- Live Hardware, CPU ISA, Vulkan, NNAPI & Dynamic Library Probe --- */

/* Minimal Vulkan ABI struct definitions to query physical GPU cleanly via dlsym without headers */
typedef int32_t SwVkResult;
typedef uint32_t SwVkFlags;
typedef void *SwVkInstance;
typedef void *SwVkPhysicalDevice;
typedef struct {
    uint32_t sType;
    const void *pNext;
    const char *pApplicationName;
    uint32_t applicationVersion;
    const char *pEngineName;
    uint32_t engineVersion;
    uint32_t apiVersion;
} SwVkApplicationInfo;
typedef struct {
    uint32_t sType;
    const void *pNext;
    SwVkFlags flags;
    const SwVkApplicationInfo *pApplicationInfo;
    uint32_t enabledLayerCount;
    const char *const *ppEnabledLayerNames;
    uint32_t enabledExtensionCount;
    const char *const *ppEnabledExtensionNames;
} SwVkInstanceCreateInfo;
typedef struct {
    uint32_t apiVersion;
    uint32_t driverVersion;
    uint32_t vendorID;
    uint32_t deviceID;
    uint32_t deviceType;
    char deviceName[256];
    uint8_t pipelineCacheUUID[16];
    uint8_t pad[1024]; /* covers VkPhysicalDeviceLimits + SparseProperties safely */
} SwVkPhysicalDeviceProperties;
typedef struct {
    char extensionName[256];
    uint32_t specVersion;
} SwVkExtensionProperties;
typedef struct {
    uint32_t sType;
    void *pNext;
    uint32_t subgroupSize;
    uint32_t supportedStages;
    uint32_t supportedOperations;
    uint32_t quadOperationsInAllStages;
} SwVkSubgroupProperties;
typedef struct {
    uint32_t sType;
    void *pNext;
    SwVkPhysicalDeviceProperties properties;
} SwVkPhysicalDeviceProperties2;
typedef struct {
    uint32_t propertyFlags;
    uint32_t heapIndex;
} SwVkMemoryType;
typedef struct {
    uint64_t size;
    uint32_t flags;
    uint32_t pad;
} SwVkMemoryHeap;
typedef struct {
    uint32_t memoryTypeCount;
    SwVkMemoryType memoryTypes[32];
    uint32_t memoryHeapCount;
    SwVkMemoryHeap memoryHeaps[16];
} SwVkPhysicalDeviceMemoryProperties;

JNIEXPORT jstring JNICALL
Java_design_selfware_substrate_bridge_SelfwareCoreJni_nativeProbeRuntimeLibrariesJson(
    JNIEnv *env,
    jclass clazz
) {
    (void)clazz;
    static const char *kLibs[] = {
        "libselfware_mobile.so",
        "libvulkan.so",
        "libneuralnetworks.so",
        "libOpenCL.so",
        "/vendor/lib64/libOpenCL.so",
        "libOpenCL-pixel.so",
        "libQnnHtp.so",
        "libQnnSystem.so",
        "libcdsprpc.so",
        "libadsprpc.so",
        "libedgetpu_dba.so",
        "libGLESv3.so",
        "libEGL.so",
        "libaaudio.so",
        "libcamera2ndk.so",
        "libmediandk.so",
        "libjnigraphics.so",
        "libandroid.so"
    };
    const size_t nlibs = sizeof(kLibs) / sizeof(kLibs[0]);
    const size_t cap = 32768;
    char *out = (char *)calloc(1, cap);
    if (!out) return NULL;
    size_t pos = 0;

    long page_size = sysconf(_SC_PAGESIZE);
    unsigned long hwcap = 0;
    unsigned long hwcap2 = 0;
#if defined(__linux__) && defined(__aarch64__)
    hwcap = getauxval(AT_HWCAP);
    hwcap2 = getauxval(AT_HWCAP2);
#endif

    /* ARM64 HWCAP bit masks from Linux arch/arm64/include/uapi/asm/hwcap.h */
    bool has_asimd   = (hwcap & (1UL << 1)) != 0;
    bool has_aes     = (hwcap & (1UL << 3)) != 0;
    bool has_sha2    = (hwcap & (1UL << 6)) != 0;
    bool has_fp16    = (hwcap & (1UL << 10)) != 0; /* ASIMDHP */
    bool has_sha3    = (hwcap & (1UL << 17)) != 0;
    bool has_dotprod = (hwcap & (1UL << 20)) != 0; /* ASIMDDP */
    bool has_sve     = (hwcap & (1UL << 22)) != 0;
    bool has_fp16fml = (hwcap & (1UL << 24)) != 0; /* ASIMDFHM */
    bool has_sve2    = (hwcap2 & (1UL << 1)) != 0;
    bool has_i8mm    = (hwcap2 & (1UL << 13)) != 0;
    bool has_bf16    = (hwcap2 & (1UL << 14)) != 0;
    bool has_sme     = (hwcap2 & (1UL << 23)) != 0;

    append_snprintf_clamped(
        out, cap, &pos,
        "{\"page_size_bytes\":%ld,\"hwcap_hex\":\"0x%lx\",\"hwcap2_hex\":\"0x%lx\","
        "\"arm64_isa\":{\"asimd\":%s,\"fp16\":%s,\"dotprod\":%s,\"fp16_fml\":%s,"
        "\"i8mm\":%s,\"bf16\":%s,\"sve\":%s,\"sve2\":%s,\"sme\":%s,"
        "\"aes\":%s,\"sha2\":%s,\"sha3\":%s},\"libraries\":{",
        page_size, hwcap, hwcap2,
        has_asimd ? "true" : "false",
        has_fp16 ? "true" : "false",
        has_dotprod ? "true" : "false",
        has_fp16fml ? "true" : "false",
        has_i8mm ? "true" : "false",
        has_bf16 ? "true" : "false",
        has_sve ? "true" : "false",
        has_sve2 ? "true" : "false",
        has_sme ? "true" : "false",
        has_aes ? "true" : "false",
        has_sha2 ? "true" : "false",
        has_sha3 ? "true" : "false"
    );

    uint32_t vk_instance_ver = 0;
    uint32_t vk_dev_api_ver = 0;
    uint32_t vk_vendor_id = 0;
    uint32_t vk_driver_ver = 0;
    uint32_t vk_dev_type = 0;
    uint32_t vk_subgroup_size = 0;
    uint32_t vk_ext_count = 0;
    uint64_t vk_device_local_mb = 0;
    bool vk_ext_fp16_int8 = false;
    bool vk_ext_16bit_storage = false;
    bool vk_ext_8bit_storage = false;
    bool vk_ext_int_dotprod = false;
    bool vk_ext_coop_matrix = false;
    bool vk_ext_subgroup_ext = false;
    char vk_dev_name[256] = {0};
    int64_t nnapi_feature_level = -1;
    uint32_t opencl_platforms = 0;

    for (size_t i = 0; i < nlibs; ++i) {
        if (i > 0) append_snprintf_clamped(out, cap, &pos, ",");
        void *already = dlopen(kLibs[i], RTLD_NOLOAD | RTLD_LOCAL);
        void *h = already ? already : dlopen(kLibs[i], RTLD_NOW | RTLD_LOCAL);
        const char *err = h ? NULL : dlerror();

        append_snprintf_clamped(out, cap, &pos, "\"");
        append_json_escaped(out, cap, &pos, kLibs[i]);
        append_snprintf_clamped(out, cap, &pos, "\":{\"loaded\":%s", h ? "true" : "false");
        if (!h && err) {
            append_snprintf_clamped(out, cap, &pos, ",\"error\":\"");
            append_json_escaped(out, cap, &pos, err);
            append_snprintf_clamped(out, cap, &pos, "\"");
        }
        append_snprintf_clamped(out, cap, &pos, "}");

        if (h && strcmp(kLibs[i], "libvulkan.so") == 0) {
            typedef SwVkResult (*FnEnumVer)(uint32_t *);
            typedef SwVkResult (*FnCreateInst)(const SwVkInstanceCreateInfo *, const void *, SwVkInstance *);
            typedef void (*FnDestroyInst)(SwVkInstance, const void *);
            typedef SwVkResult (*FnEnumPhys)(SwVkInstance, uint32_t *, SwVkPhysicalDevice *);
            typedef void (*FnGetProps)(SwVkPhysicalDevice, SwVkPhysicalDeviceProperties *);
            typedef void (*FnGetProps2)(SwVkPhysicalDevice, SwVkPhysicalDeviceProperties2 *);
            typedef void (*FnGetMemProps)(SwVkPhysicalDevice, SwVkPhysicalDeviceMemoryProperties *);
            typedef SwVkResult (*FnEnumExt)(SwVkPhysicalDevice, const char *, uint32_t *, SwVkExtensionProperties *);

            FnEnumVer fn_ver = (FnEnumVer)dlsym(h, "vkEnumerateInstanceVersion");
            if (fn_ver) fn_ver(&vk_instance_ver);
            FnCreateInst fn_create = (FnCreateInst)dlsym(h, "vkCreateInstance");
            FnDestroyInst fn_destroy = (FnDestroyInst)dlsym(h, "vkDestroyInstance");
            FnEnumPhys fn_enum = (FnEnumPhys)dlsym(h, "vkEnumeratePhysicalDevices");
            FnGetProps fn_props = (FnGetProps)dlsym(h, "vkGetPhysicalDeviceProperties");
            FnGetProps2 fn_props2 = (FnGetProps2)dlsym(h, "vkGetPhysicalDeviceProperties2");
            FnGetMemProps fn_mem = (FnGetMemProps)dlsym(h, "vkGetPhysicalDeviceMemoryProperties");
            FnEnumExt fn_ext = (FnEnumExt)dlsym(h, "vkEnumerateDeviceExtensionProperties");
            if (fn_create && fn_destroy && fn_enum && fn_props) {
                SwVkApplicationInfo app_info = {0};
                app_info.sType = 0; /* VK_STRUCTURE_TYPE_APPLICATION_INFO */
                app_info.pApplicationName = "selfware-probe";
                app_info.apiVersion = (1u << 22) | (1u << 12); /* 1.1 */
                SwVkInstanceCreateInfo create_info = {0};
                create_info.sType = 1; /* VK_STRUCTURE_TYPE_INSTANCE_CREATE_INFO */
                create_info.pApplicationInfo = &app_info;
                SwVkInstance inst = NULL;
                if (fn_create(&create_info, NULL, &inst) == 0 && inst != NULL) {
                    uint32_t dev_count = 0;
                    if (fn_enum(inst, &dev_count, NULL) == 0 && dev_count > 0) {
                        SwVkPhysicalDevice phys[4] = {0};
                        uint32_t fetch_n = dev_count > 4 ? 4 : dev_count;
                        if (fn_enum(inst, &fetch_n, phys) == 0 && fetch_n > 0) {
                            SwVkPhysicalDeviceProperties props;
                            memset(&props, 0, sizeof(props));
                            fn_props(phys[0], &props);
                            vk_dev_api_ver = props.apiVersion;
                            vk_vendor_id = props.vendorID;
                            vk_driver_ver = props.driverVersion;
                            vk_dev_type = props.deviceType;
                            memcpy(vk_dev_name, props.deviceName, sizeof(vk_dev_name) - 1);
                            vk_dev_name[sizeof(vk_dev_name) - 1] = '\0';

                            /* Query Vulkan 1.1+ Subgroup/Warp Size */
                            if (fn_props2 && vk_dev_api_ver >= ((1u << 22) | (1u << 12))) {
                                SwVkSubgroupProperties sg;
                                memset(&sg, 0, sizeof(sg));
                                sg.sType = 1000094000u; /* VK_STRUCTURE_TYPE_PHYSICAL_DEVICE_SUBGROUP_PROPERTIES */
                                SwVkPhysicalDeviceProperties2 p2;
                                memset(&p2, 0, sizeof(p2));
                                p2.sType = 1000059001u; /* VK_STRUCTURE_TYPE_PHYSICAL_DEVICE_PROPERTIES_2 */
                                p2.pNext = &sg;
                                fn_props2(phys[0], &p2);
                                vk_subgroup_size = sg.subgroupSize;
                            }

                            /* Query Device-Local Memory Heaps */
                            if (fn_mem) {
                                SwVkPhysicalDeviceMemoryProperties mp;
                                memset(&mp, 0, sizeof(mp));
                                fn_mem(phys[0], &mp);
                                uint64_t best_bytes = 0;
                                uint32_t hcount = mp.memoryHeapCount > 16 ? 16 : mp.memoryHeapCount;
                                for (uint32_t hi = 0; hi < hcount; ++hi) {
                                    if ((mp.memoryHeaps[hi].flags & 1u) != 0 && mp.memoryHeaps[hi].size > best_bytes) {
                                        best_bytes = mp.memoryHeaps[hi].size;
                                    }
                                }
                                vk_device_local_mb = best_bytes / (1024ull * 1024ull);
                            }

                            /* Query Key LLM Compute Extensions */
                            if (fn_ext) {
                                uint32_t ec = 0;
                                if (fn_ext(phys[0], NULL, &ec, NULL) == 0 && ec > 0 && ec < 2048) {
                                    vk_ext_count = ec;
                                    SwVkExtensionProperties *exts = (SwVkExtensionProperties *)calloc(ec, sizeof(SwVkExtensionProperties));
                                    if (exts) {
                                        if (fn_ext(phys[0], NULL, &ec, exts) == 0) {
                                            for (uint32_t ei = 0; ei < ec; ++ei) {
                                                const char *en = exts[ei].extensionName;
                                                if (strcmp(en, "VK_KHR_shader_float16_int8") == 0) vk_ext_fp16_int8 = true;
                                                else if (strcmp(en, "VK_KHR_16bit_storage") == 0) vk_ext_16bit_storage = true;
                                                else if (strcmp(en, "VK_KHR_8bit_storage") == 0) vk_ext_8bit_storage = true;
                                                else if (strcmp(en, "VK_KHR_shader_integer_dot_product") == 0) vk_ext_int_dotprod = true;
                                                else if (strcmp(en, "VK_KHR_cooperative_matrix") == 0) vk_ext_coop_matrix = true;
                                                else if (strcmp(en, "VK_KHR_shader_subgroup_extended_types") == 0) vk_ext_subgroup_ext = true;
                                            }
                                        }
                                        zeroize_bytes_volatile(exts, (size_t)ec * sizeof(SwVkExtensionProperties));
                                        free(exts);
                                    }
                                }
                            }
                        }
                    }
                    fn_destroy(inst, NULL);
                }
            }
        } else if (h && strcmp(kLibs[i], "libneuralnetworks.so") == 0) {
            typedef int64_t (*FnNnapiLevel)(void);
            FnNnapiLevel fn_lvl = (FnNnapiLevel)dlsym(h, "ANeuralNetworks_getRuntimeFeatureLevel");
            if (fn_lvl) nnapi_feature_level = fn_lvl();
        } else if (h && opencl_platforms == 0 &&
                   (strcmp(kLibs[i], "libOpenCL.so") == 0 || strcmp(kLibs[i], "libOpenCL-pixel.so") == 0)) {
            typedef int32_t (*FnClGetPlatforms)(uint32_t, void **, uint32_t *);
            FnClGetPlatforms fn_cl = (FnClGetPlatforms)dlsym(h, "clGetPlatformIDs");
            if (fn_cl) {
                uint32_t np = 0;
                if (fn_cl(0, NULL, &np) == 0) opencl_platforms = np;
            }
        }

        if (h && !already && strcmp(kLibs[i], "libselfware_mobile.so") != 0 && strcmp(kLibs[i], "libvulkan.so") != 0) {
            dlclose(h);
        }
    }

    append_snprintf_clamped(
        out, cap, &pos,
        "},\"vulkan\":{\"instance_version\":\"%u.%u.%u\",\"device_api_version\":\"%u.%u.%u\","
        "\"vendor_id_hex\":\"0x%x\",\"driver_version\":%u,\"device_type\":%u,"
        "\"subgroup_size\":%u,\"device_local_vram_mb\":%llu,\"extension_count\":%u,"
        "\"ext_fp16_int8\":%s,\"ext_16bit_storage\":%s,\"ext_8bit_storage\":%s,"
        "\"ext_int_dotprod\":%s,\"ext_coop_matrix\":%s,\"ext_subgroup_extended_types\":%s,"
        "\"device_name\":\"",
        (vk_instance_ver >> 22) & 0x7fu, (vk_instance_ver >> 12) & 0x3ffu, vk_instance_ver & 0xfffu,
        (vk_dev_api_ver >> 22) & 0x7fu, (vk_dev_api_ver >> 12) & 0x3ffu, vk_dev_api_ver & 0xfffu,
        vk_vendor_id, vk_driver_ver, vk_dev_type,
        vk_subgroup_size, (unsigned long long)vk_device_local_mb, vk_ext_count,
        vk_ext_fp16_int8 ? "true" : "false",
        vk_ext_16bit_storage ? "true" : "false",
        vk_ext_8bit_storage ? "true" : "false",
        vk_ext_int_dotprod ? "true" : "false",
        vk_ext_coop_matrix ? "true" : "false",
        vk_ext_subgroup_ext ? "true" : "false"
    );
    append_json_escaped(out, cap, &pos, vk_dev_name);
    append_snprintf_clamped(
        out, cap, &pos,
        "\"},\"nnapi_runtime_feature_level\":%lld,\"opencl_platforms\":%u}",
        (long long)nnapi_feature_level, opencl_platforms
    );

    jstring res = new_jstring_from_utf8(env, out);
    zeroize_bytes_volatile(out, cap);
    free(out);
    return res;
}

/* Wave v0.9.20 + DeviceMeshHub additive JNI exports */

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
    return Java_design_selfware_substrate_bridge_SelfwareCoreJni_nativeBuildOrEditMicroApp(
        env,
        clazz,
        handle,
        prompt_utf8,
        target_app_id_utf8,
        neural_bundle_json_utf8,
        callback
    );
}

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

JNIEXPORT jstring JNICALL
Java_design_selfware_substrate_bridge_SelfwareCoreJni_nativeVoiceCommandV2(
    JNIEnv *env,
    jclass clazz,
    jlong handle,
    jstring transcript_utf8,
    jstring active_app_id_utf8,
    jobject callback
) {
    return Java_design_selfware_substrate_bridge_SelfwareCoreJni_nativeVoiceCommand(
        env,
        clazz,
        handle,
        transcript_utf8,
        active_app_id_utf8,
        callback
    );
}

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
    char *req_c = jstring_dup_utf8(env, request_json_utf8);
    if (req_c == NULL) {
        return NULL;
    }
    char *raw = sw_mobile_build_widget_action_json(req_c);
    zeroize_and_free_cstr(req_c);
    return take_rust_json_to_jstring(env, raw);
}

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
    char *req_c = jstring_dup_utf8(env, request_json_utf8);
    if (req_c == NULL) {
        return NULL;
    }
    char *raw = sw_mobile_airlock_sanitize_outbound_share(req_c);
    zeroize_and_free_cstr(req_c);
    return take_rust_json_to_jstring(env, raw);
}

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
    char *req_c = jstring_dup_utf8(env, request_json_utf8);
    if (req_c == NULL) {
        return NULL;
    }
    char *raw = sw_mobile_seeker_tx_preflight(req_c);
    zeroize_and_free_cstr(req_c);
    return take_rust_json_to_jstring(env, raw);
}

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
    char *uri_c = jstring_dup_utf8(env, uri_utf8);
    if (uri_c == NULL) {
        return NULL;
    }
    uint64_t ts = unix_ms <= 0 ? 0u : (uint64_t)unix_ms;
    char *raw = sw_mobile_mesh_parse_pairing_uri(uri_c, ts);
    zeroize_and_free_cstr(uri_c);
    return take_rust_json_to_jstring(env, raw);
}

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
    char *req_c = jstring_dup_utf8(env, pairing_request_json_utf8);
    if (req_c == NULL) {
        return NULL;
    }
    char *raw = sw_mobile_pair_lan_node(handle_from_jlong(handle), req_c);
    zeroize_and_free_cstr(req_c);
    return take_rust_json_to_jstring(env, raw);
}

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
    char *req_c = jstring_dup_utf8(env, poll_request_json_utf8);
    if (req_c == NULL) {
        return NULL;
    }
    char *raw = sw_mobile_sign_mesh_poll_headers(handle_from_jlong(handle), req_c);
    zeroize_and_free_cstr(req_c);
    return take_rust_json_to_jstring(env, raw);
}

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
    char *req_c = jstring_dup_utf8(env, decision_request_json_utf8);
    if (req_c == NULL) {
        return NULL;
    }
    char *raw = sw_mobile_decide_remote_approval(handle_from_jlong(handle), req_c);
    zeroize_and_free_cstr(req_c);
    return take_rust_json_to_jstring(env, raw);
}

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
    char *outcome_c = jstring_dup_utf8(env, outcome_json_utf8);
    if (outcome_c == NULL) {
        return NULL;
    }
    char *raw = sw_mobile_record_network_outcome(handle_from_jlong(handle), outcome_c);
    zeroize_and_free_cstr(outcome_c);
    return take_rust_json_to_jstring(env, raw);
}

/* Full 146-Symbol JNI Parity: Sacred-Space, Migrations, Deep Assistant, Sculptor, Markdown, Frontier & Endpoint Enablement */

static jstring call_stateless_json_req_ffi(
    JNIEnv *env,
    jstring request_json_utf8,
    char *(*ffi_fn)(const char *)
) {
    if (request_json_utf8 == NULL) {
        return NULL;
    }
    char *req_c = jstring_dup_utf8(env, request_json_utf8);
    if (req_c == NULL) {
        return NULL;
    }
    char *raw = ffi_fn(req_c);
    zeroize_and_free_cstr(req_c);
    return take_rust_json_to_jstring(env, raw);
}

static jstring call_handle_json_req_ffi(
    JNIEnv *env,
    jlong handle,
    jstring request_json_utf8,
    char *(*ffi_fn)(SwMobileHandle *, const char *)
) {
    if (request_json_utf8 == NULL) {
        return NULL;
    }
    char *req_c = jstring_dup_utf8(env, request_json_utf8);
    if (req_c == NULL) {
        return NULL;
    }
    char *raw = ffi_fn(handle_from_jlong(handle), req_c);
    zeroize_and_free_cstr(req_c);
    return take_rust_json_to_jstring(env, raw);
}

static jstring call_handle_opt_str_ffi(
    JNIEnv *env,
    jlong handle,
    jstring opt_utf8,
    char *(*ffi_fn)(SwMobileHandle *, const char *)
) {
    char *opt_c = NULL;
    if (opt_utf8 != NULL) {
        opt_c = jstring_dup_utf8(env, opt_utf8);
        if (opt_c == NULL) {
            return NULL;
        }
    }
    char *raw = ffi_fn(handle_from_jlong(handle), opt_c);
    zeroize_and_free_cstr(opt_c);
    return take_rust_json_to_jstring(env, raw);
}

JNIEXPORT jstring JNICALL
Java_design_selfware_substrate_bridge_SelfwareCoreJni_nativeVoiceCommandWithContextV2(
    JNIEnv *env,
    jclass clazz,
    jlong handle,
    jstring transcript_utf8,
    jstring active_app_id_utf8,
    jstring active_ws_id_utf8,
    jstring ux_context_json_utf8,
    jstring vision_digest_json_utf8,
    jobject callback
) {
    return Java_design_selfware_substrate_bridge_SelfwareCoreJni_nativeVoiceCommandWithContext(
        env,
        clazz,
        handle,
        transcript_utf8,
        active_app_id_utf8,
        active_ws_id_utf8,
        ux_context_json_utf8,
        vision_digest_json_utf8,
        callback
    );
}

JNIEXPORT jstring JNICALL
Java_design_selfware_substrate_bridge_SelfwareCoreJni_nativePackageWorkspaceZipJson(
    JNIEnv *env,
    jclass clazz,
    jlong handle,
    jstring request_json_utf8
) {
    (void)clazz;
    return call_handle_json_req_ffi(env, handle, request_json_utf8, sw_mobile_package_workspace_zip_json);
}

JNIEXPORT jstring JNICALL
Java_design_selfware_substrate_bridge_SelfwareCoreJni_nativeInspectWorkspaceZipJson(
    JNIEnv *env,
    jclass clazz,
    jstring zip_path_utf8
) {
    (void)clazz;
    return call_stateless_json_req_ffi(env, zip_path_utf8, sw_mobile_inspect_workspace_zip_json);
}

JNIEXPORT jstring JNICALL
Java_design_selfware_substrate_bridge_SelfwareCoreJni_nativeVfsRetrieveAndVerifyJson(
    JNIEnv *env,
    jclass clazz,
    jlong handle,
    jstring request_json_utf8
) {
    (void)clazz;
    return call_handle_json_req_ffi(env, handle, request_json_utf8, sw_mobile_vfs_retrieve_and_verify_json);
}

JNIEXPORT jstring JNICALL
Java_design_selfware_substrate_bridge_SelfwareCoreJni_nativeAuditLayoutGuidelinesJson(
    JNIEnv *env,
    jclass clazz,
    jstring request_json_utf8
) {
    (void)clazz;
    return call_stateless_json_req_ffi(env, request_json_utf8, sw_mobile_audit_layout_guidelines_json);
}

JNIEXPORT jstring JNICALL
Java_design_selfware_substrate_bridge_SelfwareCoreJni_nativeListAppArchetypesJson(
    JNIEnv *env,
    jclass clazz,
    jstring family_filter_or_null
) {
    (void)clazz;
    char *fam_c = NULL;
    if (family_filter_or_null != NULL) {
        fam_c = jstring_dup_utf8(env, family_filter_or_null);
        if (fam_c == NULL) {
            return NULL;
        }
    }
    char *raw = sw_mobile_list_app_archetypes_json(fam_c);
    zeroize_and_free_cstr(fam_c);
    return take_rust_json_to_jstring(env, raw);
}

JNIEXPORT jstring JNICALL
Java_design_selfware_substrate_bridge_SelfwareCoreJni_nativeRecallAppArchetypeJson(
    JNIEnv *env,
    jclass clazz,
    jlong handle,
    jstring request_json_utf8
) {
    (void)clazz;
    return call_handle_json_req_ffi(env, handle, request_json_utf8, sw_mobile_recall_app_archetype_json);
}

JNIEXPORT jstring JNICALL
Java_design_selfware_substrate_bridge_SelfwareCoreJni_nativeSculptUiSurfaceJson(
    JNIEnv *env,
    jclass clazz,
    jlong handle,
    jstring request_json_utf8
) {
    (void)clazz;
    return call_handle_json_req_ffi(env, handle, request_json_utf8, sw_mobile_sculpt_ui_surface_json);
}

JNIEXPORT jstring JNICALL
Java_design_selfware_substrate_bridge_SelfwareCoreJni_nativeApplyOneClickSuggestionJson(
    JNIEnv *env,
    jclass clazz,
    jlong handle,
    jstring request_json_utf8
) {
    (void)clazz;
    return call_handle_json_req_ffi(env, handle, request_json_utf8, sw_mobile_apply_one_click_suggestion_json);
}

JNIEXPORT jstring JNICALL
Java_design_selfware_substrate_bridge_SelfwareCoreJni_nativeValidateUiOracleJson(
    JNIEnv *env,
    jclass clazz,
    jstring request_json_utf8
) {
    (void)clazz;
    return call_stateless_json_req_ffi(env, request_json_utf8, sw_mobile_validate_ui_oracle_json);
}

JNIEXPORT jstring JNICALL
Java_design_selfware_substrate_bridge_SelfwareCoreJni_nativeMarkdownContextRoundtripJson(
    JNIEnv *env,
    jclass clazz,
    jstring request_json_utf8
) {
    (void)clazz;
    return call_stateless_json_req_ffi(env, request_json_utf8, sw_mobile_markdown_context_roundtrip_json);
}

JNIEXPORT jstring JNICALL
Java_design_selfware_substrate_bridge_SelfwareCoreJni_nativeExportSanitizedBlueprintJson(
    JNIEnv *env,
    jclass clazz,
    jstring request_json_utf8
) {
    (void)clazz;
    return call_stateless_json_req_ffi(env, request_json_utf8, sw_mobile_export_sanitized_blueprint_json);
}

JNIEXPORT jstring JNICALL
Java_design_selfware_substrate_bridge_SelfwareCoreJni_nativeSacredSpaceDisclaimerJson(
    JNIEnv *env,
    jclass clazz
) {
    (void)clazz;
    return take_rust_json_to_jstring(env, sw_mobile_sacred_space_disclaimer_json());
}

JNIEXPORT jstring JNICALL
Java_design_selfware_substrate_bridge_SelfwareCoreJni_nativePermissionGuideJson(
    JNIEnv *env,
    jclass clazz,
    jlong handle,
    jstring task_utf8
) {
    (void)clazz;
    return call_handle_json_req_ffi(env, handle, task_utf8, sw_mobile_permission_guide_json);
}

JNIEXPORT jstring JNICALL
Java_design_selfware_substrate_bridge_SelfwareCoreJni_nativePermissionCardsJson(
    JNIEnv *env,
    jclass clazz,
    jlong handle
) {
    (void)clazz;
    return take_rust_json_to_jstring(
        env,
        sw_mobile_permission_cards_json(handle_from_jlong(handle))
    );
}

JNIEXPORT jstring JNICALL
Java_design_selfware_substrate_bridge_SelfwareCoreJni_nativeVaultMigrationStatusJson(
    JNIEnv *env,
    jclass clazz,
    jlong handle
) {
    (void)clazz;
    return take_rust_json_to_jstring(
        env,
        sw_mobile_vault_migration_status_json(handle_from_jlong(handle))
    );
}

JNIEXPORT jstring JNICALL
Java_design_selfware_substrate_bridge_SelfwareCoreJni_nativeAssistantTurnJson(
    JNIEnv *env,
    jclass clazz,
    jlong handle,
    jstring request_json_utf8
) {
    (void)clazz;
    return call_handle_json_req_ffi(env, handle, request_json_utf8, sw_mobile_assistant_turn_json);
}

JNIEXPORT jstring JNICALL
Java_design_selfware_substrate_bridge_SelfwareCoreJni_nativeAssistantThreadJson(
    JNIEnv *env,
    jclass clazz,
    jlong handle,
    jstring request_json_utf8
) {
    (void)clazz;
    return call_handle_opt_str_ffi(env, handle, request_json_utf8, sw_mobile_assistant_thread_json);
}

JNIEXPORT jstring JNICALL
Java_design_selfware_substrate_bridge_SelfwareCoreJni_nativeAssistantBurnThreadJson(
    JNIEnv *env,
    jclass clazz,
    jlong handle,
    jstring thread_id_utf8
) {
    (void)clazz;
    return call_handle_opt_str_ffi(env, handle, thread_id_utf8, sw_mobile_assistant_burn_thread_json);
}

JNIEXPORT jstring JNICALL
Java_design_selfware_substrate_bridge_SelfwareCoreJni_nativeBleComovementScoreJson(
    JNIEnv *env,
    jclass clazz,
    jstring request_json_utf8
) {
    (void)clazz;
    return call_stateless_json_req_ffi(env, request_json_utf8, sw_mobile_ble_comovement_score_json);
}

JNIEXPORT jstring JNICALL
Java_design_selfware_substrate_bridge_SelfwareCoreJni_nativeReadonlyNfcCheckpointJson(
    JNIEnv *env,
    jclass clazz,
    jstring request_json_utf8
) {
    (void)clazz;
    return call_stateless_json_req_ffi(env, request_json_utf8, sw_mobile_readonly_nfc_checkpoint_json);
}

JNIEXPORT jstring JNICALL
Java_design_selfware_substrate_bridge_SelfwareCoreJni_nativeRollingShutterPwmJson(
    JNIEnv *env,
    jclass clazz,
    jstring request_json_utf8
) {
    (void)clazz;
    return call_stateless_json_req_ffi(env, request_json_utf8, sw_mobile_rolling_shutter_pwm_json);
}

JNIEXPORT jstring JNICALL
Java_design_selfware_substrate_bridge_SelfwareCoreJni_nativeLowRamSurvivalPlanJson(
    JNIEnv *env,
    jclass clazz,
    jstring request_json_utf8
) {
    (void)clazz;
    return call_stateless_json_req_ffi(env, request_json_utf8, sw_mobile_low_ram_survival_plan_json);
}

JNIEXPORT jstring JNICALL
Java_design_selfware_substrate_bridge_SelfwareCoreJni_nativeAcousticPomodoroMaskerJson(
    JNIEnv *env,
    jclass clazz,
    jstring request_json_utf8
) {
    (void)clazz;
    return call_stateless_json_req_ffi(env, request_json_utf8, sw_mobile_acoustic_pomodoro_masker_json);
}

JNIEXPORT jstring JNICALL
Java_design_selfware_substrate_bridge_SelfwareCoreJni_nativeSwpqp1QrRoundtripVerifyJson(
    JNIEnv *env,
    jclass clazz,
    jstring request_json_utf8
) {
    (void)clazz;
    return call_stateless_json_req_ffi(env, request_json_utf8, sw_mobile_swpqp1_qr_roundtrip_verify_json);
}

JNIEXPORT jstring JNICALL
Java_design_selfware_substrate_bridge_SelfwareCoreJni_nativeDarkPatternRoachtelShieldJson(
    JNIEnv *env,
    jclass clazz,
    jstring request_json_utf8
) {
    (void)clazz;
    return call_stateless_json_req_ffi(env, request_json_utf8, sw_mobile_dark_pattern_roachtel_shield_json);
}

JNIEXPORT jstring JNICALL
Java_design_selfware_substrate_bridge_SelfwareCoreJni_nativeUltrasonic48khzBeaconShieldJson(
    JNIEnv *env,
    jclass clazz,
    jstring request_json_utf8
) {
    (void)clazz;
    return call_stateless_json_req_ffi(env, request_json_utf8, sw_mobile_ultrasonic_48khz_beacon_shield_json);
}

JNIEXPORT jstring JNICALL
Java_design_selfware_substrate_bridge_SelfwareCoreJni_nativeBaroMainsStormOutageKitJson(
    JNIEnv *env,
    jclass clazz,
    jstring request_json_utf8
) {
    (void)clazz;
    return call_stateless_json_req_ffi(env, request_json_utf8, sw_mobile_baro_mains_storm_outage_kit_json);
}

JNIEXPORT jstring JNICALL
Java_design_selfware_substrate_bridge_SelfwareCoreJni_nativeNonNfcTabletQrCareCheckinJson(
    JNIEnv *env,
    jclass clazz,
    jstring request_json_utf8
) {
    (void)clazz;
    return call_stateless_json_req_ffi(env, request_json_utf8, sw_mobile_non_nfc_tablet_qr_care_checkin_json);
}

JNIEXPORT jstring JNICALL
Java_design_selfware_substrate_bridge_SelfwareCoreJni_nativeImuMagBearingInspectorJson(
    JNIEnv *env,
    jclass clazz,
    jstring request_json_utf8
) {
    (void)clazz;
    return call_stateless_json_req_ffi(env, request_json_utf8, sw_mobile_imu_mag_bearing_inspector_json);
}

JNIEXPORT jstring JNICALL
Java_design_selfware_substrate_bridge_SelfwareCoreJni_nativeDiscoverAndProbeEndpointsJson(
    JNIEnv *env,
    jclass clazz,
    jstring request_json_utf8
) {
    (void)clazz;
    return call_stateless_json_req_ffi(env, request_json_utf8, sw_mobile_discover_and_probe_endpoints_json);
}

JNIEXPORT jstring JNICALL
Java_design_selfware_substrate_bridge_SelfwareCoreJni_nativeSpawnLocalInferenceStackJson(
    JNIEnv *env,
    jclass clazz,
    jstring request_json_utf8
) {
    (void)clazz;
    return call_stateless_json_req_ffi(env, request_json_utf8, sw_mobile_spawn_local_inference_stack_json);
}

JNIEXPORT jstring JNICALL
Java_design_selfware_substrate_bridge_SelfwareCoreJni_nativeConnectOpenRouterCatalogJson(
    JNIEnv *env,
    jclass clazz,
    jstring request_json_utf8
) {
    (void)clazz;
    return call_stateless_json_req_ffi(env, request_json_utf8, sw_mobile_connect_openrouter_catalog_json);
}

JNIEXPORT jstring JNICALL
Java_design_selfware_substrate_bridge_SelfwareCoreJni_nativeConfigureAndRegisterEndpointJson(
    JNIEnv *env,
    jclass clazz,
    jstring request_json_utf8
) {
    (void)clazz;
    return call_stateless_json_req_ffi(env, request_json_utf8, sw_mobile_configure_and_register_endpoint_json);
}

JNIEXPORT jstring JNICALL
Java_design_selfware_substrate_bridge_SelfwareCoreJni_nativeBindWorkloadRoutingMatrixJson(
    JNIEnv *env,
    jclass clazz,
    jstring request_json_utf8
) {
    (void)clazz;
    return call_stateless_json_req_ffi(env, request_json_utf8, sw_mobile_bind_workload_routing_matrix_json);
}

JNIEXPORT jstring JNICALL
Java_design_selfware_substrate_bridge_SelfwareCoreJni_nativeVerifyEndpointDoctorAndFailoverJson(
    JNIEnv *env,
    jclass clazz,
    jstring request_json_utf8
) {
    (void)clazz;
    return call_stateless_json_req_ffi(env, request_json_utf8, sw_mobile_verify_endpoint_doctor_and_failover_json);
}
