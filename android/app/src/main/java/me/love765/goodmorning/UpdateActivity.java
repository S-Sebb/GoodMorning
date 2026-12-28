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
import java.util.concurrent.atomic.AtomicBoolean;

/**
 * Offers a newer APK, downloads it and hands it to Android's installer, which asks the user to
 * confirm. Android accepts it only when it is signed with this app's release key.
 */
public class UpdateActivity extends Activity {
    private static Handler mainHandler;
    private static WeakReference<UpdateActivity> active;
    private static final AtomicBoolean DOWNLOAD_IN_PROGRESS = new AtomicBoolean(false);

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

    enum LaunchAction {
        WAIT_FOR_ACTIVE_DOWNLOAD,
        RESUME_PENDING_CONFIRM,
        ABANDON_ORPHAN_AND_OFFER,
        CLEAR_STALE_AND_OFFER,
        NORMAL_OFFER
    }

    private static final String STATE_PENDING_CONFIRM_SESSION_ID = "pending_confirm_session_id";
    private static final String STATE_PENDING_CONFIRM_INTENT = "pending_confirm_intent";

    private AlertDialog dialog;
    private ProgressBar progress;
    private Updates.Release release;
    /** Opened from the website's update pill (goodmorning://update) rather than at launch. */
    private boolean asked;
    private boolean resumed;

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

    static <T> LaunchAction resolveLaunchAction(
            int savedSessionId,
            boolean sessionExistsInInstaller,
            boolean downloadInProgress,
            UpdateInstallReceiver.ConfirmHolder<T> holder) {
        if (downloadInProgress) {
            return LaunchAction.WAIT_FOR_ACTIVE_DOWNLOAD;
        }
        if (savedSessionId == UpdateInstallReceiver.INVALID_SESSION_ID) {
            return LaunchAction.NORMAL_OFFER;
        }
        if (!sessionExistsInInstaller) {
            holder.clearForSession(savedSessionId);
            return LaunchAction.CLEAR_STALE_AND_OFFER;
        }
        if (holder.hasForSession(savedSessionId)) {
            return LaunchAction.RESUME_PENDING_CONFIRM;
        }
        return LaunchAction.ABANDON_ORPHAN_AND_OFFER;
    }

    static boolean shouldRecoverStuckProgress(
            boolean hasDeferred,
            boolean downloadInProgress,
            boolean dialogShowing,
            boolean progressIndeterminate) {
        return !hasDeferred && !downloadInProgress && dialogShowing && progressIndeterminate;
    }

    static boolean isInstallInProgress() {
        return DOWNLOAD_IN_PROGRESS.get();
    }

    static void setInstallInProgressForTest(boolean active) {
        DOWNLOAD_IN_PROGRESS.set(active);
    }

    static <T> void recordPendingConfirm(
            UpdateInstallReceiver.ConfirmHolder<T> holder, int sessionId, T confirm) {
        // Save before clearing DOWNLOAD_IN_PROGRESS so recreation never observes both empty.
        holder.save(sessionId, confirm);
        DOWNLOAD_IN_PROGRESS.set(false);
    }

    static void onInstallUserAction(Context context, Intent confirm, int sessionId) {
        if (confirm == null) {
            DOWNLOAD_IN_PROGRESS.set(false);
            if (context != null) {
                UpdateInstallReceiver.clearPendingSessionId(context, sessionId);
            }
            onInstallFailed(context);
            return;
        }
        Context app = context == null ? null : context.getApplicationContext();
        Intent copy = new Intent(confirm);
        // Save before posting and before clearing DOWNLOAD_IN_PROGRESS so destruction or BAL suppression never loses the confirmation intent.
        recordPendingConfirm(UpdateInstallReceiver.PENDING_CONFIRM, sessionId, copy);
        mainHandler().post(() -> {
            UpdateActivity activity = currentActive();
            boolean alive = activity != null && !activity.isFinishing() && !activity.isDestroyed();
            switch (decideConfirmDispatch(alive, alive && activity.resumed)) {
                case LAUNCH_FROM_ACTIVITY: {
                    UpdateInstallReceiver.DeferredConfirmation<Intent> deferred =
                            UpdateInstallReceiver.PENDING_CONFIRM.takeForSession(sessionId);
                    if (deferred != null) {
                        activity.launchConfirmFromActivity(deferred.confirmIntent, deferred.sessionId);
                    }
                    return;
                }
                case DEFER_UNTIL_RESUME:
                    // Retained in UpdateInstallReceiver.PENDING_CONFIRM until onResume() launches it.
                    return;
                case FALLBACK_NEW_TASK: {
                    if (app == null) return;
                    Intent launch = new Intent(copy);
                    launch.addFlags(Intent.FLAG_ACTIVITY_NEW_TASK);
                    try {
                        app.startActivity(launch);
                    } catch (ActivityNotFoundException error) {
                        UpdateInstallReceiver.clearPendingSessionId(app, sessionId);
                        Updates.snooze(app);
                    } catch (SecurityException ignored) {
                        // Android 14+ BAL restriction: keep PENDING_CONFIRM so re-opening UpdateActivity resumes it.
                    }
                    return;
                }
            }
        });
    }

