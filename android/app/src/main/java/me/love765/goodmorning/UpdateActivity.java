package me.love765.goodmorning;

import android.app.Activity;
import android.app.AlertDialog;
import android.app.PendingIntent;
import android.content.ActivityNotFoundException;
import android.content.Context;
import android.content.Intent;
import android.content.pm.PackageInstaller;
import android.net.Uri;
import android.os.Bundle;
import android.os.Handler;
import android.os.Looper;
import android.provider.Settings;
import android.widget.ProgressBar;
import android.widget.Toast;

import java.io.IOException;
import java.io.InputStream;
import java.io.OutputStream;
import java.lang.ref.WeakReference;
import java.net.HttpURLConnection;
import java.net.URL;

/**
 * Offers a newer APK, downloads it and hands it to Android's installer, which asks the user to
 * confirm. Android accepts it only when it is signed with this app's release key.
 */
public class UpdateActivity extends Activity {
    private static Handler mainHandler;
    private static WeakReference<UpdateActivity> active;

    private static synchronized Handler mainHandler() {
        if (mainHandler == null) {
            mainHandler = new Handler(Looper.getMainLooper());
        }
        return mainHandler;
    }

    enum ConfirmDispatch {
        LAUNCH_FROM_ACTIVITY,
        DEFER_UNTIL_RESUME,
        FALLBACK_NEW_TASK
    }

    private AlertDialog dialog;
    private ProgressBar progress;
    private Updates.Release release;
    /** Opened from the website's update pill (goodmorning://update) rather than at launch. */
    private boolean asked;
    private boolean resumed;
    private Intent pendingConfirmIntent;
    private int pendingConfirmSessionId = UpdateInstallReceiver.INVALID_SESSION_ID;

    private static synchronized void setActive(UpdateActivity activity) {
        active = new WeakReference<>(activity);
    }

    private static synchronized void clearActive(UpdateActivity activity) {
        if (active != null && active.get() == activity) {
            active = null;
        }
    }

    private static synchronized UpdateActivity currentActive() {
        return active == null ? null : active.get();
    }

    static ConfirmDispatch decideConfirmDispatch(boolean activityAlive, boolean activityResumed) {
        if (!activityAlive) return ConfirmDispatch.FALLBACK_NEW_TASK;
        return activityResumed ? ConfirmDispatch.LAUNCH_FROM_ACTIVITY : ConfirmDispatch.DEFER_UNTIL_RESUME;
    }

    static void onInstallUserAction(Context context, Intent confirm, int sessionId) {
        if (confirm == null) {
            if (context != null) {
                UpdateInstallReceiver.clearPendingSessionId(context, sessionId);
            }
            onInstallFailed(context);
            return;
        }
        Context app = context == null ? null : context.getApplicationContext();
        Intent copy = new Intent(confirm);
        mainHandler().post(() -> {
            UpdateActivity activity = currentActive();
            boolean alive = activity != null && !activity.isFinishing() && !activity.isDestroyed();
            switch (decideConfirmDispatch(alive, alive && activity.resumed)) {
                case LAUNCH_FROM_ACTIVITY:
                    activity.launchConfirmFromActivity(copy, sessionId);
                    return;
                case DEFER_UNTIL_RESUME:
                    activity.pendingConfirmIntent = copy;
                    activity.pendingConfirmSessionId = sessionId;
                    return;
                case FALLBACK_NEW_TASK:
                    if (app == null) return;
                    copy.addFlags(Intent.FLAG_ACTIVITY_NEW_TASK);
                    try {
                        app.startActivity(copy);
                    } catch (ActivityNotFoundException | SecurityException error) {
                        UpdateInstallReceiver.clearPendingSessionId(app, sessionId);
                        Updates.snooze(app);
                    }
                    return;
            }
        });
    }

    static void onInstallSucceeded() {
        mainHandler().post(() -> {
            UpdateActivity activity = currentActive();
            if (activity != null && !activity.isFinishing() && !activity.isDestroyed()) {
                activity.dismissDialog();
                activity.finish();
            }
        });
    }

    static void onInstallFailed(Context context) {
        Context app = context == null ? null : context.getApplicationContext();
        mainHandler().post(() -> {
            UpdateActivity activity = currentActive();
            if (activity != null && !activity.isFinishing() && !activity.isDestroyed()) {
                activity.failed();
            } else if (app != null) {
                Updates.snooze(app);
            }
        });
    }

    @Override
    protected void attachBaseContext(Context base) {
        super.attachBaseContext(Language.apply(base));
    }

    @Override
    protected void onCreate(Bundle state) {
        super.onCreate(state);
        setActive(this);
        asked = getIntent() != null && getIntent().getData() != null;
        release = Updates.pending(this, asked);
        if (release != null) {
            offer();
        } else if (!asked) {
            openSite();
        } else {
            // The website may know of a release before this phone's last check: check now.
            new Thread(() -> {
                Updates.check(this);
                runOnUiThread(() -> {
                    if (isFinishing() || isDestroyed()) return;
                    release = Updates.pending(this, true);
                    if (release != null) {
                        offer();
                    } else {
                        Toast.makeText(this, R.string.update_current, Toast.LENGTH_SHORT).show();
                        finish();
                    }
                });
            }).start();
        }
    }

    @Override
    protected void onResume() {
        super.onResume();
        resumed = true;
        if (pendingConfirmIntent != null) {
            Intent confirm = pendingConfirmIntent;
            int sessionId = pendingConfirmSessionId;
            pendingConfirmIntent = null;
            pendingConfirmSessionId = UpdateInstallReceiver.INVALID_SESSION_ID;
            launchConfirmFromActivity(confirm, sessionId);
        }
    }

