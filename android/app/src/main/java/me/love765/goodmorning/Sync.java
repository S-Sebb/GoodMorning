package me.love765.goodmorning;

import android.app.Notification;
import android.app.NotificationChannel;
import android.app.NotificationManager;
import android.app.PendingIntent;
import android.app.job.JobInfo;
import android.app.job.JobScheduler;
import android.content.ComponentName;
import android.content.Context;
import android.content.Intent;
import android.content.SharedPreferences;
import android.graphics.Bitmap;
import android.graphics.BitmapFactory;
import android.graphics.BitmapShader;
import android.graphics.Canvas;
import android.graphics.Paint;
import android.graphics.Shader;
import android.net.Uri;

import org.json.JSONArray;
import org.json.JSONException;
import org.json.JSONObject;

import java.io.File;
import java.io.FileInputStream;
import java.io.FileOutputStream;
import java.io.IOException;
import java.nio.charset.StandardCharsets;
import java.time.DateTimeException;
import java.time.Instant;
import java.time.LocalDateTime;
import java.time.LocalTime;
import java.time.ZoneId;
import java.util.HashSet;
import java.util.Iterator;
import java.util.Set;
import java.util.concurrent.ExecutorService;
import java.util.concurrent.LinkedBlockingQueue;
import java.util.concurrent.RejectedExecutionException;
import java.util.concurrent.ThreadPoolExecutor;
import java.util.concurrent.TimeUnit;
import java.util.concurrent.atomic.AtomicBoolean;

/** Reads the app summary from the server and keeps the widgets, status notifications and event reminders up to date. */
final class Sync {
    private static final long PERIOD = 15 * 60 * 1000L;
    /** The browser chat's time away before a settled conversation opens fresh (quick-chat.js awayLimit). */
    static final long AWAY = 15 * 60 * 1000L;
    private static final long[] SOON_DELAYS = {30_000L, 60_000L, 120_000L, 240_000L};
    private static final Object LOCK = new Object();
    /** Guards every read-modify-write of the saved summary and of the ticks ({@link Ticks}). */
    static final Object CACHE = new Object();
    /** Shared bounded executor for background sync, refresh, generate, and tick network calls. */
    static final ExecutorService WORKER = createWorker();
    /** Coalesces bursty background refresh triggers so at most one refresh waits in {@link #WORKER}. */
    private static final AtomicBoolean REFRESH_QUEUED = new AtomicBoolean(false);
    /** The account's day turns at 04:00, as on the website. */
    static final LocalTime ROLLOVER = LocalTime.of(4, 0);

    private static ExecutorService createWorker() {
        ThreadPoolExecutor pool = new ThreadPoolExecutor(
                2, 2, 30L, TimeUnit.SECONDS,
                new LinkedBlockingQueue<>(32),
                runnable -> {
                    Thread thread = new Thread(runnable, "gm-sync-worker");
                    thread.setDaemon(true);
                    return thread;
                },
                new ThreadPoolExecutor.AbortPolicy());
        pool.allowCoreThreadTimeOut(true);
        return pool;
    }

    private Sync() {}

    private static SharedPreferences prefs(Context context) {
        return context.getSharedPreferences("sync", Context.MODE_PRIVATE);
    }

    private static File cache(Context context) {
        return new File(context.getFilesDir(), "sync.json");
    }

    /** The last summary the server sent with the ticks not yet confirmed applied, or an empty object. */
    static JSONObject cached(Context context) {
        synchronized (CACHE) {
            return Ticks.apply(stored(context), Ticks.load(context));
        }
    }

    /** The last summary as the server sent it. */
    private static JSONObject stored(Context context) {
        try (FileInputStream in = new FileInputStream(cache(context))) {
            return new JSONObject(Server.read(in, 4 << 20));
        } catch (IOException | JSONException missing) {
            return new JSONObject();
        }
    }

    /** Now by the server's clock as of the last summary, which the account's day follows rather than the phone's. */
    static Instant clock(Context context) {
        return Instant.ofEpochMilli(System.currentTimeMillis() + prefs(context).getLong("clock", 0));
    }

