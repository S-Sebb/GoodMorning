package me.love765.goodmorning;

import android.content.Context;
import android.content.SharedPreferences;
import android.security.keystore.KeyGenParameterSpec;
import android.security.keystore.KeyProperties;
import android.util.Base64;

import org.json.JSONException;
import org.json.JSONObject;

import java.io.ByteArrayOutputStream;
import java.io.IOException;
import java.io.InputStream;
import java.io.OutputStream;
import java.net.HttpURLConnection;
import java.net.URL;
import java.net.URLEncoder;
import java.nio.charset.StandardCharsets;
import java.security.GeneralSecurityException;
import java.security.KeyStore;

import javax.crypto.Cipher;
import javax.crypto.KeyGenerator;
import javax.crypto.SecretKey;
import javax.crypto.spec.GCMParameterSpec;

/** The server's app API and this phone's app token, kept encrypted by a key that never leaves the phone. */
final class Api {
    private static final String KEY = "goodmorning-app-token";

    /** An answer other than success; 403 means the link was revoked. */
    static final class Failure extends IOException {
        final int status;
        final String error;

        Failure(int status, String error) {
            super("HTTP " + status);
            this.status = status;
            this.error = error;
        }
    }

    private Api() {}

    private static SharedPreferences prefs(Context context) {
        return context.getSharedPreferences("link", Context.MODE_PRIVATE);
    }

    private static SecretKey key() throws GeneralSecurityException, IOException {
        KeyStore store = KeyStore.getInstance("AndroidKeyStore");
        store.load(null);
        if (store.containsAlias(KEY)) return (SecretKey) store.getKey(KEY, null);
        KeyGenerator generator = KeyGenerator.getInstance(KeyProperties.KEY_ALGORITHM_AES, "AndroidKeyStore");
        generator.init(new KeyGenParameterSpec.Builder(KEY, KeyProperties.PURPOSE_ENCRYPT | KeyProperties.PURPOSE_DECRYPT)
                .setBlockModes(KeyProperties.BLOCK_MODE_GCM)
                .setEncryptionPaddings(KeyProperties.ENCRYPTION_PADDING_NONE)
                .build());
        return generator.generateKey();
    }

    static void saveToken(Context context, String token) throws GeneralSecurityException, IOException {
        Cipher cipher = Cipher.getInstance("AES/GCM/NoPadding");
        cipher.init(Cipher.ENCRYPT_MODE, key());
        String sealed = Base64.encodeToString(cipher.getIV(), Base64.NO_WRAP) + ":"
                + Base64.encodeToString(cipher.doFinal(token.getBytes(StandardCharsets.UTF_8)), Base64.NO_WRAP);
        prefs(context).edit().putString("token", sealed).putString("server", Server.get(context)).apply();
    }

    /** The token for the current server, or null when this phone is not linked to it. */
    static String token(Context context) {
        SharedPreferences prefs = prefs(context);
        String sealed = prefs.getString("token", null);
        if (sealed == null || !sealed.contains(":") || !String.valueOf(Server.get(context)).equals(prefs.getString("server", null))) return null;
        try {
            String[] parts = sealed.split(":");
            Cipher cipher = Cipher.getInstance("AES/GCM/NoPadding");
            cipher.init(Cipher.DECRYPT_MODE, key(), new GCMParameterSpec(128, Base64.decode(parts[0], Base64.NO_WRAP)));
            return new String(cipher.doFinal(Base64.decode(parts[1], Base64.NO_WRAP)), StandardCharsets.UTF_8);
        } catch (GeneralSecurityException | IOException | IllegalArgumentException error) {
            return null;
        }
    }

    static void forget(Context context) {
        prefs(context).edit().clear().apply();
    }

    private static SharedPreferences sessionPrefs(Context context) {
        return context.getSharedPreferences("auth_session", Context.MODE_PRIVATE);
    }

    /** Encrypts and stores the native Rust session cookie under AndroidKeyStore for {@code origin}. */
    static void saveSessionCookie(Context context, String origin, String cookie) {
        if (origin == null || origin.isEmpty() || cookie == null || cookie.isEmpty()) return;
        try {
            Cipher cipher = Cipher.getInstance("AES/GCM/NoPadding");
            cipher.init(Cipher.ENCRYPT_MODE, key());
            String sealed = Base64.encodeToString(cipher.getIV(), Base64.NO_WRAP) + ":"
                    + Base64.encodeToString(cipher.doFinal(cookie.getBytes(StandardCharsets.UTF_8)), Base64.NO_WRAP);
            sessionPrefs(context).edit()
                    .putString("cookie", sealed)
                    .putString("server", origin)
                    .putBoolean("signed_out", false)
                    .apply();
        } catch (GeneralSecurityException | IOException ignored) {
            // Best-effort persistence; the in-memory session remains active.
        }
    }

