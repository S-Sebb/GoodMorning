package me.love765.goodmorning;

import android.app.job.JobParameters;
import android.app.job.JobService;

/**
 * The periodic summary check, the extra checks while the account's work runs and after the day turns, and
 * sending waiting notes and ticks; see {@link Sync}. Notes and ticks the server couldn't take yet ask to run again.
 */
public class SyncJob extends JobService {
    @Override
    public boolean onStartJob(JobParameters params) {
        new Thread(() -> {
            Sync.run(this);
            int job = params.getJobId();
            jobFinished(params, job == Notes.JOB ? Notes.waiting(this) : job == Ticks.JOB && Sync.linked(this) && Ticks.pending(Ticks.load(this)));
            // Only now, as a check scheduled while this one still ran would be dropped.
            if (params.getJobId() == Sync.SOON && Sync.busy(this)) Sync.soon(this, true);
        }).start();
        return true;
    }

    @Override
    public boolean onStopJob(JobParameters params) {
        return true;
    }
}