    /** The account's date at that moment: the day turns when its wall clock reaches 04:00. */
    static String date(Instant now, ZoneId zone) {
        LocalDateTime local = now.atZone(zone).toLocalDateTime();
        return (local.toLocalTime().isBefore(ROLLOVER) ? local.toLocalDate().minusDays(1) : local.toLocalDate()).toString();
    }

    /**
     * The account's today in the summary, so the widgets move on to the cached next day at 04:00 without
     * waiting for a sync. Null when the summary has no such day, or has it only from a server that sent no
     * tick IDs for days still to come (the next sync brings them).
     */
    static JSONObject today(JSONObject data, Instant now) {
        JSONObject schedule = data.optJSONObject("schedule");
        JSONArray days = schedule == null ? null : schedule.optJSONArray("days");
        if (days == null || days.length() == 0) return null;
        String date;
        try {
            date = date(now, ZoneId.of(schedule.optString("timezone")));
        } catch (DateTimeException unknown) {
            return days.optJSONObject(0);  // A summary from before it named the timezone.
        }
        for (int i = 0; i < days.length(); i++) {
            JSONObject day = days.optJSONObject(i);
            if (!date.equals(day.optString("date"))) continue;
            if (date.compareTo(schedule.optString("today", date)) <= 0) return day;
            JSONArray tasks = day.optJSONArray("tasks");
            for (int j = 0; tasks != null && j < tasks.length(); j++) {
                JSONObject task = tasks.optJSONObject(j);
                if (task.optString("id").isEmpty() && !"deadline".equals(task.optString("kind"))) return null;
            }
            return day;
        }
        return null;
    }

    static boolean linked(Context context) {
        return Api.token(context) != null;
    }

    /** Returns true if a new refresh task was queued, or false if one was already coalesced. */
    static boolean submitCoalesced(AtomicBoolean queuedFlag, ExecutorService executor, Runnable task) {
        if (!queuedFlag.compareAndSet(false, true)) return false;
        try {
            executor.execute(() -> {
                queuedFlag.set(false);
                task.run();
            });
            return true;
        } catch (RejectedExecutionException rejected) {
            queuedFlag.set(false);
            return false;
        }
    }

    static void inBackground(Context context) {
        Context app = context.getApplicationContext();
        if (!submitCoalesced(REFRESH_QUEUED, WORKER, () -> run(app))) {
            // If already coalesced nothing to do; if rejected, fall back to JobScheduler durability.
            if (!REFRESH_QUEUED.get()) scheduleRefresh(app);
        }
    }

    /** Schedules one coalesced, network-aware widget refresh job without blocking a broadcast receiver. */
    static void scheduleRefresh(Context context) {
        if (!linked(context)) return;
        JobScheduler scheduler = context.getSystemService(JobScheduler.class);
        if (scheduler.getPendingJob(Jobs.REFRESH) != null) return;
        scheduler.schedule(new JobInfo.Builder(Jobs.REFRESH, new ComponentName(context, SyncJob.class))
                .setRequiredNetworkType(JobInfo.NETWORK_TYPE_ANY)
                .build());
    }

    /** Maps a briefing edition code to its durable JobScheduler job ID, or 0 if invalid. */
    static int generateJobId(String edition) {
        if ("gm".equals(edition)) return Jobs.GENERATE_GM;
        if ("gn".equals(edition)) return Jobs.GENERATE_GN;
        return 0;
    }

    /** Schedules durable briefing generation for the requested edition without holding a broadcast deadline. */
    static boolean scheduleGenerate(Context context, String edition) {
        int jobId = generateJobId(edition);
        if (jobId == 0 || !linked(context)) return false;
        briefingState(context, edition, "working");
        JobScheduler scheduler = context.getSystemService(JobScheduler.class);
        scheduler.schedule(new JobInfo.Builder(jobId, new ComponentName(context, SyncJob.class))
                .setRequiredNetworkType(JobInfo.NETWORK_TYPE_ANY)
                .build());
        return true;
    }

