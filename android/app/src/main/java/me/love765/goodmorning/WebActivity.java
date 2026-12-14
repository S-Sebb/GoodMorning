package me.love765.goodmorning;

import android.app.Activity;
import android.content.ActivityNotFoundException;
import android.content.ClipData;
import android.content.Intent;
import android.content.SharedPreferences;
import android.graphics.Bitmap;
import android.graphics.Insets;
import android.net.Uri;
import android.os.Build;
import android.os.Bundle;
import android.os.Handler;
import android.os.Looper;
import android.view.View;
import android.view.WindowInsets;
import android.webkit.CookieManager;
import android.webkit.MimeTypeMap;
import android.webkit.ValueCallback;
import android.webkit.WebChromeClient;
import android.webkit.WebResourceError;
import android.webkit.WebResourceRequest;
import android.webkit.WebSettings;
import android.webkit.WebView;
import android.webkit.WebViewClient;
import android.widget.Button;
import android.widget.FrameLayout;
import android.window.OnBackInvokedDispatcher;

import org.json.JSONException;

import java.io.IOException;
import java.util.ArrayList;
import java.util.Collections;
import java.util.LinkedHashSet;
import java.util.List;
import java.util.Locale;
import java.util.Set;
import java.util.function.Function;

/** GoodMorning in the app's own WebView. Pages of the chosen server stay here; other links open in the phone's browser. */
public class WebActivity extends Activity {
    private static final int FILES = 1;
    private WebView web;
    private ValueCallback<Uri[]> chooser;
    private boolean chooserMultiple;
    private String agent;
    /** Covers the WebView's own error page while the server can't be reached. */
    private View offline;
    private Button retry;
    private String failed;
    private boolean broken;
    private final Handler later = new Handler(Looper.getMainLooper());
    private final Runnable again = this::retry;
    /** The conversation the page shows, so leaving it starts its time away; see Sync.current. */
    private String shownChat;

    @Override
    protected void onCreate(Bundle state) {
        super.onCreate(state);
        web = new WebView(this);
        // A WebView ignores its own padding, so system bars and the keyboard pad a container instead.
        FrameLayout frame = new FrameLayout(this);
        frame.addView(web);
        offline = getLayoutInflater().inflate(R.layout.offline, frame, false);
        frame.addView(offline);
        retry = offline.findViewById(R.id.retry);
        retry.setOnClickListener(view -> retry());
        setContentView(frame);
        if (Build.VERSION.SDK_INT >= 30) {
            frame.setOnApplyWindowInsetsListener((view, insets) -> {
                int handled = WindowInsets.Type.systemBars()
                        | WindowInsets.Type.ime()
                        | WindowInsets.Type.displayCutout();
                Insets bars = insets.getInsets(handled);
                view.setPadding(bars.left, bars.top, bars.right, bars.bottom);
                return new WindowInsets.Builder(insets)
                        .setInsets(handled, Insets.NONE)
                        .build();
            });
        }
        WebSettings settings = web.getSettings();
        settings.setJavaScriptEnabled(true);
        settings.setDomStorageEnabled(true);
        agent = settings.getUserAgentString() + " GoodMorningApp/" + BuildConfig.VERSION_NAME;
        name();
        CookieManager.getInstance().setAcceptCookie(true);
        CookieManager.getInstance().setAcceptThirdPartyCookies(web, false);
        web.setWebViewClient(new WebViewClient() {
            @Override
            public boolean shouldOverrideUrlLoading(WebView view, WebResourceRequest request) {
                if (own(request.getUrl())) return false;
                try {
                    startActivity(new Intent(Intent.ACTION_VIEW, request.getUrl()));
                } catch (ActivityNotFoundException ignored) {
                    // Nothing can open this link; stay on the current page.
                }
                return true;
            }

            // Also called for the chat page's own history changes, as when it opens another conversation.
            @Override
            public void doUpdateVisitedHistory(WebView view, String url, boolean reload) {
                String chat = chatOf(url);
                if (shownChat != null && !shownChat.equals(chat)) Sync.departed(WebActivity.this, shownChat);
                shownChat = chat;
            }

            @Override
            public void onPageStarted(WebView view, String url, Bitmap favicon) {
                broken = false;
            }

            @Override
            public void onReceivedError(WebView view, WebResourceRequest request, WebResourceError error) {
                if (!request.isForMainFrame()) return;
                broken = true;
                failed = request.getUrl().toString();
            }

            @Override
            public void onPageFinished(WebView view, String url) {
                if (broken) offline();
                else {
                    later.removeCallbacks(again);
                    offline.setVisibility(View.GONE);
                }
            }
        });
        web.setWebChromeClient(new WebChromeClient() {
            @Override
            public boolean onShowFileChooser(WebView view, ValueCallback<Uri[]> callback, FileChooserParams params) {
                if (chooser != null) chooser.onReceiveValue(null);
                chooser = callback;
                chooserMultiple = params != null && params.getMode() == FileChooserParams.MODE_OPEN_MULTIPLE;
                String[] accept = params == null ? null : params.getAcceptTypes();
                if (launchChooser(buildChooserIntent(Intent.ACTION_GET_CONTENT, chooserMultiple, accept))
                        || launchChooser(buildChooserIntent(Intent.ACTION_OPEN_DOCUMENT, chooserMultiple, accept))
                        || (params != null && launchChooser(params.createIntent()))) {
                    return true;
                }
                chooser = null;
                return false;
            }
        });
        if (Build.VERSION.SDK_INT >= 33) {
            getOnBackInvokedDispatcher().registerOnBackInvokedCallback(OnBackInvokedDispatcher.PRIORITY_DEFAULT, this::back);
        }
        if (state != null) web.restoreState(state);
        else load(target(getIntent()));
    }

