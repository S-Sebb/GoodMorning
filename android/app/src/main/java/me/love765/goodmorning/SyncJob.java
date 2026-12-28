package me.love765.goodmorning;

import android.app.job.JobParameters;
import android.app.job.JobService;

import java.util.concurrent.RejectedExecutionException;

/**
 * The periodic summary check, the extra checks while the account's work runs and after the day turns,
 * widget-triggered refresh/generate actions, and sending waiting notes and ticks; see {@link Sync}.
 * Notes and ticks the server couldn't take yet ask to run again.
 */
public class SyncJob extends JobService {
    @Override
    public boolean onStartJob(JobParameters params) {
        int jobId = params.getJobId();
        try {
            Sync.WORKER.execute(() -> {
                switch (jobId) {
                    case Jobs.GENERATE_GM -> Sync.generate(this, "gm");
                    case Jobs.GENERATE_GN -> Sync.generate(this, "gn");
                    default -> Sync.run(this);
                }
                boolean again = switch (jobId) {
                    case Jobs.NOTES -> Notes.waiting(this);
                    case Jobs.TICKS -> Sync.linked(this) && Ticks.pending(Ticks.load(this));
                    default -> false;
                };
                jobFinished(params, again);
                // Only now, as a check scheduled while this one still ran would be dropped.
                if (jobId == Jobs.SOON && Sync.busy(this)) Sync.soon(this, true);
            });
            return true;
        } catch (RejectedExecutionException rejected) {
            jobFinished(params, true);
            return false;
        }
    }

    @Override
    public boolean onStopJob(JobParameters params) {
        return true;
    }
}