    /** Runs every fifteen minutes while the phone is linked; Android batches it with other work. */
    static void schedule(Context context) {
        JobScheduler scheduler = context.getSystemService(JobScheduler.class);
        if (!linked(context)) {
            scheduler.cancel(Jobs.SYNC);
            return;
        }
        if (scheduler.getPendingJob(Jobs.SYNC) != null) return;
        scheduler.schedule(new JobInfo.Builder(Jobs.SYNC, new ComponentName(context, SyncJob.class))
                .setPeriodic(PERIOD)
                .setRequiredNetworkType(JobInfo.NETWORK_TYPE_ANY)
                .setPersisted(true)
                .build());
    }

    /** Returns whether a new summary arrived with the server's current conversation in it. */
    static boolean run(Context context) {
        Ticks.send(context);  // First, so the summary already holds them.
        synchronized (LOCK) {
            String token = Api.token(context);
            if (token == null) {
                forget(context);
                return false;
            }
            SharedPreferences prefs = prefs(context);
            long cursor = prefs.getLong("cursor", -1);
            JSONObject data;
            try {
                data = Api.sync(context, token, Math.max(cursor, 0));
            } catch (Api.Failure failure) {
                if (failure.status == 403) {
                    Api.forget(context);  // Unlinked in Settings: show the link prompt again.
                    forget(context);
                }
                return false;
            } catch (IOException | JSONException offline) {
                return false;  // The widgets keep showing the last summary.
            }
            // Null when the server couldn't read the conversations; {} when there are none.
            boolean chatChecked = !data.isNull("chat");
            try {
                if (chatChecked) observe(context, data.optJSONObject("chat"));
                JSONArray notifications = (JSONArray) data.remove("notifications");
                long now = System.currentTimeMillis();
                data.put("synced", now);
                Object server = data.remove("server_time");
                if (server instanceof Number) prefs.edit().putLong("clock", ((Number) server).longValue() - now).apply();
                synchronized (CACHE) {
                    JSONObject previous = stored(context);
                    for (String part : new String[] {"schedule", "reminders", "chat", "briefings", "weather"}) {
                        if (data.isNull(part) && previous.has(part)) data.put(part, previous.get(part));
                    }
                    write(context, data);
                    Ticks.settle(context, data);
                }
                long newest = Math.max(cursor, 0);
                for (int i = 0; i < notifications.length(); i++) newest = Math.max(newest, notifications.getJSONObject(i).getLong("seq"));
                // The first summary after linking only sets the starting point; old news stays quiet.
                if (cursor >= 0) post(context, notifications, cursor);
                Reminders.schedule(context, data);
                prefs.edit().putLong("cursor", newest).apply();
                if (busy(context)) soon(context, !prefs.contains("soon"));  // New work starts again at 30 seconds.
                else prefs.edit().remove("soon").apply();
                portrait(context, token, data.optJSONObject("secretary"));
            } catch (IOException | JSONException unreadable) {
                return false;
            }
            try {
                Notes.sync(context, token);
            } catch (IOException | JSONException offline) {
                // Waiting notes stay on the phone; the next run sends them.
            }
            // Taps held back by a refusal go out now with the summary's revision; any still waiting wait for the retry job.
            if (Ticks.pending(Ticks.load(context))) Ticks.send(context);
            Widgets.updateChanged(context);
            Ticks.arm(context, Jobs.TICKS);
            return chatChecked;
        }
    }

