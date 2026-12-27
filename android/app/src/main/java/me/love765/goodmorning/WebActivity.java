package me.love765.goodmorning;

import android.app.NotificationManager;
import android.content.ActivityNotFoundException;
import android.content.ClipData;
import android.content.Intent;
import android.content.res.Configuration;
import android.database.Cursor;
import android.net.Uri;
import android.os.Build;
import android.os.Bundle;
import android.provider.OpenableColumns;
import android.view.View;
import android.view.Window;
import android.view.WindowInsetsController;

import java.io.ByteArrayOutputStream;
import java.io.File;
import java.io.IOException;
import java.io.InputStream;
import java.util.ArrayList;
import java.util.Collections;
import java.util.LinkedHashSet;
import java.util.List;
import java.util.Locale;
import java.util.Set;
import java.util.function.Function;

import dev.rune.RuneActivity;
import dev.rune.RuneView;

/**
 * Native Rune activity hosting GoodMorning's Rust UI (`libgoodmorning_android.so`) while
 * preserving Android deep links, encrypted Keystore auth bridging over in-memory JNI, dedicated
 * in-app {@link AuthWebActivity} sign-in, document picker uploads, widget sync on stop, and
 * OEM file-chooser URI helpers shared with {@link AskActivity}.
 */
public class WebActivity extends RuneActivity {
    private static final int REQ_AUTH = 0x4701;
    private static final int REQ_ATTACHMENT = 0x4702;
    private static final int REQ_AVATAR = 0x4703;
    private static final int MAX_ATTACHMENT_BYTES = 50 * 1024 * 1024;
    private static final int MAX_AVATAR_BYTES = 5 * 1024 * 1024;
    private static final String LEGACY_AUTH_FILE = "gm_android_auth.json";
    private static final String STATE_PENDING_AVATAR_VARIANT = "gm_pending_avatar_variant";

    /** The conversation the activity was opened to, so leaving it starts its away timer. */
    private String shownChat;
    /** Last system-bar icon contrast requested by the active Rust theme (true = dark icons on light bg). */
    private Boolean lastLightSystemBars;
    /** Active avatar upload slot (`day`, `night`, or `profile`) while the image picker is open. */
    private String pendingAvatarVariant;

    @Override
    protected String nativeLibraryName() {
        return "goodmorning_android";
    }

    @Override
    protected void onCreate(Bundle state) {
        if (state != null) {
            pendingAvatarVariant = state.getString(STATE_PENDING_AVATAR_VARIANT);
        }
        // Delete any legacy plaintext auth file from earlier builds immediately.
        new File(getFilesDir(), LEGACY_AUTH_FILE).delete();

        Intent launchIntent = getIntent();
        String server = resolveServerOrigin(launchIntent);
        String initialUrl = resolveInitialUrl(launchIntent);
        shownChat = chatOf(initialUrl);

        String deviceId = Sync.cached(this).optString("device", "");
        if (!deviceId.matches("[a-f0-9]{16}")) {
            deviceId = "";
        }
        boolean signedOut = Api.isSignedOut(this);
        String appToken = Api.token(this);
        String sessionCookie = signedOut ? null : Api.sessionCookie(this, server);
        NotificationManager nm = getSystemService(NotificationManager.class);
        boolean notificationsEnabled = nm != null && nm.areNotificationsEnabled();

        // Pass all launch & auth state strictly in memory over JNI before Rune boots.
        GmBridge.setLaunchState(
                this,
                server,
                initialUrl,
                deviceId,
                BuildConfig.VERSION_CODE,
                BuildConfig.VERSION_NAME,
                appToken,
                sessionCookie,
                signedOut,
                notificationsEnabled);

        super.onCreate(state);
    }

    @Override
    protected void onSaveInstanceState(Bundle outState) {
        super.onSaveInstanceState(outState);
        if (pendingAvatarVariant != null && !pendingAvatarVariant.isEmpty()) {
            outState.putString(STATE_PENDING_AVATAR_VARIANT, pendingAvatarVariant);
        }
    }

