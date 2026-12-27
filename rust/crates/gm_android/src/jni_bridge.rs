//! In-memory JNI bridge between GoodMorning's Android Java host (`me.love765.goodmorning.GmBridge`)
//! and the native Rust runtime (`gm_android`).
//!
//! Credentials (`app_token`, `session_cookie`) are transferred strictly in memory over JNI and
//! never written to plaintext files on disk.

use std::sync::{Mutex, OnceLock};

use crate::config::{AuthConfig, LaunchConfig};

/// In-memory launch state handed over JNI from `WebActivity.onCreate` before Rune starts.
#[derive(Debug, Clone, Default)]
pub struct InMemoryLaunch {
    pub launch: LaunchConfig,
    pub auth: AuthConfig,
    pub notifications_enabled: bool,
}

static LAUNCH_SLOT: OnceLock<Mutex<Option<InMemoryLaunch>>> = OnceLock::new();

fn launch_slot() -> &'static Mutex<Option<InMemoryLaunch>> {
    LAUNCH_SLOT.get_or_init(|| Mutex::new(None))
}

/// Stores in-memory launch + auth state received over JNI.
pub fn set_in_memory_launch(state: InMemoryLaunch) {
    *launch_slot().lock().unwrap_or_else(|p| p.into_inner()) = Some(state);
}

/// Takes and clears the staged in-memory launch + auth state so credential copies do not linger.
pub fn take_in_memory_launch() -> Option<InMemoryLaunch> {
    launch_slot()
        .lock()
        .unwrap_or_else(|p| p.into_inner())
        .take()
}

/// Persists a freshly minted session cookie into Android Keystore-encrypted storage via `GmBridge`.
pub fn save_session_cookie(server_url: &str, cookie: &str) {
    #[cfg(target_os = "android")]
    android_impl::call_void_2("saveSessionCookie", server_url, cookie);
    #[cfg(not(target_os = "android"))]
    let _ = (server_url, cookie);
}

/// Notifies Java that server logout succeeded so `CookieManager`, encrypted session storage, and
/// the persistent `signed_out` flag are updated atomically.
pub fn on_signed_out(server_url: &str) {
    #[cfg(target_os = "android")]
    android_impl::call_void_1("onSignedOut", server_url);
    #[cfg(not(target_os = "android"))]
    let _ = server_url;
}

/// Opens the dedicated same-origin `AuthWebActivity` for `/login` or `/password`.
pub fn open_auth_web(server_url: &str, path: &str) {
    #[cfg(target_os = "android")]
    android_impl::call_void_2("openAuthWeb", server_url, path);
    #[cfg(not(target_os = "android"))]
    let _ = (server_url, path);
}

/// Triggers GoodMorning's existing Java `Sync.inBackground` so home-screen widgets refresh.
pub fn trigger_sync() {
    #[cfg(target_os = "android")]
    android_impl::call_void_0("triggerSync");
}

/// Notifies Java `Sync.departed(chatId)` when leaving or switching away from a conversation.
pub fn notify_chat_departed(chat_id: &str) {
    #[cfg(target_os = "android")]
    android_impl::call_void_1("notifyChatDeparted", chat_id);
    #[cfg(not(target_os = "android"))]
    let _ = chat_id;
}

/// Opens Android's system app notification settings screen for GoodMorning.
pub fn open_notification_settings() {
    #[cfg(target_os = "android")]
    android_impl::call_void_0("openNotificationSettings");
}

/// Queries Android's actual `NotificationManager.areNotificationsEnabled()` state.
pub fn are_notifications_enabled() -> bool {
    #[cfg(target_os = "android")]
    {
        android_impl::call_bool_0("areNotificationsEnabled")
    }
    #[cfg(not(target_os = "android"))]
    {
        false
    }
}

/// Launches Android's `ACTION_OPEN_DOCUMENT` picker on `WebActivity` for chat attachments.
pub fn open_file_picker() {
    #[cfg(target_os = "android")]
    android_impl::call_void_0("openFilePicker");
}

/// Launches Android's `ACTION_OPEN_DOCUMENT` image picker (`image/*`) for custom secretary avatar
/// upload (`day`, `night`, or `profile`).
pub fn open_avatar_picker(variant: &str) {
    #[cfg(target_os = "android")]
    android_impl::call_void_1("openAvatarPicker", variant);
    #[cfg(not(target_os = "android"))]
    let _ = variant;
}

/// Switches Android system status/navigation bar icon polarity (`true` = dark icons for Day
/// themes, `false` = crisp white icons for Night themes).
pub fn set_light_system_bars(light: bool) {
    #[cfg(target_os = "android")]
    android_impl::call_void_bool("setLightSystemBars", light);
    #[cfg(not(target_os = "android"))]
    let _ = light;
}

#[cfg(target_os = "android")]
#[allow(non_snake_case)]
mod android_impl {
    use std::ffi::c_void;
    use std::sync::{Mutex, OnceLock};

    use jni::objects::{GlobalRef, JByteArray, JClass, JString, JValue};
    use jni::sys::{JNI_ERR, jboolean, jint};
    use jni::{JNIEnv, JavaVM};