    static void onInstallSucceeded() {
        DOWNLOAD_IN_PROGRESS.set(false);
        mainHandler().post(() -> {
            UpdateActivity activity = currentActive();
            if (activity != null && !activity.isFinishing() && !activity.isDestroyed()) {
                activity.dismissDialog();
                activity.finish();
            }
        });
    }

    static void onInstallFailed(Context context) {
        DOWNLOAD_IN_PROGRESS.set(false);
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
    @SuppressWarnings("deprecation") // The typed getParcelable needs API 33.
    protected void onCreate(Bundle state) {
        super.onCreate(state);
        setActive(this);
        asked = getIntent() != null && getIntent().getData() != null;

        int savedSessionId = UpdateInstallReceiver.getPendingSessionId(this);
        if (state != null) {
            int restoredId = state.getInt(STATE_PENDING_CONFIRM_SESSION_ID, UpdateInstallReceiver.INVALID_SESSION_ID);
            Intent restoredIntent = state.getParcelable(STATE_PENDING_CONFIRM_INTENT);
            if (restoredId != UpdateInstallReceiver.INVALID_SESSION_ID
                    && restoredId == savedSessionId
                    && restoredIntent != null
                    && !UpdateInstallReceiver.PENDING_CONFIRM.hasForSession(restoredId)) {
                UpdateInstallReceiver.PENDING_CONFIRM.save(restoredId, restoredIntent);
            }
        }
        boolean sessionExists = savedSessionId != UpdateInstallReceiver.INVALID_SESSION_ID
                && getPackageManager().getPackageInstaller().getSessionInfo(savedSessionId) != null;
        LaunchAction action = resolveLaunchAction(
                savedSessionId, sessionExists, DOWNLOAD_IN_PROGRESS.get(), UpdateInstallReceiver.PENDING_CONFIRM);
        if (action == LaunchAction.WAIT_FOR_ACTIVE_DOWNLOAD) {
            showProgressDialog(true);
            return;
        }
        if (action == LaunchAction.ABANDON_ORPHAN_AND_OFFER) {
            try {
                getPackageManager().getPackageInstaller().abandonSession(savedSessionId);
            } catch (SecurityException | IllegalArgumentException ignored) {
                // Already finalized or gone; clear our stored ID below.
            }
            UpdateInstallReceiver.clearPendingSessionId(this, savedSessionId);
        } else if (action == LaunchAction.CLEAR_STALE_AND_OFFER) {
            UpdateInstallReceiver.clearPendingSessionId(this, savedSessionId);
        } else if (action == LaunchAction.RESUME_PENDING_CONFIRM) {
            // Committed session already waiting for user confirmation; onResume() launches it without re-downloading.
            showProgressDialog(true);
            return;
        }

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
    protected void onSaveInstanceState(Bundle outState) {
        super.onSaveInstanceState(outState);
        int savedSessionId = UpdateInstallReceiver.getPendingSessionId(this);
        UpdateInstallReceiver.DeferredConfirmation<Intent> deferred =
                UpdateInstallReceiver.PENDING_CONFIRM.peekForSession(savedSessionId);
        if (deferred != null) {
            outState.putInt(STATE_PENDING_CONFIRM_SESSION_ID, deferred.sessionId);
            outState.putParcelable(STATE_PENDING_CONFIRM_INTENT, deferred.confirmIntent);
        }
    }

    @Override
    protected void onResume() {
        super.onResume();
        resumed = true;
        int savedSessionId = UpdateInstallReceiver.getPendingSessionId(this);
        UpdateInstallReceiver.DeferredConfirmation<Intent> deferred =
                UpdateInstallReceiver.PENDING_CONFIRM.takeForSession(savedSessionId);
        if (deferred != null) {
            launchConfirmFromActivity(deferred.confirmIntent, deferred.sessionId);
        } else if (shouldRecoverStuckProgress(
                false,
                DOWNLOAD_IN_PROGRESS.get(),
                dialog != null && dialog.isShowing(),
                progress != null && progress.isIndeterminate())) {
            recoverStuckProgress(savedSessionId);
        }
    }

    @Override
    protected void onPause() {
        resumed = false;
        super.onPause();
    }

    @Override
    protected void onDestroy() {
        // Keep UpdateInstallReceiver.PENDING_CONFIRM intact across destruction/recreation.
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
        progress = null;
    }

    private void recoverStuckProgress(int savedSessionId) {
        if (isFinishing() || isDestroyed()) return;
        if (release == null) {
            release = Updates.pending(this, asked);
        }
        boolean hasSession = savedSessionId != UpdateInstallReceiver.INVALID_SESSION_ID
                && getPackageManager().getPackageInstaller().getSessionInfo(savedSessionId) != null;
        if (!hasSession && release != null) {
            offer();
            return;
        }
        dismissDialog();
        ProgressBar bar = new ProgressBar(this, null, android.R.attr.progressBarStyleHorizontal);
        bar.setIndeterminate(true);
        bar.setPadding(64, 32, 64, 0);
        progress = bar;
        AlertDialog.Builder builder = new AlertDialog.Builder(this, R.style.Dialog)
                .setTitle(R.string.update_downloading)
                .setView(bar)
                .setNegativeButton(R.string.update_later, (d, which) -> later())
                .setCancelable(true)
                .setOnCancelListener(d -> openSite());
        if (release != null) {
            builder.setPositiveButton(R.string.update_install, (d, which) -> offer());
        }
        dialog = builder.show();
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

    private void showProgressDialog(boolean indeterminate) {
        if (isFinishing() || isDestroyed()) return;
        dismissDialog();
        progress = new ProgressBar(this, null, android.R.attr.progressBarStyleHorizontal);
        progress.setIndeterminate(indeterminate);
        progress.setPadding(64, 32, 64, 0);
        dialog = new AlertDialog.Builder(this, R.style.Dialog)
                .setTitle(R.string.update_downloading)
                .setView(progress)
                .setCancelable(false)
                .show();
    }

    private void download() {
        if (isFinishing() || isDestroyed()) return;
        if (!DOWNLOAD_IN_PROGRESS.compareAndSet(false, true)) {
            showProgressDialog(true);
            return;
        }
        showProgressDialog(false);
        Context app = getApplicationContext();
        String apkUrl = release.apk;
        new Thread(() -> {
            try {
                install(app, apkUrl);
            } catch (IOException | RuntimeException error) {
                DOWNLOAD_IN_PROGRESS.set(false);
                onInstallFailed(app);
            }
        }).start();
    }

    /** Streams the APK straight into an installer session, so it never lands in shared storage. */
    private void install(Context app, String apkUrl) throws IOException {
        PackageInstaller installer = app.getPackageManager().getPackageInstaller();
        int previousId = UpdateInstallReceiver.getPendingSessionId(app);
        if (previousId != UpdateInstallReceiver.INVALID_SESSION_ID) {
            try {
                installer.abandonSession(previousId);
            } catch (SecurityException | IllegalArgumentException ignored) {
            }
            UpdateInstallReceiver.clearPendingSessionId(app, previousId);
        }
        PackageInstaller.SessionParams params = new PackageInstaller.SessionParams(PackageInstaller.SessionParams.MODE_FULL_INSTALL);
        params.setAppPackageName(app.getPackageName());
        int id = installer.createSession(params);
        UpdateInstallReceiver.setPendingSessionId(app, id);
        try (PackageInstaller.Session session = installer.openSession(id)) {
            HttpURLConnection connection = (HttpURLConnection) new URL(apkUrl).openConnection();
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
                            mainHandler().post(() -> {
                                UpdateActivity cur = currentActive();
                                if (cur != null && !cur.isFinishing() && !cur.isDestroyed() && cur.progress != null) {
                                    cur.progress.setIndeterminate(false);
                                    cur.progress.setProgress(percent);
                                }
                            });
                        }
                    }
                    session.fsync(out);
                }
            } finally {
                connection.disconnect();
            }
            Intent result = new Intent(app, UpdateInstallReceiver.class)
                    .setAction(UpdateInstallReceiver.ACTION_INSTALL_RESULT);
            PendingIntent callback = PendingIntent.getBroadcast(app, id, result,
                    PendingIntent.FLAG_UPDATE_CURRENT | PendingIntent.FLAG_MUTABLE);
            session.commit(callback.getIntentSender());
        } catch (IOException | RuntimeException error) {
            UpdateInstallReceiver.clearPendingSessionId(app, id);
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
