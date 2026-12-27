package me.love765.goodmorning;

import static org.junit.Assert.assertEquals;
import static org.junit.Assert.assertFalse;
import static org.junit.Assert.assertNotNull;
import static org.junit.Assert.assertNull;
import static org.junit.Assert.assertTrue;

import android.content.pm.PackageInstaller;

import org.junit.Test;

import java.lang.reflect.Method;

public class UpdateInstallReceiverTest {
    @Test
    public void ignoresWrongActionAndUnmatchedSessionIds() {
        assertEquals(
                UpdateInstallReceiver.Outcome.IGNORE,
                UpdateInstallReceiver.evaluateResult(
                        "installed", 42, 42, PackageInstaller.STATUS_PENDING_USER_ACTION, true));
        assertEquals(
                UpdateInstallReceiver.Outcome.IGNORE,
                UpdateInstallReceiver.evaluateResult(
                        null, 42, 42, PackageInstaller.STATUS_SUCCESS, false));
        assertEquals(
                UpdateInstallReceiver.Outcome.IGNORE,
                UpdateInstallReceiver.evaluateResult(
                        UpdateInstallReceiver.ACTION_INSTALL_RESULT,
                        UpdateInstallReceiver.INVALID_SESSION_ID,
                        42,
                        PackageInstaller.STATUS_PENDING_USER_ACTION,
                        true));
        assertEquals(
                UpdateInstallReceiver.Outcome.IGNORE,
                UpdateInstallReceiver.evaluateResult(
                        UpdateInstallReceiver.ACTION_INSTALL_RESULT,
                        42,
                        99,
                        PackageInstaller.STATUS_PENDING_USER_ACTION,
                        true));
    }

    @Test
    public void handlesValidSessionOutcomesAndMissingConfirmIntentSafely() {
        assertEquals(
                UpdateInstallReceiver.Outcome.LAUNCH_CONFIRM,
                UpdateInstallReceiver.evaluateResult(
                        UpdateInstallReceiver.ACTION_INSTALL_RESULT,
                        42,
                        42,
                        PackageInstaller.STATUS_PENDING_USER_ACTION,
                        true));
        assertEquals(
                UpdateInstallReceiver.Outcome.FAILURE,
                UpdateInstallReceiver.evaluateResult(
                        UpdateInstallReceiver.ACTION_INSTALL_RESULT,
                        42,
                        42,
                        PackageInstaller.STATUS_PENDING_USER_ACTION,
                        false));
        assertEquals(
                UpdateInstallReceiver.Outcome.SUCCESS,
                UpdateInstallReceiver.evaluateResult(
                        UpdateInstallReceiver.ACTION_INSTALL_RESULT,
                        42,
                        42,
                        PackageInstaller.STATUS_SUCCESS,
                        false));
        assertEquals(
                UpdateInstallReceiver.Outcome.FAILURE,
                UpdateInstallReceiver.evaluateResult(
                        UpdateInstallReceiver.ACTION_INSTALL_RESULT,
                        42,
                        42,
                        PackageInstaller.STATUS_FAILURE_ABORTED,
                        false));
    }

    @Test
    public void exportedUpdateActivityNoLongerHandlesInstalledIntents() {
        for (Method m : UpdateActivity.class.getDeclaredMethods()) {
            if ("installed".equals(m.getName()) || "onNewIntent".equals(m.getName())) {
                throw new AssertionError("UpdateActivity must not declare " + m.getName());
            }
        }
    }

    @Test
    public void installerConfirmDispatchRespectsActivityResumeStateForBalSafety() {
        assertEquals(
                UpdateActivity.ConfirmDispatch.LAUNCH_FROM_ACTIVITY,
                UpdateActivity.decideConfirmDispatch(true, true));
        assertEquals(
                UpdateActivity.ConfirmDispatch.DEFER_UNTIL_RESUME,
                UpdateActivity.decideConfirmDispatch(true, false));
        assertEquals(
                UpdateActivity.ConfirmDispatch.FALLBACK_NEW_TASK,
                UpdateActivity.decideConfirmDispatch(false, false));
    }

