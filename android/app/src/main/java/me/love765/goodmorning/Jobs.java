package me.love765.goodmorning;

/**
 * Every JobScheduler job ID the app uses. Android keeps one pending job per ID for the whole app, so
 * scheduling a job replaces any other job with the same ID; each needs its own number, and retired numbers
 * stay listed so they are not reused while an old install may still have them pending.
 */
final class Jobs {
    /** Retired: the daily release check of earlier versions, cancelled by {@link UpdateJob#schedule}. */
    static final int OLD_UPDATES = 1;
    /** The periodic summary check ({@link Sync}). */
    static final int SYNC = 2;
    /** Extra checks while the account's work runs, so its notification and widgets follow soon after it ends. */
    static final int SOON = 3;
    /** Sends waiting notes as soon as the phone is online ({@link Notes}). Earlier versions also used it for {@link #UPDATES}. */
    static final int NOTES = 4;
    /** Retries the waiting taps with back-off, while the server can't take them ({@link Ticks}). */
    static final int TICKS = 5;
    /** A check soon after the account's day turns, for a summary without the new day's tick IDs. */
    static final int DAY = 6;
    /** Sends the taps right after a tap; see {@link Ticks#schedules}. */
    static final int TAP = 7;
    /** The hourly release check ({@link UpdateJob}). */
    static final int UPDATES = 8;
    /** A coalesced widget-triggered summary refresh ({@link Sync#scheduleRefresh}). */
    static final int REFRESH = 9;
    /** Durable widget-triggered morning briefing generation ({@link Sync#scheduleGenerate}). */
    static final int GENERATE_GM = 10;
    /** Durable widget-triggered evening briefing generation ({@link Sync#scheduleGenerate}). */
    static final int GENERATE_GN = 11;

    private Jobs() {}
}