    /**
     * Versions before 0.8 showed the site in Chrome where they could, so the sign-in stayed in Chrome.
     * A linked phone signs in here once instead; an unlinked one signs in by hand.
     */
    private void load(String url) {
        SharedPreferences app = getSharedPreferences("app", MODE_PRIVATE);
        String token = Api.token(this);
        if (!app.getBoolean("verified", false) || token == null) {
            app.edit().remove("verified").apply();
            web.loadUrl(url);
            return;
        }
        new Thread(() -> {
            String cookie = null;
            try {
                cookie = Api.signin(this, token).getString("cookie");
                app.edit().remove("verified").apply();
            } catch (IOException | JSONException failed) {
                // Offline, busy or under maintenance: tries again at the next launch.
                if (failed instanceof Api.Failure && ((Api.Failure) failed).status < 500 && ((Api.Failure) failed).status != 429) {
                    app.edit().remove("verified").apply();
                }
            }
            String found = cookie;
            runOnUiThread(() -> {
                if (isDestroyed()) return;
                String server = Server.get(this), had = CookieManager.getInstance().getCookie(server);
                // A sign-in made here earlier, for example while Chrome could not verify the site, stays.
                if (found != null && (had == null || !("; " + had).contains("; " + found.substring(0, found.indexOf('=') + 1)))) {
                    CookieManager.getInstance().setCookie(server, found);
                }
                web.loadUrl(url);
            });
        }).start();
    }

    /**
     * Lets the website recognize the app, for example to reopen the last page, and, once linked,
     * which linked phone this is, so its Settings show this phone's notification choices.
     */
    private void name() {
        String link = Sync.cached(this).optString("device");
        web.getSettings().setUserAgentString(agent + (link.matches("[a-f0-9]{16}") ? " GoodMorningLink/" + link : ""));
    }

    private boolean own(Uri uri) {
        Uri server = Uri.parse(Server.get(this));
        // The saved server is always https (Server.origin); only a debug test server is plain http.
        return uri != null && server.getScheme().equals(uri.getScheme()) && server.getAuthority().equals(uri.getAuthority());
    }

    private String target(Intent intent) {
        Uri data = intent.getData();
        return own(data) ? data.toString() : Server.get(this) + "/app";
    }

    private void offline() {
        offline.setVisibility(View.VISIBLE);
        retry.setEnabled(true);
        retry.setText(R.string.offline_retry);
        later.removeCallbacks(again);
        later.postDelayed(again, 30_000);
    }

    private void retry() {
        later.removeCallbacks(again);
        retry.setEnabled(false);
        retry.setText(R.string.offline_retrying);
        web.loadUrl(failed);
    }

