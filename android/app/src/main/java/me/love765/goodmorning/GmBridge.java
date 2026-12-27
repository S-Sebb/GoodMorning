package me.love765.goodmorning;

import android.app.NotificationManager;
import android.content.Context;
import android.content.Intent;
import android.os.Handler;
import android.os.Looper;
import android.provider.Settings;
import android.webkit.CookieManager;

/**
 * In-memory JNI bridge between GoodMorning's Android Java OS layer and `libgoodmorning_android.so`.
 *
 * Keeps credentials strictly in memory across the JNI boundary (never writing plaintext auth files
 * to disk) and dispatches native callbacks to Keystore storage, {@link AuthWebActivity},
 * {@link Sync}, system notification settings, and Android's document picker.
 */
final class GmBridge {
    private static final Handler MAIN = new Handler(Looper.getMainLooper());
    private static volatile boolean loaded;
    private static volatile Context appContext;
    private static volatile WebActivity activeActivity;
    private static volatile Boolean lastLightSystemBars;

    private GmBridge() {}

    static void attach(WebActivity activity) {
        appContext = activity.getApplicationContext();
        activeActivity = activity;
        Boolean light = lastLightSystemBars;
        if (light != null) {
            MAIN.post(() -> {
                if (activeActivity == activity && !activity.isFinishing() && !activity.isDestroyed()) {
                    activity.applyLightSystemBars(light);
                }
            });
        }
    }

    static void detach(WebActivity activity) {
        if (activeActivity == activity) {
            activeActivity = null;
        }
    }

    static synchronized void ensureLoaded() {
        if (!loaded) {
            System.loadLibrary("goodmorning_android");
            loaded = true;
        }
    }

    static void setLaunchState(
            WebActivity activity,
            String serverUrl,
            String initialUrl,
            String deviceId,
            int versionCode,
            String versionName,
            String appToken,
            String sessionCookie,
            boolean signedOut,
            boolean notificationsEnabled) {
        attach(activity);
        ensureLoaded();
        nativeSetLaunchState(
                serverUrl,
                initialUrl,
                deviceId,
                versionCode,
                versionName,
                appToken,
                sessionCookie,
                signedOut,
                notificationsEnabled);
    }

    static void onAuthComplete(String sessionCookie) {
        ensureLoaded();
        nativeOnAuthComplete(sessionCookie);
    }

    static void onResumed(boolean notificationsEnabled, String deviceId) {
        if (!loaded) return;
        nativeOnResumed(notificationsEnabled, deviceId != null ? deviceId : "");
    }

    static void onAttachmentPicked(String name, String mime, byte[] bytes) {
        if (!loaded) return;
        nativeOnAttachmentPicked(name, mime, bytes);
    }

    static void onAttachmentFailed(String name, String errorCode) {
        if (!loaded) return;
        try {
            nativeOnAttachmentFailed(name != null ? name : "", errorCode != null ? errorCode : "");
        } catch (UnsatisfiedLinkError ignored) {
            // Fallback toast is already shown by WebActivity.
        }
    }

    static void onAvatarPicked(String variant, byte[] bytes, String errorCode) {
        if (!loaded) return;
        nativeOnAvatarPicked(variant, bytes, errorCode != null ? errorCode : "");
    }

    // --- Java -> Rust JNI entry points ---

    private static native void nativeSetLaunchState(
            String serverUrl,
            String initialUrl,
            String deviceId,
            int versionCode,
            String versionName,
            String appToken,
            String sessionCookie,
            boolean signedOut,
            boolean notificationsEnabled);

    private static native void nativeOnAuthComplete(String sessionCookie);

    private static native void nativeOnResumed(boolean notificationsEnabled, String deviceId);

    private static native void nativeOnAttachmentPicked(String name, String mime, byte[] bytes);

    private static native void nativeOnAttachmentFailed(String name, String errorCode);

    private static native void nativeOnAvatarPicked(String variant, byte[] bytes, String errorCode);

    // --- Rust -> Java JNI callbacks (invoked from gm_android background worker or UI thread) ---

    static void saveSessionCookie(String serverUrl, String cookie) {
        Context ctx = appContext;
        if (ctx == null) return;
        Api.saveSessionCookie(ctx, serverUrl, cookie);
    }

    static void onSignedOut(String serverUrl) {
        Context ctx = appContext;
        if (ctx != null) {
            Api.clearSessionCookie(ctx);
            Api.setSignedOut(ctx, true);
        }
        MAIN.post(() -> {
            try {
                CookieManager cm = CookieManager.getInstance();
                cm.removeAllCookies(null);
                cm.flush();
            } catch (Throwable ignored) {
                // WebView provider may be absent on minimal emulator images.
            }
        });
    }

    static void openAuthWeb(String serverUrl, String path) {
        MAIN.post(() -> {
            WebActivity activity = activeActivity;
            if (activity == null || activity.isFinishing() || activity.isDestroyed()) return;
            activity.launchAuthWeb(serverUrl, path);
        });
    }

    static void triggerSync() {
        Context ctx = appContext;
        if (ctx != null && Sync.linked(ctx)) {
            Sync.inBackground(ctx);
        }
    }

    static void notifyChatDeparted(String chatId) {
        Context ctx = appContext;
        if (ctx != null && chatId != null && !chatId.isEmpty()) {
            Sync.departed(ctx, chatId);
        }
    }

    static void openNotificationSettings() {
        MAIN.post(() -> {
            WebActivity activity = activeActivity;
            Context ctx = activity != null ? activity : appContext;
            if (ctx == null) return;
            Intent intent = new Intent(Settings.ACTION_APP_NOTIFICATION_SETTINGS)
                    .putExtra(Settings.EXTRA_APP_PACKAGE, ctx.getPackageName());
            if (activity == null) {
                intent.addFlags(Intent.FLAG_ACTIVITY_NEW_TASK);
            }
            try {
                ctx.startActivity(intent);
            } catch (Throwable ignored) {
                // Ignore if system settings cannot handle the intent.
            }
        });
    }

    static boolean areNotificationsEnabled() {
        Context ctx = appContext;
        if (ctx == null) return false;
        NotificationManager nm = ctx.getSystemService(NotificationManager.class);
        return nm != null && nm.areNotificationsEnabled();
    }

    static void openFilePicker() {
        MAIN.post(() -> {
            WebActivity activity = activeActivity;
            if (activity == null || activity.isFinishing() || activity.isDestroyed()) return;
            activity.launchAttachmentPicker();
        });
    }

    static void openAvatarPicker(String variant) {
        MAIN.post(() -> {
            WebActivity activity = activeActivity;
            if (activity == null || activity.isFinishing() || activity.isDestroyed()) return;
            activity.launchAvatarPicker(variant);
        });
    }

    /**
     * Switches Android system bar icon contrast to match the active GoodMorning theme.
     *
     * @param light {@code true} for light Day themes (dark status/nav bar icons); {@code false}
     *              for dark Night themes (crisp white status/nav bar icons).
     */
    static void setLightSystemBars(boolean light) {
        lastLightSystemBars = light;
        MAIN.post(() -> {
            WebActivity activity = activeActivity;
            if (activity == null || activity.isFinishing() || activity.isDestroyed()) return;
            activity.applyLightSystemBars(light);
        });
    }
}