    @Test
    public void deferredConfirmationSurvivesActivityDestructionAndResumesOnRecreation() {
        UpdateInstallReceiver.ConfirmHolder<String> holder = new UpdateInstallReceiver.ConfirmHolder<>();
        int sessionId = 42;

        // Activity recreation during an active download (empty holder) waits without abandoning the session.
        assertEquals(
                UpdateActivity.LaunchAction.WAIT_FOR_ACTIVE_DOWNLOAD,
                UpdateActivity.resolveLaunchAction(sessionId, true, true, holder));

        // Broadcast arrives while UpdateActivity is paused -> saved in static holder.
        holder.save(sessionId, "confirm://session/42");
        assertTrue(holder.hasForSession(sessionId));

        // UpdateActivity is destroyed (onDestroy does not clear holder) and later recreated/reopened.
        assertEquals(
                UpdateActivity.LaunchAction.RESUME_PENDING_CONFIRM,
                UpdateActivity.resolveLaunchAction(sessionId, true, false, holder));

        // Recreated UpdateActivity.onResume() consumes the confirmation once.
        UpdateInstallReceiver.DeferredConfirmation<String> resumed = holder.takeForSession(sessionId);
        assertNotNull(resumed);
        assertEquals(sessionId, resumed.sessionId);
        assertEquals("confirm://session/42", resumed.confirmIntent);
        assertFalse(holder.hasForSession(sessionId));
        assertNull(holder.takeForSession(sessionId));

        // Stale OS session (e.g. after process kill or OS expiry) clears stale state and offers fresh download.
        holder.save(sessionId, "confirm://stale");
        assertEquals(
                UpdateActivity.LaunchAction.CLEAR_STALE_AND_OFFER,
                UpdateActivity.resolveLaunchAction(sessionId, false, false, holder));
        assertFalse(holder.hasForSession(sessionId));

        // No saved session ID offers a fresh download normally.
        assertEquals(
                UpdateActivity.LaunchAction.NORMAL_OFFER,
                UpdateActivity.resolveLaunchAction(UpdateInstallReceiver.INVALID_SESSION_ID, false, false, holder));

        // Live OS session with an empty holder (e.g. after process death) abandons the orphan before offering retry.
        holder.save(sessionId, "confirm://session/42");
        holder.clearForSession(sessionId);
        assertEquals(
                UpdateActivity.LaunchAction.ABANDON_ORPHAN_AND_OFFER,
                UpdateActivity.resolveLaunchAction(sessionId, true, false, holder));

        // Commit-to-broadcast window: install flag stays true until recordPendingConfirm populates holder,
        // so recreation transitions directly from WAIT_FOR_ACTIVE_DOWNLOAD to RESUME_PENDING_CONFIRM.
        UpdateActivity.setInstallInProgressForTest(true);
        try {
            assertEquals(
                    UpdateActivity.LaunchAction.WAIT_FOR_ACTIVE_DOWNLOAD,
                    UpdateActivity.resolveLaunchAction(
                            sessionId, true, UpdateActivity.isInstallInProgress(), holder));
            UpdateActivity.recordPendingConfirm(holder, sessionId, "confirm://after-commit");
            assertFalse(UpdateActivity.isInstallInProgress());
            assertEquals(
                    UpdateActivity.LaunchAction.RESUME_PENDING_CONFIRM,
                    UpdateActivity.resolveLaunchAction(
                            sessionId, true, UpdateActivity.isInstallInProgress(), holder));
        } finally {
            UpdateActivity.setInstallInProgressForTest(false);
        }

        holder.save(sessionId, "confirm://session/42");
        holder.clearAll();
        assertNull(holder.peekForSession(sessionId));
    }
}