    /** Keeps a small copy of an uploaded portrait for the chat widget; built-in ones ship with the app. */
    private static void portrait(Context context, String token, JSONObject secretary) {
        String path = secretary == null || secretary.isNull("image") ? "" : secretary.optString("image");
        SharedPreferences prefs = prefs(context);
        if (path.isEmpty() || path.equals(prefs.getString("portrait", ""))) return;
        try {
            byte[] data = Api.portrait(context, token, path);
            Bitmap image = BitmapFactory.decodeByteArray(data, 0, data.length);
            if (image == null) return;
            // A round crop, like the built-in portraits and the website's portrait badge.
            int side = Math.min(image.getWidth(), image.getHeight());
            Bitmap square = Bitmap.createBitmap(image, (image.getWidth() - side) / 2, (image.getHeight() - side) / 2, side, side);
            Bitmap small = Bitmap.createBitmap(128, 128, Bitmap.Config.ARGB_8888);
            Paint paint = new Paint(Paint.ANTI_ALIAS_FLAG);
            paint.setShader(new BitmapShader(Bitmap.createScaledBitmap(square, 128, 128, true),
                    Shader.TileMode.CLAMP, Shader.TileMode.CLAMP));
            new Canvas(small).drawCircle(64, 64, 64, paint);
            try (FileOutputStream out = new FileOutputStream(new File(context.getFilesDir(), "portrait.png"))) {
                small.compress(Bitmap.CompressFormat.PNG, 100, out);
            }
            prefs.edit().putString("portrait", path).apply();
        } catch (IOException offline) {
            // The built-in portrait shows until the next check.
        }
    }

    static void forget(Context context) {
        synchronized (CACHE) {
            cache(context).delete();
        }
        Ticks.forget(context);
        new File(context.getFilesDir(), "portrait.png").delete();
        prefs(context).edit().clear().apply();
        context.getSystemService(JobScheduler.class).cancel(Jobs.SYNC);
        context.getSystemService(JobScheduler.class).cancel(Jobs.SOON);
        context.getSystemService(JobScheduler.class).cancel(Jobs.NOTES);
        context.getSystemService(JobScheduler.class).cancel(Jobs.DAY);
        context.getSystemService(JobScheduler.class).cancel(Jobs.REFRESH);
        context.getSystemService(JobScheduler.class).cancel(Jobs.GENERATE_GM);
        context.getSystemService(JobScheduler.class).cancel(Jobs.GENERATE_GN);
        Notes.forgetSent(context);
        Reminders.cancelAll(context);
        Widgets.updateAll(context);
    }

    /** Whether the account's work runs, or a briefing of today is being prepared, by the last summary. */
    static boolean busy(Context context) {
        JSONObject data = cached(context);
        if (data.optBoolean("busy")) return true;
        JSONObject briefings = data.optJSONObject("briefings");
        JSONObject editions = briefings == null ? null : briefings.optJSONObject("editions");
        if (editions == null) return false;
        for (String kind : new String[] {"gm", "gn"}) {
            JSONObject edition = editions.optJSONObject(kind);
            if (edition != null && "working".equals(edition.optString("state"))) return true;
        }
        return false;
    }

    /**
     * Checks again soon: after 30 seconds, then one, two and every four minutes while the work lasts.
     * again replaces a waiting check, as when it just ran or new work started; otherwise it is kept.
     */
    static void soon(Context context, boolean again) {
        JobScheduler scheduler = context.getSystemService(JobScheduler.class);
        if (!again && scheduler.getPendingJob(Jobs.SOON) != null) return;
        SharedPreferences prefs = prefs(context);
        int step = prefs.getInt("soon", 0);
        prefs.edit().putInt("soon", step + 1).apply();
        scheduler.schedule(new JobInfo.Builder(Jobs.SOON, new ComponentName(context, SyncJob.class))
                .setMinimumLatency(SOON_DELAYS[Math.min(step, SOON_DELAYS.length - 1)])
                .setRequiredNetworkType(JobInfo.NETWORK_TYPE_ANY)
                .build());
    }

    /** The briefings widgets' Generate button: shows the edition as being prepared at once, then asks the server. */
    static void generate(Context context, String kind) {
        String token = Api.token(context);
        if (token == null) return;
        briefingState(context, kind, "working");
        try {
            Api.generate(context, token, kind);
        } catch (IOException | JSONException failed) {
            // Offline, or the server's queue is full: the widget offers the button again.
            briefingState(context, kind, "failed");
            return;
        }
        run(context);
    }

