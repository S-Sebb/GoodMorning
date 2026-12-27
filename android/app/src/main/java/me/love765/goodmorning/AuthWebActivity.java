package me.love765.goodmorning;

import android.app.Activity;
import android.content.Intent;
import android.net.Uri;
import android.os.Bundle;
import android.webkit.CookieManager;
import android.webkit.WebResourceRequest;
import android.webkit.WebSettings;
import android.webkit.WebView;
import android.webkit.WebViewClient;

/**
 * Dedicated same-origin WebView strictly limited to `/login` and `/password` authentication flows.
 *
 * Never renders general GoodMorning app pages: as soon as authentication succeeds and a
 * `__Host-GoodMorning` session cookie is present after leaving the auth page, it saves the cookie
 * encrypted in AndroidKeyStore, returns it in memory to {@link WebActivity}, and finishes.
 */
public class AuthWebActivity extends Activity {
    static final String EXTRA_SERVER_URL = "server_url";
    static final String EXTRA_AUTH_PATH = "auth_path";
    static final String RESULT_SESSION_COOKIE = "session_cookie";
    private static final String SESSION_COOKIE_PREFIX = "__Host-GoodMorning=";

    private WebView web;
    private String serverOrigin;
    private String initialPath;
    private boolean completed;

    @Override
    protected void onCreate(Bundle state) {
        super.onCreate(state);
        Intent intent = getIntent();
        String rawServer = intent == null ? null : intent.getStringExtra(EXTRA_SERVER_URL);
        serverOrigin = resolveAllowedOrigin(rawServer, Server.get(this), BuildConfig.DEBUG);
        if (serverOrigin == null) {
            setResult(RESULT_CANCELED);
            finish();
            return;
        }
        String requested = intent.getStringExtra(EXTRA_AUTH_PATH);
        initialPath = "/password".equals(requested) || "/change-password".equals(requested)
                ? "/password"
                : "/login";

        web = new WebView(this);
        setContentView(web);

        WebSettings settings = web.getSettings();
        settings.setJavaScriptEnabled(true);
        settings.setDomStorageEnabled(false);
        settings.setAllowFileAccess(false);
        settings.setAllowContentAccess(false);
        settings.setUserAgentString(
                settings.getUserAgentString() + " GoodMorningApp/" + BuildConfig.VERSION_NAME);

        CookieManager cookies = CookieManager.getInstance();
        cookies.setAcceptCookie(true);
        cookies.setAcceptThirdPartyCookies(web, false);

        // Seed existing session cookie when changing password so `/password` recognizes the session.
        if ("/password".equals(initialPath)) {
            String existing = Api.sessionCookie(this, serverOrigin);
            if (existing != null && !existing.isEmpty()) {
                cookies.setCookie(serverOrigin, existing);
                cookies.flush();
            }
        }

        web.setWebViewClient(new WebViewClient() {
            @Override
            public boolean shouldOverrideUrlLoading(WebView view, WebResourceRequest request) {
                Uri uri = request.getUrl();
                if (!isSameOrigin(uri, serverOrigin)) {
                    return true;
                }
                String path = uri.getPath() == null ? "/" : uri.getPath();
                if (!isAuthPath(path) && tryCompleteFromCookies()) {
                    return true;
                }
                // Only allow `/login` and `/password` pages inside AuthWebActivity.
                return !isAuthPath(path);
            }

            @Override
            public void onPageFinished(WebView view, String url) {
                if (url == null) return;
                Uri uri = Uri.parse(url);
                if (!isSameOrigin(uri, serverOrigin)) return;
                String path = uri.getPath() == null ? "/" : uri.getPath();
                if (!isAuthPath(path)) {
                    tryCompleteFromCookies();
                }
            }
        });

        web.loadUrl(serverOrigin + initialPath);
    }

    private boolean tryCompleteFromCookies() {
        if (completed) return true;
        CookieManager cookies = CookieManager.getInstance();
        cookies.flush();
        String raw = cookies.getCookie(serverOrigin);
        String sessionPair = extractSessionCookie(raw);
        if (sessionPair == null) {
            return false;
        }
        completed = true;
        Api.saveSessionCookie(this, serverOrigin, sessionPair);
        Api.setSignedOut(this, false);
        setResult(RESULT_OK, new Intent().putExtra(RESULT_SESSION_COOKIE, sessionPair));
        finish();
        return true;
    }

    static String extractSessionCookie(String cookieHeader) {
        if (cookieHeader == null || cookieHeader.isEmpty()) return null;
        for (String part : cookieHeader.split(";")) {
            String trimmed = part.trim();
            if (trimmed.startsWith(SESSION_COOKIE_PREFIX)
                    && trimmed.length() > SESSION_COOKIE_PREFIX.length()) {
                return trimmed;
            }
        }
        return null;
    }

    private static boolean isAuthPath(String path) {
        return "/login".equals(path) || "/password".equals(path);
    }

    /**
     * Validates {@link #EXTRA_SERVER_URL} against {@link Server#origin(String)} and the saved
     * server origin from {@link Server#get(android.content.Context)}, allowing loopback origins
     * only in debug builds. Returns {@code null} when missing, invalid, or mismatched.
     */
    static String resolveAllowedOrigin(String extraServerUrl, String savedServerUrl, boolean isDebug) {
        if (extraServerUrl == null || extraServerUrl.trim().isEmpty()) {
            return null;
        }
        if (isDebug) {
            String loopback = WebActivity.normalizeLoopbackOrigin(extraServerUrl);
            if (loopback != null) {
                return loopback;
            }
        } else if (WebActivity.isLoopbackOrigin(extraServerUrl)) {
            return null;
        }
        if (savedServerUrl == null || savedServerUrl.trim().isEmpty()) {
            return null;
        }
        String requestedOrigin = Server.origin(extraServerUrl);
        String savedOrigin = Server.origin(savedServerUrl);
        if (requestedOrigin == null || savedOrigin == null || !requestedOrigin.equals(savedOrigin)) {
            return null;
        }
        if (!isDebug && WebActivity.isLoopbackOrigin(requestedOrigin)) {
            return null;
        }
        return requestedOrigin;
    }

    private static boolean isSameOrigin(Uri uri, String origin) {
        if (uri == null || origin == null) return false;
        Uri base = Uri.parse(origin);
        return base.getScheme() != null
                && base.getScheme().equalsIgnoreCase(uri.getScheme())
                && base.getAuthority() != null
                && base.getAuthority().equalsIgnoreCase(uri.getAuthority());
    }

    @Override
    protected void onDestroy() {
        if (web != null) {
            web.destroy();
            web = null;
        }
        super.onDestroy();
    }
}