    /** Returns the decrypted session cookie for {@code origin}, or null when absent or mismatched. */
    static String sessionCookie(Context context, String origin) {
        SharedPreferences prefs = sessionPrefs(context);
        if (prefs.getBoolean("signed_out", false)) return null;
        String sealed = prefs.getString("cookie", null);
        if (sealed == null || !sealed.contains(":") || !String.valueOf(origin).equals(prefs.getString("server", null))) {
            return null;
        }
        try {
            String[] parts = sealed.split(":");
            Cipher cipher = Cipher.getInstance("AES/GCM/NoPadding");
            cipher.init(Cipher.DECRYPT_MODE, key(), new GCMParameterSpec(128, Base64.decode(parts[0], Base64.NO_WRAP)));
            return new String(cipher.doFinal(Base64.decode(parts[1], Base64.NO_WRAP)), StandardCharsets.UTF_8);
        } catch (GeneralSecurityException | IOException | IllegalArgumentException error) {
            return null;
        }
    }

    static void clearSessionCookie(Context context) {
        sessionPrefs(context).edit().remove("cookie").remove("server").apply();
    }

    static boolean isSignedOut(Context context) {
        return sessionPrefs(context).getBoolean("signed_out", false);
    }

    static void setSignedOut(Context context, boolean signedOut) {
        sessionPrefs(context).edit().putBoolean("signed_out", signedOut).apply();
    }

    private static HttpURLConnection connect(Context context, String method, String path, int readTimeout, String... headers)
            throws IOException {
        HttpURLConnection connection = (HttpURLConnection) new URL(Server.get(context) + path).openConnection();
        connection.setConnectTimeout(15000);
        connection.setReadTimeout(readTimeout);
        connection.setInstanceFollowRedirects(false);
        connection.setRequestMethod(method);
        connection.setRequestProperty("Accept", "application/json");
        for (int i = 0; i + 1 < headers.length; i += 2) connection.setRequestProperty(headers[i], headers[i + 1]);
        return connection;
    }

    /** Drains and closes an HTTP stream so keep-alive sockets can return cleanly to the pool. */
    private static boolean drainAndClose(InputStream input, int limit) {
        if (input == null) return true;
        try (InputStream in = input) {
            byte[] buffer = new byte[8192];
            int total = 0;
            for (int n; (n = in.read(buffer)) != -1; ) {
                total += n;
                if (total > limit) return false;
            }
            return true;
        } catch (IOException error) {
            return false;
        }
    }

    /** headers are name/value pairs. */
    private static JSONObject request(Context context, String method, String path, JSONObject body, String... headers)
            throws IOException, JSONException {
        HttpURLConnection connection = connect(context, method, path, 20000, headers);
        boolean clean = false;
        try {
            if (body != null) {
                byte[] raw = body.toString().getBytes(StandardCharsets.UTF_8);
                connection.setDoOutput(true);
                connection.setRequestProperty("Content-Type", "application/json");
                connection.setFixedLengthStreamingMode(raw.length);
                try (OutputStream out = connection.getOutputStream()) {
                    out.write(raw);
                }
            }
            JSONObject result = answer(connection);
            clean = true;
            return result;
        } catch (Failure failure) {
            // answer() already drained and closed the response/error stream before throwing Failure.
            clean = true;
            throw failure;
        } finally {
            if (!clean) connection.disconnect();
        }
    }

    /** Selects the HTTP body stream by status code, matching {@link #answer(HttpURLConnection)}. */
    static InputStream bodyStream(HttpURLConnection connection, int status) throws IOException {
        return status < 400 ? connection.getInputStream() : connection.getErrorStream();
    }

    private static JSONObject answer(HttpURLConnection connection) throws IOException, JSONException {
        int status = connection.getResponseCode();
        InputStream stream = bodyStream(connection, status);
        String text = stream == null ? "" : Server.read(stream, 4 << 20);
        if (status >= 300) {
            String error = "";
            try {
                error = new JSONObject(text).optString("error");
            } catch (JSONException ignored) {
                // Not every failure has a JSON body.
            }
            throw new Failure(status, error);
        }
        JSONObject result = new JSONObject(text);
        // The server's clock, so the phone can tell the account's time even when its own clock is off.
        if (connection.getDate() > 0) result.put("server_time", connection.getDate());
        return result;
    }

    /**
     * Streams one chat attachment of exactly size bytes to the account's uploads, as the browser does before
     * sending a message; the same ID and file again is accepted, so a retry is safe.
     */
    static JSONObject upload(Context context, String token, Attachment file, InputStream in) throws IOException, JSONException {
        HttpURLConnection connection = connect(context, "POST", "/api/app/chat-uploads/" + file.id + "?name="
                + URLEncoder.encode(file.name, "UTF-8").replace("+", "%20"), 60000,
                "X-GoodMorning-App", token, "Content-Type", "application/octet-stream");
        connection.setDoOutput(true);
        connection.setFixedLengthStreamingMode(file.size);
        boolean clean = false;
        try (in) {
            try (OutputStream out = connection.getOutputStream()) {
                file.copy(in, out);
            }
            JSONObject result = answer(connection);
            clean = true;
            return result;
        } catch (Failure failure) {
            // answer() already drained and closed the response/error stream before throwing Failure.
            clean = true;
            throw failure;
        } finally {
            if (!clean) connection.disconnect();
        }
    }