    private static void briefingState(Context context, String kind, String state) {
        synchronized (CACHE) {
            try {
                JSONObject data = stored(context);
                JSONObject edition = data.getJSONObject("briefings").getJSONObject("editions").getJSONObject(kind);
                edition.put("state", state);
                write(context, data);
            } catch (IOException | JSONException ignored) {
                // No summary yet; the next one shows the state either way.
            }
        }
        Widgets.updateChanged(context);
    }

    /**
     * The conversation the chat widgets continue, or null for a fresh one. As in the browser's chat, a
     * settled conversation gives way after 15 minutes away; one still running, waiting for the user's
     * answer, or holding a reply not yet read stays. Away counts from when the user last left that
     * conversation on this phone, or wrote in it anywhere since; with no departure known, it stays.
     */
    static JSONObject current(JSONObject chat, long departedAt, long repliedAt, long now) {
        if (chat == null || chat.optString("id").isEmpty()) return null;
        return freshAt(chat, departedAt, repliedAt) <= now ? null : chat;
    }

    /** When the conversation would open fresh; Long.MAX_VALUE while it must stay. */
    static long freshAt(JSONObject chat, long departedAt, long repliedAt) {
        // A reply that came after the user left is one they haven't read yet.
        if (!"idle".equals(chat.optString("state")) || chat.optBoolean("unread") || departedAt <= 0 || repliedAt > departedAt) {
            return Long.MAX_VALUE;
        }
        return Math.max(departedAt, (long) (chat.optDouble("active", 0) * 1000)) + AWAY;
    }

    static JSONObject current(Context context, JSONObject data) {
        JSONObject chat = data.optJSONObject("chat");
        return chat == null ? null : current(chat, time(context, "departures", chat), time(context, "replies", chat), System.currentTimeMillis());
    }

    static long freshAt(Context context, JSONObject data) {
        JSONObject chat = data.optJSONObject("chat");
        return chat == null ? Long.MAX_VALUE : freshAt(chat, time(context, "departures", chat), time(context, "replies", chat));
    }

    /** The user just left this conversation on the phone: sent from the widget, or left its page in the app. */
    static void departed(Context context, String chat) {
        departed(context, chat, System.currentTimeMillis());
    }

    static void departed(Context context, String chat, long at) {
        remember(context, "departures", chat, at);
    }

    static void repliedAt(Context context, String chat, long at) {
        remember(context, "replies", chat, at);
    }

    /**
     * Notes when a conversation's reply arrived, as first seen here: it settled after running, or settled
     * with another reply than last seen. What was last seen is kept per conversation, so the phone notices
     * even after another conversation was the latest in between.
     */
    private static void observe(Context context, JSONObject chat) {
        if (chat == null || chat.optString("id").isEmpty()) return;
        String id = chat.optString("id");
        long now = System.currentTimeMillis();
        try {
            if (replyArrived(map(context, "observed").optJSONObject(id), chat)) repliedAt(context, id, now);
            remember(context, "observed", id, new JSONObject().put("at", now)
                    .put("state", chat.optString("state")).put("reply", chat.optString("reply_id")));
        } catch (JSONException ignored) {
            // Strings always fit.
        }
    }

    /** Whether the conversation settled with a new reply since it was last seen; unknown before its first sighting. */
    static boolean replyArrived(JSONObject seen, JSONObject chat) {
        return seen != null && "idle".equals(chat.optString("state"))
                && (!"idle".equals(seen.optString("state")) || !seen.optString("reply").equals(chat.optString("reply_id")));
    }

    private static long time(Context context, String kind, JSONObject chat) {
        return map(context, kind).optLong(chat.optString("id"), 0);
    }

    private static JSONObject map(Context context, String kind) {
        try {
            return new JSONObject(prefs(context).getString(kind, "{}"));
        } catch (JSONException unreadable) {
            return new JSONObject();
        }
    }

    /** Keeps an entry per conversation, a time or an object with one under "at", for the 20 most recent. */
    static JSONObject bounded(JSONObject entries, String chat, Object value) throws JSONException {
        entries.put(chat, value);
        while (entries.length() > 20) {
            String oldest = null;
            for (Iterator<String> keys = entries.keys(); keys.hasNext(); ) {
                String key = keys.next();
                if (oldest == null || at(entries, key) < at(entries, oldest)) oldest = key;
            }
            entries.remove(oldest);
        }
        return entries;
    }