    @Override
    protected void onResume() {
        super.onResume();
        GmBridge.attach(this);
        if (lastLightSystemBars != null) {
            applyLightSystemBars(lastLightSystemBars);
        }
        NotificationManager nm = getSystemService(NotificationManager.class);
        String deviceId = Sync.cached(this).optString("device", "");
        if (!deviceId.matches("[a-f0-9]{16}")) {
            deviceId = "";
        }
        GmBridge.onResumed(nm != null && nm.areNotificationsEnabled(), deviceId);
    }

    @Override
    public void onConfigurationChanged(Configuration newConfig) {
        super.onConfigurationChanged(newConfig);
        if (lastLightSystemBars != null) {
            applyLightSystemBars(lastLightSystemBars);
        }
    }

    @Override
    protected void onNewIntent(Intent intent) {
        super.onNewIntent(intent);
        setIntent(intent);
        String url = resolveInitialUrl(intent);
        String nextChat = chatOf(url);
        if (shownChat != null && !shownChat.equals(nextChat)) {
            Sync.departed(this, shownChat);
        }
        shownChat = nextChat;
        if (url != null && !url.isEmpty()) {
            getRuneView().handleOpenUrl(url);
        }
    }

    /** Colors and ticks chosen in the app reach the widgets as soon as the app leaves the screen. */
    @Override
    protected void onStop() {
        if (shownChat != null) {
            Sync.departed(this, shownChat);
        }
        if (!isChangingConfigurations() && Sync.linked(this)) {
            Sync.inBackground(this);
        }
        super.onStop();
    }

    @Override
    protected void onDestroy() {
        GmBridge.detach(this);
        super.onDestroy();
    }

    void launchAuthWeb(String serverUrl, String path) {
        Intent intent = new Intent(this, AuthWebActivity.class)
                .putExtra(AuthWebActivity.EXTRA_SERVER_URL, serverUrl)
                .putExtra(AuthWebActivity.EXTRA_AUTH_PATH, path);
        try {
            startActivityForResult(intent, REQ_AUTH);
        } catch (ActivityNotFoundException ignored) {
            // Activity declared in manifest.
        }
    }

    void launchAttachmentPicker() {
        Intent intent = new Intent(Intent.ACTION_OPEN_DOCUMENT)
                .addCategory(Intent.CATEGORY_OPENABLE)
                .setType("*/*")
                .addFlags(Intent.FLAG_GRANT_READ_URI_PERMISSION);
        try {
            startActivityForResult(intent, REQ_ATTACHMENT);
        } catch (ActivityNotFoundException | SecurityException ignored) {
            // Ignore when no document picker exists on the device.
        }
    }

    void launchAvatarPicker(String variant) {
        pendingAvatarVariant = (variant == null || variant.trim().isEmpty()) ? "night" : variant.trim();
        Intent intent = new Intent(Intent.ACTION_OPEN_DOCUMENT)
                .addCategory(Intent.CATEGORY_OPENABLE)
                .setType("image/*")
                .putExtra(Intent.EXTRA_MIME_TYPES, new String[] {"image/png", "image/jpeg", "image/webp"})
                .addFlags(Intent.FLAG_GRANT_READ_URI_PERMISSION);
        try {
            startActivityForResult(intent, REQ_AVATAR);
        } catch (ActivityNotFoundException | SecurityException ignored) {
            // Ignore when no document picker exists on the device.
        }
    }

