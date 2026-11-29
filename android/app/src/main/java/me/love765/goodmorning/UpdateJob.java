package me.love765.goodmorning;

import android.app.job.JobInfo;
import android.app.job.JobParameters;
import android.app.job.JobScheduler;
import android.app.job.JobService;
import android.content.ComponentName;
import android.content.Context;

/**
 * An hourly release check that Android batches with other work and runs only when online,
 * so updates are noticed even while the app stays open in the background for days.
 */
public class UpdateJob extends JobService {
    private static final long PERIOD = 60 * 60 * 1000L;

    static void schedule(Context context) {
        JobScheduler scheduler = context.getSystemService(JobScheduler.class);
        scheduler.cancel(Jobs.OLD_UPDATES);
        // Earlier versions used the notes' ID; a check left there would run beside this one until a note replaced it.
        JobInfo old = scheduler.getPendingJob(Jobs.NOTES);
        if (old != null && old.getService().getClassName().equals(UpdateJob.class.getName())) scheduler.cancel(Jobs.NOTES);
        if (scheduler.getPendingJob(Jobs.UPDATES) != null) return;
        scheduler.schedule(new JobInfo.Builder(Jobs.UPDATES, new ComponentName(context, UpdateJob.class))
                .setPeriodic(PERIOD)
                .setRequiredNetworkType(JobInfo.NETWORK_TYPE_ANY)
                .setPersisted(true)
                .build());
    }

    @Override
    public boolean onStartJob(JobParameters params) {
        new Thread(() -> {
            Updates.check(this);
            jobFinished(params, false);
        }).start();
        return true;
    }

    @Override
    public boolean onStopJob(JobParameters params) {
        return true;
    }
}