    @Override
    protected void onPause() {
        resumed = false;
        super.onPause();
    }

    @Override
    protected void onDestroy() {
        pendingConfirmIntent = null;
        pendingConfirmSessionId = UpdateInstallReceiver.INVALID_SESSION_ID;
        dismissDialog();
        clearActive(this);
        super.onDestroy();
    }

    private void launchConfirmFromActivity(Intent confirm, int sessionId) {
        if (isFinishing() || isDestroyed()) return;
        try {
            startActivity(new Intent(confirm));
        } catch (ActivityNotFoundException | SecurityException error) {
            UpdateInstallReceiver.clearPendingSessionId(this, sessionId);
            failed();
        }
    }

    private void dismissDialog() {
        if (dialog != null) {
            dialog.dismiss();
            dialog = null;
        }
    }

    private void offer() {
        if (isFinishing() || isDestroyed()) return;
        dismissDialog();
        dialog = new AlertDialog.Builder(this, R.style.Dialog)
                .setTitle(R.string.update_title)
                .setMessage(getString(R.string.update_message, release.name))
                .setPositiveButton(R.string.update_install, (d, which) -> start())
                .setNegativeButton(R.string.update_later, (d, which) -> later())
                .setCancelable(false)
                .show();
    }

    /** Later waits a day at launch; from the website it simply returns there. */
    private void later() {
        if (!asked) Updates.snooze(this);
        openSite();
    }

    /** Android allows installing only after the user lets this app install apps, once. */
    private void start() {
        if (isFinishing() || isDestroyed()) return;
        if (getPackageManager().canRequestPackageInstalls()) {
            download();
            return;
        }
        dismissDialog();
        dialog = new AlertDialog.Builder(this, R.style.Dialog)
                .setTitle(R.string.update_title)
                .setMessage(R.string.update_permission)
                .setPositiveButton(R.string.update_continue, (d, which) -> startActivityForResult(
                        new Intent(Settings.ACTION_MANAGE_UNKNOWN_APP_SOURCES, Uri.parse("package:" + getPackageName())), 1))
                .setNegativeButton(R.string.update_later, (d, which) -> later())
                .setCancelable(false)
                .show();
    }

    @Override
    protected void onActivityResult(int request, int result, Intent data) {
        super.onActivityResult(request, result, data);
        if (getPackageManager().canRequestPackageInstalls()) download();
        else failed();
    }

    private void download() {
        if (isFinishing() || isDestroyed()) return;
        dismissDialog();
        progress = new ProgressBar(this, null, android.R.attr.progressBarStyleHorizontal);
        progress.setPadding(64, 32, 64, 0);
        dialog = new AlertDialog.Builder(this, R.style.Dialog)
                .setTitle(R.string.update_downloading)
                .setView(progress)
                .setCancelable(false)
                .show();
        new Thread(() -> {
            try {
                install();
            } catch (IOException | RuntimeException error) {
                runOnUiThread(this::failed);
            }
        }).start();
    }

    /** Streams the APK straight into an installer session, so it never lands in shared storage. */
    private void install() throws IOException {
        PackageInstaller installer = getPackageManager().getPackageInstaller();
        PackageInstaller.SessionParams params = new PackageInstaller.SessionParams(PackageInstaller.SessionParams.MODE_FULL_INSTALL);
        params.setAppPackageName(getPackageName());
        int id = installer.createSession(params);
        UpdateInstallReceiver.setPendingSessionId(this, id);
        try (PackageInstaller.Session session = installer.openSession(id)) {
            HttpURLConnection connection = (HttpURLConnection) new URL(release.apk).openConnection();
            connection.setConnectTimeout(15000);
            connection.setReadTimeout(30000);
            try {
                if (connection.getResponseCode() != 200) throw new IOException("Download failed");
                long size = connection.getContentLengthLong();
                try (InputStream in = connection.getInputStream(); OutputStream out = session.openWrite("update.apk", 0, size)) {
                    byte[] buffer = new byte[65536];
                    long done = 0;
                    for (int n; (n = in.read(buffer)) != -1; ) {
                        out.write(buffer, 0, n);
                        done += n;
                        if (size > 0) {
                            int percent = (int) (done * 100 / size);
                            runOnUiThread(() -> {
                                if (!isFinishing() && !isDestroyed() && progress != null) {
                                    progress.setProgress(percent);
                                }
                            });
                        }
                    }
                    session.fsync(out);
                }
            } finally {
                connection.disconnect();
            }
            Intent result = new Intent(this, UpdateInstallReceiver.class)
                    .setAction(UpdateInstallReceiver.ACTION_INSTALL_RESULT);
            PendingIntent callback = PendingIntent.getBroadcast(this, id, result,
                    PendingIntent.FLAG_UPDATE_CURRENT | PendingIntent.FLAG_MUTABLE);
            session.commit(callback.getIntentSender());
        } catch (IOException | RuntimeException error) {
            UpdateInstallReceiver.clearPendingSessionId(this, id);
            installer.abandonSession(id);
            throw error;
        }
    }

    private void failed() {
        if (isFinishing() || isDestroyed()) return;
        dismissDialog();
        Updates.snooze(this);
        dialog = new AlertDialog.Builder(this, R.style.Dialog)
                .setMessage(R.string.update_failed)
                .setPositiveButton(R.string.update_continue, (d, which) -> openSite())
                .setCancelable(false)
                .show();
    }

    /** Back to GoodMorning: the website below when it asked for this screen, otherwise a fresh launch. */
    private void openSite() {
        if (!asked) startActivity(Launcher.start(this));
        finish();
    }
}
