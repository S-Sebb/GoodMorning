package me.love765.goodmorning;

import android.content.ClipData;
import android.content.Intent;
import android.net.Uri;
import android.os.Bundle;
import android.webkit.CookieManager;

import org.json.JSONException;
import org.json.JSONObject;

import java.io.File;
import java.io.FileOutputStream;
import java.io.IOException;
import java.nio.charset.StandardCharsets;
import java.util.ArrayList;
import java.util.Collections;
import java.util.LinkedHashSet;
import java.util.List;
import java.util.Locale;
import java.util.Set;
import java.util.function.Function;

import dev.rune.RuneActivity;

/**
 * Native Rune activity hosting GoodMorning's Rust UI (`libgoodmorning_android.so`) while
 * preserving Android deep links, linked-phone auth bridging, widget sync on pause/stop, and
 * OEM file-chooser URI helpers shared with {@link AskActivity}.
 */
public class WebActivity extends RuneActivity {
    private static final String LAUNCH_CONFIG_FILE = "gm_android_launch.json";
    private static final String AUTH_CONFIG_FILE = "gm_android_auth.json";

    /** The conversation the activity was opened to, so leaving it starts its away timer. */
    private String shownChat;

    @Override
    protected String nativeLibraryName() {
        return "goodmorning_android";
    }

    @Override
    protected void onCreate(Bundle state) {
        Intent launchIntent = getIntent();
        writeLaunchConfigs(launchIntent);
        shownChat = chatOf(resolveInitialUrl(launchIntent));
        super.onCreate(state);
    }

    @Override
    protected void onNewIntent(Intent intent) {
        super.onNewIntent(intent);
        setIntent(intent);
        writeLaunchConfigs(intent);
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

    private String resolveServerOrigin(Intent intent) {
        if (BuildConfig.DEBUG && intent != null) {
            String override = intent.getStringExtra("server_url");
            if (override != null && !override.trim().isEmpty()) {
                return trimTrailingSlash(override.trim());
            }
            Uri data = intent.getData();
            if (data != null && ("http".equalsIgnoreCase(data.getScheme())
                    || "https".equalsIgnoreCase(data.getScheme()))
                    && data.getAuthority() != null) {
                return data.getScheme().toLowerCase(Locale.ROOT) + "://" + data.getAuthority();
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

    private void writeLaunchConfigs(Intent intent) {
        String server = resolveServerOrigin(intent);
        String initialUrl = resolveInitialUrl(intent);
        String deviceId = Sync.cached(this).optString("device", "");

        JSONObject launch = new JSONObject();
        try {
            launch.put("server_url", server);
            launch.put("initial_url", initialUrl);
            if (deviceId.matches("[a-f0-9]{16}")) {
                launch.put("device_id", deviceId);
            }
            launch.put("app_version_code", BuildConfig.VERSION_CODE);
            launch.put("app_version_name", BuildConfig.VERSION_NAME);
        } catch (JSONException ignored) {
            // Fixed keys only.
        }
        writePrivateFileAtomic(LAUNCH_CONFIG_FILE, launch.toString());

        String token = Api.token(this);
        String cookie = null;
        try {
            cookie = CookieManager.getInstance().getCookie(server);
        } catch (Throwable ignored) {
            // WebView provider may be absent on minimal emulator images; Rust handles token signin.
        }
        JSONObject auth = new JSONObject();
        try {
            if (token != null && !token.isEmpty()) {
                auth.put("app_token", token);
            }
            if (cookie != null && !cookie.isEmpty()) {
                auth.put("cookie", cookie);
            }
        } catch (JSONException ignored) {
            // Fixed keys only.
        }
        if (auth.length() > 0) {
            writePrivateFileAtomic(AUTH_CONFIG_FILE, auth.toString());
        } else {
            new File(getFilesDir(), AUTH_CONFIG_FILE).delete();
        }
    }

    private void writePrivateFileAtomic(String name, String contents) {
        File dir = getFilesDir();
        File tmp = new File(dir, "." + name + ".tmp");
        File dst = new File(dir, name);
        try (FileOutputStream out = new FileOutputStream(tmp)) {
            out.write(contents.getBytes(StandardCharsets.UTF_8));
            out.getFD().sync();
        } catch (IOException ignored) {
            tmp.delete();
            return;
        }
        if (!tmp.renameTo(dst)) {
            tmp.delete();
        }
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