    @Override
    protected void onNewIntent(Intent intent) {
        super.onNewIntent(intent);
        if (intent.getData() == null) return;
        String next = target(intent);
        // A conversation opened from a widget never replaces a chat page holding unsent input; the browser keeps it
        // too (chat.js).
        String page = web.getUrl();
        String opening = Uri.parse(next).getQueryParameter("next");
        if (opening != null && "/chat".equals(Uri.parse(opening).getPath()) && page != null
                && "/chat".equals(Uri.parse(page).getPath())) {
            web.evaluateJavascript("typeof hasUnsentInput === 'function' && hasUnsentInput()", unsent -> {
                if (!"true".equals(unsent)) web.loadUrl(next);
            });
            return;
        }
        web.loadUrl(next);
    }

    private void back() {
        if (web.canGoBack()) web.goBack();
        else finish();
    }

    @Override
    @SuppressWarnings("deprecation")
    @android.annotation.SuppressLint("GestureBackNavigation") // Only Android 12 and older; newer use back().
    public void onBackPressed() {
        back();
    }

    @Override
    protected void onActivityResult(int request, int result, Intent data) {
        super.onActivityResult(request, result, data);
        if (request == FILES && chooser != null) {
            chooser.onReceiveValue(parseChooserResult(result, data, chooserMultiple));
            chooser = null;
        }
    }

    private boolean launchChooser(Intent intent) {
        if (intent == null) return false;
        try {
            startActivityForResult(intent, FILES);
            return true;
        } catch (ActivityNotFoundException | SecurityException unavailable) {
            return false;
        }
    }

    private static Intent buildChooserIntent(String action, boolean multiple, String[] acceptTypes) {
        String[] mimes = normalizeAcceptTypes(acceptTypes,
                ext -> MimeTypeMap.getSingleton().getMimeTypeFromExtension(ext));
        Intent intent = new Intent(action)
                .addCategory(Intent.CATEGORY_OPENABLE)
                .setType(primaryMimeType(mimes))
                .addFlags(Intent.FLAG_GRANT_READ_URI_PERMISSION);
        if (mimes.length > 1) intent.putExtra(Intent.EXTRA_MIME_TYPES, mimes);
        if (multiple) intent.putExtra(Intent.EXTRA_ALLOW_MULTIPLE, true);
        return intent;
    }

    /**
     * Parses file-picker results across Android OEM pickers, including Xiaomi MIUI / HyperOS gallery pickers
     * that return selected media in ClipData (even for single selection) or getDataString() instead of getData().
     */
    static Uri[] parseChooserResult(int result, Intent data, boolean multiple) {
        if (result != RESULT_OK || data == null) return null;
        List<Uri> picked = extractUris(data, multiple);
        if (!picked.isEmpty()) return picked.toArray(new Uri[0]);
        return WebChromeClient.FileChooserParams.parseResult(result, data);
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
     * Normalizes WebView acceptTypes into MIME types for Intent.setType / EXTRA_MIME_TYPES.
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

    @Override
    protected void onResume() {
        super.onResume();
        name();  // Linking may have finished since; the next page load names this phone.
        if (offline.getVisibility() == View.VISIBLE) retry();  // The connection may be back.
    }

    /** WebView writes cookies to disk only now and then; closing the app soon after signing in would lose them. */
    @Override
    protected void onPause() {
        CookieManager.getInstance().flush();
        later.removeCallbacks(again);
        super.onPause();
    }

    /** Colors chosen in the app reach the widgets as soon as the app leaves the screen. */
    @Override
    protected void onStop() {
        if (shownChat != null) Sync.departed(this, shownChat);
        if (!isChangingConfigurations() && Sync.linked(this)) Sync.inBackground(this);
        super.onStop();
    }

    /** The conversation a /chat?id= address shows, or null. */
    static String chatOf(String url) {
        Uri page = Uri.parse(url);
        String id = page.getQueryParameter("id");
        return "/chat".equals(page.getPath()) && id != null && id.matches("[a-f0-9]{32}") ? id : null;
    }

    @Override
    protected void onSaveInstanceState(Bundle out) {
        super.onSaveInstanceState(out);
        web.saveState(out);
    }

    @Override
    protected void onDestroy() {
        later.removeCallbacks(again);
        if (chooser != null) {
            chooser.onReceiveValue(null);
            chooser = null;
        }
        web.destroy();
        super.onDestroy();
    }
}
