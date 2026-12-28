package me.love765.goodmorning;

import android.app.job.JobParameters;
import android.app.job.JobService;
import android.os.Handler;
import android.os.Looper;

import java.util.Map;
import java.util.concurrent.ConcurrentHashMap;
import java.util.concurrent.Future;
import java.util.concurrent.RejectedExecutionException;
import java.util.concurrent.atomic.AtomicBoolean;

/**
 * The periodic summary check, the extra checks while the account's work runs and after the day turns,
 * widget-triggered refresh/generate actions, and sending waiting notes and ticks; see {@link Sync}.
 * Notes and ticks the server couldn't take yet ask to run again.
 */
public class SyncJob extends JobService {
    private static Handler mainHandler;
    private final Map<Integer, RunningJob> activeJobs = new ConcurrentHashMap<>();

    private static synchronized Handler mainHandler() {
        if (mainHandler == null) {
            mainHandler = new Handler(Looper.getMainLooper());
        }
        return mainHandler;
    }

    static final class RunningJob {
        final AtomicBoolean stopped = new AtomicBoolean(false);
        volatile Future<?> future;

        void cancel() {
            stopped.set(true);
            Future<?> task = future;
            if (task != null) task.cancel(true);
        }

        boolean shouldContinue() {
            return !stopped.get() && !Thread.currentThread().isInterrupted();
        }
    }

    static boolean cancelActiveJob(Map<Integer, RunningJob> active, int jobId) {
        RunningJob job = active.remove(jobId);
        if (job == null) return false;
        job.cancel();
        return true;
    }

    static boolean finishActiveJob(Map<Integer, RunningJob> active, int jobId, RunningJob job) {
        boolean removed = active.remove(jobId, job);
        return removed && !job.stopped.get();
    }

    @Override
    public boolean onStartJob(JobParameters params) {
        int jobId = params.getJobId();
        RunningJob job = new RunningJob();
        RunningJob previous = activeJobs.put(jobId, job);
        if (previous != null) previous.cancel();
        try {
            Future<?> future = Sync.WORKER.submit(() -> {
                boolean again = false;
                boolean completed = false;
                try {
                    if (!job.shouldContinue()) return;
                    switch (jobId) {
                        case Jobs.GENERATE_GM -> Sync.generate(this, "gm");
                        case Jobs.GENERATE_GN -> Sync.generate(this, "gn");
                        default -> Sync.run(this);
                    }
                    if (!job.shouldContinue()) return;
                    again = switch (jobId) {
                        case Jobs.NOTES -> Notes.waiting(this);
                        case Jobs.TICKS -> Sync.linked(this) && Ticks.pending(Ticks.load(this));
                        default -> false;
                    };
                    completed = true;
                } finally {
                    final boolean needsReschedule = again;
                    final boolean scheduleSoon = completed && jobId == Jobs.SOON && Sync.busy(this);
                    mainHandler().post(() -> {
                        if (finishActiveJob(activeJobs, jobId, job)) {
                            jobFinished(params, needsReschedule);
                            // Only now, as a check scheduled while this one still ran would be dropped.
                            if (scheduleSoon) Sync.soon(this, true);
                        }
                    });
                }
            });
            job.future = future;
            if (job.stopped.get()) future.cancel(true);
            return true;
        } catch (RejectedExecutionException rejected) {
            // Return true so Android honors the asynchronous jobFinished(params, true) reschedule.
            mainHandler().post(() -> {
                if (finishActiveJob(activeJobs, jobId, job)) {
                    jobFinished(params, true);
                }
            });
            return true;
        }
    }

    @Override
    public boolean onStopJob(JobParameters params) {
        cancelActiveJob(activeJobs, params.getJobId());
        return true;
    }
}
