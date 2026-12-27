package me.love765.goodmorning;

import android.content.BroadcastReceiver;
import android.content.Context;
import android.content.Intent;
import android.content.SharedPreferences;
import android.content.pm.PackageInstaller;

/**
 * Non-exported receiver for {@link PackageInstaller} commit results initiated by
 * {@link UpdateActivity}. Validates the action and active session ID before launching Android's
 * confirmation screen or notifying {@link UpdateActivity} of success or failure.
 */
public class UpdateInstallReceiver extends BroadcastReceiver {
    static final String ACTION_INSTALL_RESULT = "me.love765.goodmorning.action.UPDATE_INSTALL_RESULT";
    static final int INVALID_SESSION_ID = PackageInstaller.SessionInfo.INVALID_ID;
    private static final String PREF_SESSION_ID = "pending_install_session_id";

    enum Outcome {
        IGNORE,
        LAUNCH_CONFIRM,
        SUCCESS,
        FAILURE
    }

    static final class DeferredConfirmation<T> {
        final int sessionId;
        final T confirmIntent;

        DeferredConfirmation(int sessionId, T confirmIntent) {
            this.sessionId = sessionId;
            this.confirmIntent = confirmIntent;
        }
    }

    static final class ConfirmHolder<T> {
        private DeferredConfirmation<T> pending;

        synchronized void save(int sessionId, T confirmIntent) {
            if (sessionId == INVALID_SESSION_ID || confirmIntent == null) return;
            pending = new DeferredConfirmation<>(sessionId, confirmIntent);
        }

        synchronized boolean hasForSession(int sessionId) {
            return sessionId != INVALID_SESSION_ID
                    && pending != null
                    && pending.sessionId == sessionId;
        }

        synchronized DeferredConfirmation<T> peekForSession(int sessionId) {
            if (!hasForSession(sessionId)) return null;
            return pending;
        }

        synchronized DeferredConfirmation<T> takeForSession(int sessionId) {
            if (!hasForSession(sessionId)) return null;
            DeferredConfirmation<T> result = pending;
            pending = null;
            return result;
        }

        synchronized void clearForSession(int sessionId) {
            if (pending != null && pending.sessionId == sessionId) {
                pending = null;
            }
        }

        synchronized void clearAll() {
            pending = null;
        }
    }

    /** Process-scoped deferred confirmation so UpdateActivity destruction/recreation never strands a committed install. */
    static final ConfirmHolder<Intent> PENDING_CONFIRM = new ConfirmHolder<>();

    private static SharedPreferences prefs(Context context) {
        return context.getApplicationContext().getSharedPreferences("updates", Context.MODE_PRIVATE);
    }

    static void setPendingSessionId(Context context, int sessionId) {
        PENDING_CONFIRM.clearAll();
        prefs(context).edit().putInt(PREF_SESSION_ID, sessionId).commit();
    }

    static int getPendingSessionId(Context context) {
        return prefs(context).getInt(PREF_SESSION_ID, INVALID_SESSION_ID);
    }

    static void clearPendingSessionId(Context context, int sessionId) {
        PENDING_CONFIRM.clearForSession(sessionId);
        SharedPreferences prefs = prefs(context);
        if (prefs.getInt(PREF_SESSION_ID, INVALID_SESSION_ID) == sessionId) {
            prefs.edit().remove(PREF_SESSION_ID).apply();
        }
    }

    static Outcome evaluateResult(
            String action,
            int expectedSessionId,
            int receivedSessionId,
            int status,
            boolean hasConfirmIntent) {
        if (!ACTION_INSTALL_RESULT.equals(action)) {
            return Outcome.IGNORE;
        }
        if (expectedSessionId == INVALID_SESSION_ID
                || receivedSessionId == INVALID_SESSION_ID
                || expectedSessionId != receivedSessionId) {
            return Outcome.IGNORE;
        }
        if (status == PackageInstaller.STATUS_PENDING_USER_ACTION) {
            return hasConfirmIntent ? Outcome.LAUNCH_CONFIRM : Outcome.FAILURE;
        }
        if (status == PackageInstaller.STATUS_SUCCESS) {
            return Outcome.SUCCESS;
        }
        return Outcome.FAILURE;
    }

    @Override
    @SuppressWarnings("deprecation") // The typed getParcelableExtra needs API 33.
    public void onReceive(Context context, Intent intent) {
        if (context == null || intent == null) return;
        int expectedId = getPendingSessionId(context);
        int receivedId = intent.getIntExtra(PackageInstaller.EXTRA_SESSION_ID, INVALID_SESSION_ID);
        int status = intent.getIntExtra(PackageInstaller.EXTRA_STATUS, PackageInstaller.STATUS_FAILURE);
        Intent confirm = intent.getParcelableExtra(Intent.EXTRA_INTENT);

        Outcome outcome = evaluateResult(intent.getAction(), expectedId, receivedId, status, confirm != null);
        switch (outcome) {
            case IGNORE:
                return;
            case LAUNCH_CONFIRM:
                UpdateActivity.onInstallUserAction(context, confirm, receivedId);
                return;
            case SUCCESS:
                clearPendingSessionId(context, receivedId);
                UpdateActivity.onInstallSucceeded();
                return;
            case FAILURE:
                clearPendingSessionId(context, receivedId);
                UpdateActivity.onInstallFailed(context);
                return;
        }
    }
}
