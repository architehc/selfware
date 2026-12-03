/*
 * Selfware Android JNI Bridge (`libselfware_mobile_jni.so`)
 *
 * Maps `design.selfware.substrate.bridge.SelfwareCoreJni` external methods 1:1
 * onto the crash-safe C99 ABI in `crates/selfware-mobile/include/selfware_mobile.h`.
 */

#include <jni.h>
#include <stdint.h>
#include <stdlib.h>

#include "selfware_mobile.h"

typedef struct {
    JNIEnv *env;
    jobject callback_obj;
    jmethodID on_token_method;
} JniTokenContext;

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
    jstring jtoken = (*ctx->env)->NewStringUTF(ctx->env, token_utf8);
    if (jtoken == NULL) {
        return;
    }
    (void)(*ctx->env)->CallBooleanMethod(ctx->env, ctx->callback_obj, ctx->on_token_method, jtoken);
    (*ctx->env)->DeleteLocalRef(ctx->env, jtoken);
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
    jstring result = (*env)->NewStringUTF(env, raw);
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

    const char *vault_utf8 = (*env)->GetStringUTFChars(env, vault_dir, NULL);
    if (vault_utf8 == NULL) {
        return 0;
    }

    jbyte key_buf[SW_MOBILE_KEY_LEN];
    (*env)->GetByteArrayRegion(env, device_key_32, 0, SW_MOBILE_KEY_LEN, key_buf);
    if ((*env)->ExceptionCheck(env)) {
        (*env)->ReleaseStringUTFChars(env, vault_dir, vault_utf8);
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
    (*env)->ReleaseStringUTFChars(env, vault_dir, vault_utf8);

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
    const char *transcript_c = (*env)->GetStringUTFChars(env, transcript_utf8, NULL);
    if (transcript_c == NULL) {
        return NULL;
    }
    char *raw = sw_mobile_route_voice_intent(handle_from_jlong(handle), transcript_c);
    (*env)->ReleaseStringUTFChars(env, transcript_utf8, transcript_c);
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
    const char *prompt_c = (*env)->GetStringUTFChars(env, prompt_utf8, NULL);
    if (prompt_c == NULL) {
        return NULL;
    }
    const char *target_c = NULL;
    if (target_app_id_utf8 != NULL) {
        target_c = (*env)->GetStringUTFChars(env, target_app_id_utf8, NULL);
        if (target_c == NULL) {
            (*env)->ReleaseStringUTFChars(env, prompt_utf8, prompt_c);
            return NULL;
        }
    }
    const char *neural_c = NULL;
    if (neural_bundle_json_utf8 != NULL) {
        neural_c = (*env)->GetStringUTFChars(env, neural_bundle_json_utf8, NULL);
        if (neural_c == NULL) {
            if (target_c != NULL) {
                (*env)->ReleaseStringUTFChars(env, target_app_id_utf8, target_c);
            }
            (*env)->ReleaseStringUTFChars(env, prompt_utf8, prompt_c);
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

    if (neural_c != NULL) {
        (*env)->ReleaseStringUTFChars(env, neural_bundle_json_utf8, neural_c);
    }
    if (target_c != NULL) {
        (*env)->ReleaseStringUTFChars(env, target_app_id_utf8, target_c);
    }
    (*env)->ReleaseStringUTFChars(env, prompt_utf8, prompt_c);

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
    const char *app_id_c = (*env)->GetStringUTFChars(env, app_id, NULL);
    if (app_id_c == NULL) {
        return NULL;
    }
    char *raw = sw_mobile_get_micro_app_json(handle_from_jlong(handle), app_id_c);
    (*env)->ReleaseStringUTFChars(env, app_id, app_id_c);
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
    const char *app_id_c = (*env)->GetStringUTFChars(env, app_id, NULL);
    if (app_id_c == NULL) {
        return NULL;
    }
    char *raw = sw_mobile_rollback_micro_app(
        handle_from_jlong(handle),
        app_id_c,
        (uint64_t)target_version
    );
    (*env)->ReleaseStringUTFChars(env, app_id, app_id_c);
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
    const char *models_dir_c = (*env)->GetStringUTFChars(env, models_dir_utf8, NULL);
    if (models_dir_c == NULL) {
        return NULL;
    }
    char *raw = sw_mobile_load_models(handle_from_jlong(handle), models_dir_c);
    (*env)->ReleaseStringUTFChars(env, models_dir_utf8, models_dir_c);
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
    const char *transcript_c = (*env)->GetStringUTFChars(env, transcript_utf8, NULL);
    if (transcript_c == NULL) {
        return NULL;
    }
    const char *active_app_id_c = NULL;
    if (active_app_id_utf8 != NULL) {
        active_app_id_c = (*env)->GetStringUTFChars(env, active_app_id_utf8, NULL);
        if (active_app_id_c == NULL) {
            (*env)->ReleaseStringUTFChars(env, transcript_utf8, transcript_c);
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

    if (active_app_id_c != NULL) {
        (*env)->ReleaseStringUTFChars(env, active_app_id_utf8, active_app_id_c);
    }
    (*env)->ReleaseStringUTFChars(env, transcript_utf8, transcript_c);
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
    const char *app_id_c = (*env)->GetStringUTFChars(env, app_id_utf8, NULL);
    if (app_id_c == NULL) {
        return NULL;
    }
    const char *payload_c = (*env)->GetStringUTFChars(env, action_payload_json_utf8, NULL);
    if (payload_c == NULL) {
        (*env)->ReleaseStringUTFChars(env, app_id_utf8, app_id_c);
        return NULL;
    }

    char *raw = sw_mobile_dispatch_action(
        handle_from_jlong(handle),
        app_id_c,
        payload_c
    );

    (*env)->ReleaseStringUTFChars(env, action_payload_json_utf8, payload_c);
    (*env)->ReleaseStringUTFChars(env, app_id_utf8, app_id_c);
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