    /**
     * Updates status-bar and navigation-bar icon polarity on the UI thread via {@link RuneView}
     * (so configuration changes/rotations stay in sync) with a direct Window fallback, ensuring
     * dark Night themes show crisp white system icons and light Day themes show dark icons.
     */
    @SuppressWarnings("deprecation")
    void applyLightSystemBars(boolean light) {
        lastLightSystemBars = light;
        RuneView view = getRuneView();
        if (view != null) {
            view.setColorScheme(light ? RuneView.COLOR_SCHEME_LIGHT : RuneView.COLOR_SCHEME_DARK);
        }
        Window window = getWindow();
        if (window == null) return;
        View decor = window.getDecorView();
        if (decor == null) return;
        if (Build.VERSION.SDK_INT >= Build.VERSION_CODES.R) {
            WindowInsetsController controller = window.getInsetsController();
            if (controller != null) {
                int mask = WindowInsetsController.APPEARANCE_LIGHT_STATUS_BARS
                        | WindowInsetsController.APPEARANCE_LIGHT_NAVIGATION_BARS;
                controller.setSystemBarsAppearance(light ? mask : 0, mask);
            }
        } else {
            int flags = decor.getSystemUiVisibility();
            int lightFlags = View.SYSTEM_UI_FLAG_LIGHT_STATUS_BAR;
            if (Build.VERSION.SDK_INT >= Build.VERSION_CODES.O) {
                lightFlags |= View.SYSTEM_UI_FLAG_LIGHT_NAVIGATION_BAR;
            }
            if (light) {
                flags |= lightFlags;
            } else {
                flags &= ~lightFlags;
            }
            decor.setSystemUiVisibility(flags);
        }
    }

    @Override
    @SuppressWarnings("deprecation")
    protected void onActivityResult(int requestCode, int resultCode, Intent data) {
        if (requestCode == REQ_AUTH) {
            if (resultCode == RESULT_OK && data != null) {
                String cookie = data.getStringExtra(AuthWebActivity.RESULT_SESSION_COOKIE);
                if (cookie != null && !cookie.isEmpty()) {
                    GmBridge.onAuthComplete(cookie);
                }
            }
            return;
        }
        if (requestCode == REQ_ATTACHMENT) {
            if (resultCode == RESULT_OK && data != null) {
                List<Uri> picked = extractUris(data, false);
                if (!picked.isEmpty()) {
                    Uri uri = picked.get(0);
                    new Thread(() -> readAndDeliverAttachment(uri), "gm-attachment-read").start();
                }
            }
            return;
        }
        if (requestCode == REQ_AVATAR) {
            String variant = pendingAvatarVariant;
            pendingAvatarVariant = null;
            if (resultCode == RESULT_OK && data != null && variant != null && !variant.trim().isEmpty()) {
                List<Uri> picked = extractUris(data, false);
                if (!picked.isEmpty()) {
                    Uri uri = picked.get(0);
                    final String chosenVariant = variant.trim();
                    new Thread(() -> readAndDeliverAvatar(chosenVariant, uri), "gm-avatar-read").start();
                }
            }
            return;
        }
        super.onActivityResult(requestCode, resultCode, data);
    }

    private void readAndDeliverAvatar(String variant, Uri uri) {
        try (InputStream in = getContentResolver().openInputStream(uri)) {
            if (in == null) {
                GmBridge.onAvatarPicked(variant, new byte[0], "unreadable");
                return;
            }
            ByteArrayOutputStream out = new ByteArrayOutputStream();
            byte[] buf = new byte[16384];
            int total = 0;
            for (int n; (n = in.read(buf)) != -1; ) {
                total += n;
                if (total > MAX_AVATAR_BYTES) {
                    GmBridge.onAvatarPicked(variant, new byte[0], "too_large");
                    return;
                }
                out.write(buf, 0, n);
            }
            byte[] data = out.toByteArray();
            if (data.length == 0) {
                GmBridge.onAvatarPicked(variant, new byte[0], "unreadable");
            } else {
                GmBridge.onAvatarPicked(variant, data, "");
            }
        } catch (IOException | SecurityException ignored) {
            GmBridge.onAvatarPicked(variant, new byte[0], "unreadable");
        }
    }