    private static long at(JSONObject entries, String key) {
        JSONObject entry = entries.optJSONObject(key);
        return entry == null ? entries.optLong(key) : entry.optLong("at");
    }

    private static synchronized void remember(Context context, String kind, String chat, Object at) {
        try {
            prefs(context).edit().putString(kind, bounded(map(context, kind), chat, at).toString()).apply();
        } catch (JSONException ignored) {
            // A number always fits.
        }
    }

    /** Marks the latest conversation as waiting for its reply until the next summary arrives, which comes soon. */
    static void markSent(Context context, String chat) {
        if (chat != null) departed(context, chat);
        prefs(context).edit().remove("soon").apply();
        soon(context, true);
        synchronized (CACHE) {
            try {
                JSONObject data = stored(context);
                JSONObject summary = data.optJSONObject("chat");
                if (summary == null || !summary.optString("id").equals(chat)) summary = new JSONObject().put("id", chat == null ? "" : chat);
                summary.remove("undelivered");  // Any new message there replaces the one that wasn't sent.
                data.put("chat", summary.put("state", "running").put("reply", ""));
                write(context, data);
            } catch (IOException | JSONException ignored) {
                // The next summary corrects the widget either way.
            }
        }
        Widgets.updateChanged(context);
    }

    /** Called with {@link #CACHE} held; each write has its own temporary file, renamed over the summary. */
    private static void write(Context context, JSONObject data) throws IOException {
        File temporary = File.createTempFile("sync", ".tmp", context.getFilesDir());
        try {
            try (FileOutputStream out = new FileOutputStream(temporary)) {
                out.write(data.toString().getBytes(StandardCharsets.UTF_8));
            }
            if (!temporary.renameTo(cache(context))) throw new IOException("Could not save the summary");
        } finally {
            temporary.delete();
        }
    }

    /** A check as soon as there is a network, once; used when the account's day turns. */
    static void check(Context context, int job) {
        if (!linked(context)) return;
        context.getSystemService(JobScheduler.class).schedule(new JobInfo.Builder(job, new ComponentName(context, SyncJob.class))
                .setRequiredNetworkType(JobInfo.NETWORK_TYPE_ANY)
                .build());
    }

    private static void post(Context context, JSONArray notifications, long cursor) throws JSONException {
        NotificationManager manager = context.getSystemService(NotificationManager.class);
        if (!manager.areNotificationsEnabled()) return;
        context = Language.apply(context);
        manager.createNotificationChannel(new NotificationChannel("status",
                context.getString(R.string.channel_status), NotificationManager.IMPORTANCE_DEFAULT));
        for (int i = 0; i < notifications.length(); i++) {
            JSONObject item = notifications.getJSONObject(i);
            if (item.getLong("seq") <= cursor) continue;
            manager.notify(item.optString("tag"), 1, new Notification.Builder(context, "status")
                    .setSmallIcon(R.drawable.ic_notification)
                    .setContentTitle(item.optString("title"))
                    .setContentText(item.optString("body"))
                    .setStyle(new Notification.BigTextStyle().bigText(item.optString("body")))
                    .setContentIntent(open(context, item.optString("url"), (int) item.getLong("seq")))
                    .setAutoCancel(true)
                    .build());
        }
    }

    /** Opens a page of the linked server in the app. */
    static PendingIntent open(Context context, String path, int request) {
        Intent intent = new Intent(context, Launcher.class)
                .setData(Uri.parse(Server.get(context) + (path.startsWith("/") ? path : "/app")))
                .addFlags(Intent.FLAG_ACTIVITY_NEW_TASK);
        return PendingIntent.getActivity(context, request, intent, PendingIntent.FLAG_IMMUTABLE | PendingIntent.FLAG_UPDATE_CURRENT);
    }

    static Set<String> strings(SharedPreferences prefs, String key) {
        return new HashSet<>(prefs.getStringSet(key, new HashSet<>()));
    }
}