    static JSONObject pair(Context context, String label) throws IOException, JSONException {
        return request(context, "POST", "/api/app/pair", new JSONObject().put("label", label));
    }

    static JSONObject claim(Context context, String secret) throws IOException, JSONException {
        return request(context, "GET", "/api/app/pair", null, "X-GoodMorning-Pairing", secret);
    }

    /** The summary, with the server's clock as "server_time"; the app also says it posts notifications itself, as the website lists it then. */
    static JSONObject sync(Context context, String token, long after) throws IOException, JSONException {
        return request(context, "GET", "/api/app/sync?after=" + after, null, "X-GoodMorning-App", token, "X-GoodMorning-Notify", "app");
    }

    /** A sign-in cookie for the app's WebView, for a phone whose sign-in stayed in Chrome. */
    static JSONObject signin(Context context, String token) throws IOException, JSONException {
        return request(context, "POST", "/api/app/signin", new JSONObject(), "X-GoodMorning-App", token);
    }

    /** The account's uploaded portrait, as PNG bytes. */
    static byte[] portrait(Context context, String token, String path) throws IOException {
        HttpURLConnection connection = (HttpURLConnection) new URL(Server.get(context) + "/api/app/avatar?path="
                + URLEncoder.encode(path, "UTF-8")).openConnection();
        connection.setConnectTimeout(15000);
        connection.setReadTimeout(20000);
        connection.setRequestProperty("X-GoodMorning-App", token);
        boolean clean = false;
        try {
            int status = connection.getResponseCode();
            if (status != 200) {
                try {
                    clean = drainAndClose(bodyStream(connection, status), 65536);
                } catch (IOException ignored) {
                    clean = false;
                }
                throw new Failure(status, "");
            }
            try (InputStream in = connection.getInputStream()) {
                ByteArrayOutputStream out = new ByteArrayOutputStream();
                byte[] buffer = new byte[16384];
                for (int n; (n = in.read(buffer)) != -1; ) {
                    out.write(buffer, 0, n);
                    if (out.size() > 8 << 20) throw new IOException("Portrait too large");
                }
                clean = true;
                return out.toByteArray();
            }
        } finally {
            if (!clean) connection.disconnect();
        }
    }

    /** Starts preparing today's gm or gn briefing; it may start paid model work. */
    static JSONObject generate(Context context, String token, String kind) throws IOException, JSONException {
        return request(context, "POST", "/api/app/generate", new JSONObject().put("kind", kind), "X-GoodMorning-App", token);
    }

    /** id stays the same for one draft, so sending it again is not a second message; attachments are uploaded IDs. */
    static JSONObject chat(Context context, String token, String id, String text, String chat, java.util.List<String> attachments)
            throws IOException, JSONException {
        JSONObject body = new JSONObject().put("id", id).put("text", text);
        if (chat != null) body.put("chat", chat);
        if (!attachments.isEmpty()) body.put("attachments", new org.json.JSONArray(attachments));
        return request(context, "POST", "/api/app/chat", body, "X-GoodMorning-App", token);
    }

    /**
     * The user's tap on the confirm button for the change the widget showed (website language, a device's
     * notifications off, or unlinking a phone); the server applies that one request at most once.
     */
    static JSONObject confirm(Context context, String token, String chat, int seq) throws IOException, JSONException {
        return request(context, "POST", "/api/app/confirm", new JSONObject().put("chat", chat).put("seq", seq),
                "X-GoodMorning-App", token);
    }

    /** Ticks one of today's to-dos done or back, like the evening check-in's Done; no model runs. */
    static JSONObject tick(Context context, String token, JSONObject tick) throws IOException, JSONException {
        return request(context, "POST", "/api/app/schedule/tick", tick, "X-GoodMorning-App", token);
    }

    /** Saves one quick note word for word; empty text deletes it. No model runs. */
    static JSONObject note(Context context, String token, JSONObject note) throws IOException, JSONException {
        return request(context, "POST", "/api/app/note", note, "X-GoodMorning-App", token);
    }

    /** The account's newest quick notes with their sorting state. */
    static JSONObject notes(Context context, String token) throws IOException, JSONException {
        return request(context, "GET", "/api/app/notes", null, "X-GoodMorning-App", token);
    }

    /** Starts a Secretary conversation that sorts the waiting notes; it starts paid model work. */
    static JSONObject sort(Context context, String token) throws IOException, JSONException {
        return request(context, "POST", "/api/app/notes/sort", new JSONObject(), "X-GoodMorning-App", token);
    }
}