    private void readAndDeliverAttachment(Uri uri) {
        String name = queryDisplayName(uri);
        String mime = getContentResolver().getType(uri);
        try (InputStream in = getContentResolver().openInputStream(uri)) {
            if (in == null) return;
            ByteArrayOutputStream out = new ByteArrayOutputStream();
            byte[] buf = new byte[16384];
            int total = 0;
            for (int n; (n = in.read(buf)) != -1; ) {
                total += n;
                if (total > MAX_ATTACHMENT_BYTES) return;
                out.write(buf, 0, n);
            }
            GmBridge.onAttachmentPicked(name, mime, out.toByteArray());
        } catch (IOException | SecurityException ignored) {
            // Best-effort attachment read.
        }
    }

    private String queryDisplayName(Uri uri) {
        try (Cursor cursor = getContentResolver().query(
                uri, new String[] {OpenableColumns.DISPLAY_NAME}, null, null, null)) {
            if (cursor != null && cursor.moveToFirst()) {
                String val = cursor.getString(0);
                if (val != null && !val.trim().isEmpty()) {
                    return val.trim();
                }
            }
        } catch (RuntimeException ignored) {
            // Fallback below.
        }
        String last = uri.getLastPathSegment();
        return last == null || last.trim().isEmpty() ? "attachment" : last.trim();
    }

    private String resolveServerOrigin(Intent intent) {
        if (BuildConfig.DEBUG && intent != null) {
            String override = intent.getStringExtra("server_url");
            if (isLoopbackOrigin(override)) {
                return trimTrailingSlash(override.trim());
            }
            Uri data = intent.getData();
            if (data != null && data.getScheme() != null && data.getAuthority() != null) {
                String candidate = data.getScheme().toLowerCase(Locale.ROOT) + "://" + data.getAuthority();
                if (isLoopbackOrigin(candidate)) {
                    return candidate;
                }
            }
        }
        String saved = Server.get(this);
        if (saved != null && !saved.trim().isEmpty()) {
            return trimTrailingSlash(saved.trim());
        }
        return Server.DEFAULT;
    }

    private String resolveInitialUrl(Intent intent) {
        String server = resolveServerOrigin(intent);
        if (intent == null) {
            return server + "/gm";
        }
        if (BuildConfig.DEBUG) {
            String route = intent.getStringExtra("route");
            if (route != null && !route.trim().isEmpty()) {
                String clean = route.trim();
                return clean.startsWith("/") ? server + clean : clean;
            }
        }
        Uri data = intent.getData();
        if (data != null) {
            if (own(data, server)) {
                return data.toString();
            }
            if ("goodmorning".equalsIgnoreCase(data.getScheme())) {
                return data.toString();
            }
        }
        return server + "/gm";
    }

    /** True only for loopback/emulator origins (`127.0.0.1`, `localhost`, `10.0.2.2`). */
    static boolean isLoopbackOrigin(String raw) {
        if (raw == null) return false;
        String trimmed = raw.trim();
        if (trimmed.isEmpty()) return false;
        Uri uri = Uri.parse(trimmed);
        String scheme = uri.getScheme();
        String host = uri.getHost();
        if (scheme == null || host == null) return false;
        if (!"http".equalsIgnoreCase(scheme) && !"https".equalsIgnoreCase(scheme)) return false;
        if (uri.getUserInfo() != null) return false;
        String lowerHost = host.toLowerCase(Locale.ROOT);
        return "127.0.0.1".equals(lowerHost)
                || "localhost".equals(lowerHost)
                || "10.0.2.2".equals(lowerHost);
    }

    private static String trimTrailingSlash(String origin) {
        int end = origin.length();
        while (end > 0 && origin.charAt(end - 1) == '/') {
            end--;
        }
        return origin.substring(0, end);
    }

    private static boolean own(Uri uri, String serverOrigin) {
        if (uri == null || serverOrigin == null) return false;
        Uri server = Uri.parse(serverOrigin);
        return server.getScheme() != null
                && server.getScheme().equalsIgnoreCase(uri.getScheme())
                && server.getAuthority() != null
                && server.getAuthority().equalsIgnoreCase(uri.getAuthority());
    }