    use super::{InMemoryLaunch, set_in_memory_launch};
    use crate::config::{AuthConfig, LaunchConfig};

    static JVM: OnceLock<JavaVM> = OnceLock::new();
    static BRIDGE_CLASS: OnceLock<Mutex<Option<GlobalRef>>> = OnceLock::new();

    fn bridge_slot() -> &'static Mutex<Option<GlobalRef>> {
        BRIDGE_CLASS.get_or_init(|| Mutex::new(None))
    }

    fn read_opt_jstring(env: &mut JNIEnv<'_>, s: JString<'_>) -> Option<String> {
        if s.is_null() {
            return None;
        }
        let val: String = env.get_string(&s).ok()?.into();
        if val.is_empty() { None } else { Some(val) }
    }

    fn with_bridge<R>(default: R, f: impl FnOnce(&mut JNIEnv<'_>, &JClass<'_>) -> Option<R>) -> R {
        let Some(vm) = JVM.get() else {
            return default;
        };
        let Some(cls_ref) = bridge_slot()
            .lock()
            .unwrap_or_else(|p| p.into_inner())
            .clone()
        else {
            return default;
        };
        let Ok(mut env) = vm.attach_current_thread() else {
            return default;
        };
        let cls: &JClass<'_> = cls_ref.as_obj().into();
        let res = f(&mut env, cls).unwrap_or(default);
        if env.exception_check().unwrap_or(false) {
            let _ = env.exception_clear();
        }
        res
    }

    pub fn call_void_0(method: &str) {
        with_bridge((), |env, cls| {
            let _ = env.call_static_method(cls, method, "()V", &[]);
            Some(())
        });
    }

    pub fn call_void_bool(method: &str, arg1: bool) {
        with_bridge((), |env, cls| {
            let val = jboolean::from(arg1);
            let _ = env.call_static_method(cls, method, "(Z)V", &[JValue::Bool(val)]);
            Some(())
        });
    }

    pub fn call_void_1(method: &str, arg1: &str) {
        with_bridge((), |env, cls| {
            let s1 = env.new_string(arg1).ok()?;
            let _ = env.call_static_method(
                cls,
                method,
                "(Ljava/lang/String;)V",
                &[JValue::Object(&s1)],
            );
            Some(())
        });
    }

    pub fn call_void_2(method: &str, arg1: &str, arg2: &str) {
        with_bridge((), |env, cls| {
            let s1 = env.new_string(arg1).ok()?;
            let s2 = env.new_string(arg2).ok()?;
            let _ = env.call_static_method(
                cls,
                method,
                "(Ljava/lang/String;Ljava/lang/String;)V",
                &[JValue::Object(&s1), JValue::Object(&s2)],
            );
            Some(())
        });
    }

    pub fn call_bool_0(method: &str) -> bool {
        with_bridge(false, |env, cls| {
            let val = env.call_static_method(cls, method, "()Z", &[]).ok()?;
            val.z().ok()
        })
    }

    /// Standard JNI entry point invoked when `libgoodmorning_android.so` is loaded.
    ///
    /// Captures the `JavaVM*` for `GmBridge` callbacks and delegates to Rune's Android host
    /// initialization (`rune::__android::jni_on_load`).
    ///
    /// # Safety
    /// Called by ART with a valid non-null `JavaVM*`.
    #[unsafe(no_mangle)]
    pub unsafe extern "system" fn JNI_OnLoad(
        vm_ptr: *mut jni::sys::JavaVM,
        _reserved: *mut c_void,
    ) -> jint {
        if vm_ptr.is_null() {
            return JNI_ERR;
        }
        // SAFETY: `vm_ptr` is validated non-null and supplied by ART.
        let Ok(vm) = (unsafe { JavaVM::from_raw(vm_ptr) }) else {
            return JNI_ERR;
        };
        let _ = JVM.set(vm);
        // SAFETY: `vm_ptr` is the valid `JavaVM*` supplied by ART.
        unsafe { rune::__android::jni_on_load(vm_ptr.cast(), crate::start) }
    }

    /// Passes launch configuration and encrypted-keystore credentials strictly in memory before
    /// `RuneActivity` mounts `RuneView`.
    #[unsafe(no_mangle)]
    pub extern "system" fn Java_me_love765_goodmorning_GmBridge_nativeSetLaunchState<'local>(
        mut env: JNIEnv<'local>,
        bridge_class: JClass<'local>,
        server_url: JString<'local>,
        initial_url: JString<'local>,
        device_id: JString<'local>,
        version_code: jint,
        version_name: JString<'local>,
        app_token: JString<'local>,
        session_cookie: JString<'local>,
        signed_out: jboolean,
        notifications_enabled: jboolean,
    ) {
        if let Ok(global) = env.new_global_ref(bridge_class) {
            *bridge_slot().lock().unwrap_or_else(|p| p.into_inner()) = Some(global);
        }
        let launch = LaunchConfig {
            server_url: read_opt_jstring(&mut env, server_url).unwrap_or_default(),
            initial_url: read_opt_jstring(&mut env, initial_url),
            device_id: read_opt_jstring(&mut env, device_id),
            app_version_code: u32::try_from(version_code).ok(),
            app_version_name: read_opt_jstring(&mut env, version_name),
        };
        let auth = AuthConfig {
            app_token: read_opt_jstring(&mut env, app_token),
            cookie: read_opt_jstring(&mut env, session_cookie),
            signed_out: signed_out != 0,
        };
        set_in_memory_launch(InMemoryLaunch {
            launch,
            auth,
            notifications_enabled: notifications_enabled != 0,
        });
    }

    /// Delivers a fresh session cookie captured in memory by `AuthWebActivity` and retries
    /// bootstrap immediately.
    #[unsafe(no_mangle)]
    pub extern "system" fn Java_me_love765_goodmorning_GmBridge_nativeOnAuthComplete<'local>(
        mut env: JNIEnv<'local>,
        bridge_class: JClass<'local>,
        session_cookie: JString<'local>,
    ) {
        if let Ok(global) = env.new_global_ref(bridge_class) {
            *bridge_slot().lock().unwrap_or_else(|p| p.into_inner()) = Some(global);
        }
        if let Some(cookie) = read_opt_jstring(&mut env, session_cookie) {
            crate::on_auth_complete(cookie);
        }
    }

    /// Notifies the Rust runtime on `Activity.onResume` to refresh OS notification status,
    /// linked-phone `device_id` from `Sync.cached`, and retry immediately if offline.
    #[unsafe(no_mangle)]
    pub extern "system" fn Java_me_love765_goodmorning_GmBridge_nativeOnResumed<'local>(
        mut env: JNIEnv<'local>,
        bridge_class: JClass<'local>,
        notifications_enabled: jboolean,
        device_id: JString<'local>,
    ) {
        if let Ok(global) = env.new_global_ref(bridge_class) {
            *bridge_slot().lock().unwrap_or_else(|p| p.into_inner()) = Some(global);
        }
        let dev = read_opt_jstring(&mut env, device_id);
        crate::on_activity_resumed(notifications_enabled != 0, dev);
    }

    /// Delivers a file picked through Android's `ACTION_OPEN_DOCUMENT` picker for chat upload.
    #[unsafe(no_mangle)]
    pub extern "system" fn Java_me_love765_goodmorning_GmBridge_nativeOnAttachmentPicked<'local>(
        mut env: JNIEnv<'local>,
        bridge_class: JClass<'local>,
        name: JString<'local>,
        mime: JString<'local>,
        bytes: JByteArray<'local>,
    ) {
        if let Ok(global) = env.new_global_ref(bridge_class) {
            *bridge_slot().lock().unwrap_or_else(|p| p.into_inner()) = Some(global);
        }
        let Some(filename) = read_opt_jstring(&mut env, name) else {
            return;
        };
        let mime_opt = read_opt_jstring(&mut env, mime);
        if bytes.is_null() {
            return;
        }
        if let Ok(raw) = env.convert_byte_array(bytes) {
            crate::on_attachment_picked(filename, mime_opt, raw);
        }
    }

    /// Reports a client-side attachment read/size failure from `WebActivity` so the chat UI
    /// surfaces an explicit error instead of silently dropping the selection.
    #[unsafe(no_mangle)]
    pub extern "system" fn Java_me_love765_goodmorning_GmBridge_nativeOnAttachmentFailed<'local>(
        mut env: JNIEnv<'local>,
        bridge_class: JClass<'local>,
        name: JString<'local>,
        error_code: JString<'local>,
    ) {
        if let Ok(global) = env.new_global_ref(bridge_class) {
            *bridge_slot().lock().unwrap_or_else(|p| p.into_inner()) = Some(global);
        }
        let filename = read_opt_jstring(&mut env, name).unwrap_or_default();
        let err_code = read_opt_jstring(&mut env, error_code);
        crate::on_attachment_failed(filename, err_code);
    }

    /// Delivers an image picked through Android's `ACTION_OPEN_DOCUMENT` picker for custom
    /// secretary avatar upload (`day`, `night`, or `profile`), with explicit error code
    /// (`""` on success, `"too_large"`, or `"unreadable"`).
    #[unsafe(no_mangle)]
    pub extern "system" fn Java_me_love765_goodmorning_GmBridge_nativeOnAvatarPicked<'local>(
        mut env: JNIEnv<'local>,
        bridge_class: JClass<'local>,
        variant: JString<'local>,
        bytes: JByteArray<'local>,
        error_code: JString<'local>,
    ) {
        if let Ok(global) = env.new_global_ref(bridge_class) {
            *bridge_slot().lock().unwrap_or_else(|p| p.into_inner()) = Some(global);
        }
        let Some(variant_str) = read_opt_jstring(&mut env, variant) else {
            return;
        };
        let err_code = read_opt_jstring(&mut env, error_code);
        let raw = if bytes.is_null() {
            Vec::new()
        } else {
            env.convert_byte_array(bytes).unwrap_or_default()
        };
        crate::on_avatar_picked(variant_str, raw, err_code);
    }
}