    /** Extracts unique non-null URIs from ClipData, falling back to getData() or getDataString(). */
    static List<Uri> extractUris(Intent data, boolean multiple) {
        if (data == null) return Collections.emptyList();
        List<Uri> clip = null;
        ClipData items = data.getClipData();
        if (items != null) {
            clip = new ArrayList<>(items.getItemCount());
            for (int i = 0; i < items.getItemCount(); i++) clip.add(items.getItemAt(i).getUri());
        }
        Uri single = data.getData();
        if (single == null) {
            String raw = data.getDataString();
            if (raw != null && !raw.isEmpty()) single = Uri.parse(raw);
        }
        return selectPicked(clip, single, multiple);
    }

    /** Pure selection logic: prefers non-null unique ClipData items, falls back to single, caps to 1 unless multiple. */
    static <T> List<T> selectPicked(List<T> clip, T single, boolean multiple) {
        Set<T> unique = new LinkedHashSet<>();
        if (clip != null) {
            for (T item : clip) if (item != null) unique.add(item);
        }
        if (unique.isEmpty() && single != null) unique.add(single);
        if (unique.isEmpty()) return Collections.emptyList();
        List<T> result = new ArrayList<>(unique);
        return multiple || result.size() == 1 ? result : result.subList(0, 1);
    }

    /**
     * Normalizes acceptTypes into MIME types for Intent.setType / EXTRA_MIME_TYPES.
     * Returns an empty array when unrestricted (wildcard) or when any token cannot be mapped safely.
     */
    static String[] normalizeAcceptTypes(String[] acceptTypes, Function<String, String> extensionToMime) {
        if (acceptTypes == null || acceptTypes.length == 0) return new String[0];
        Set<String> mimes = new LinkedHashSet<>();
        for (String raw : acceptTypes) {
            if (raw == null) continue;
            for (String part : raw.split(",")) {
                String token = part.trim().toLowerCase(Locale.ROOT);
                if (token.isEmpty()) continue;
                if ("*/*".equals(token)) return new String[0];
                if (token.startsWith(".")) {
                    String mapped = token.length() > 1 && extensionToMime != null
                            ? extensionToMime.apply(token.substring(1)) : null;
                    if (mapped == null || mapped.isEmpty() || "*/*".equals(mapped)) return new String[0];
                    token = mapped.toLowerCase(Locale.ROOT);
                }
                if (!token.matches("[a-z0-9.+-]+/(?:\\*|[a-z0-9.+-]+)")) return new String[0];
                mimes.add(token);
            }
        }
        return mimes.toArray(new String[0]);
    }

    /** Chooses the primary Intent MIME type: single type, shared major wildcard (e.g. image), or wildcard. */
    static String primaryMimeType(String[] mimes) {
        if (mimes == null || mimes.length == 0) return "*/*";
        if (mimes.length == 1) return mimes[0];
        String major = mimes[0].substring(0, mimes[0].indexOf('/'));
        for (int i = 1; i < mimes.length; i++) {
            if (!mimes[i].startsWith(major + "/")) return "*/*";
        }
        return major + "/*";
    }

    /** The conversation a /chat?id= address shows, or null. */
    static String chatOf(String url) {
        if (url == null || url.isEmpty()) return null;
        Uri page = Uri.parse(url);
        String id = page.getQueryParameter("id");
        if ("/chat".equals(page.getPath()) && id != null && id.matches("[a-f0-9]{32}")) {
            return id;
        }
        String next = page.getQueryParameter("next");
        if (next != null && !next.isEmpty()) {
            Uri nested = Uri.parse(next);
            String nestedId = nested.getQueryParameter("id");
            if ("/chat".equals(nested.getPath()) && nestedId != null && nestedId.matches("[a-f0-9]{32}")) {
                return nestedId;
            }
        }
        return null;
    }
}
