package me.love765.goodmorning;

import android.annotation.SuppressLint;
import android.app.job.JobInfo;
import android.app.job.JobScheduler;
import android.appwidget.AppWidgetManager;
import android.content.ComponentName;
import android.content.Context;
import android.content.SharedPreferences;

import org.json.JSONArray;
import org.json.JSONException;
import org.json.JSONObject;

import java.io.IOException;
import java.util.ArrayList;
import java.util.Comparator;
import java.util.Iterator;
import java.util.List;
import java.util.UUID;

/**
 * The widgets' ticks, kept on the phone until the server confirms them, so a tap shows at once and survives
 * being offline. It holds what the server last confirmed per to-do and day, the latest revision per to-do
 * (one routine shares it across its days), and one queue of taps in the order they were made. A tap not
 * sent yet and its opposite cancel out; the rest go out one at a time, in order. A tap takes the to-do's
 * latest revision when it first goes out and keeps that whole request, retry key included, until the server
 * answers it. Every widget reads the summary with these applied ({@link Sync#cached}), so they never disagree.
 */
final class Ticks {
    /** How long a tick's Undo shows; the list keeps its order until then. */
    static final long UNDO = 5000;
    /** How long a refused tap's message stays in the widget, at most until the day turns. */
    static final long NOTE = 10 * 60_000L;
    private static final Object SENDING = new Object();

    private Ticks() {}

    // The rules, on the saved state alone, so tests need no phone.

    static String key(String id, String date) {
        return id + "|" + date;
    }

    private static JSONObject object(JSONObject state, String name) throws JSONException {
        JSONObject value = state.optJSONObject(name);
        if (value == null) state.put(name, value = new JSONObject());
        return value;
    }

    private static JSONArray queue(JSONObject state) throws JSONException {
        JSONArray queue = state.optJSONArray("queue");
        if (queue == null) state.put("queue", queue = new JSONArray());
        return queue;
    }

    private static String key(JSONObject tap) {
        return key(tap.optString("id"), tap.optString("date"));
    }

    /** The last waiting tap on that to-do and day, or null. */
    private static JSONObject last(JSONObject state, String key) {
        JSONArray queue = state.optJSONArray("queue");
        for (int i = queue == null ? -1 : queue.length() - 1; i >= 0; i--) {
            if (key.equals(key(queue.optJSONObject(i)))) return queue.optJSONObject(i);
        }
        return null;
    }

    /** What the row shows: its last waiting tap, or what the server confirmed, or else the summary's mark. */
    static boolean shown(JSONObject state, String key, boolean summary) {
        JSONObject last = last(state, key);
        if (last != null) return last.optBoolean("done");
        JSONObject item = state.optJSONObject("items") == null ? null : state.optJSONObject("items").optJSONObject(key);
        return item == null ? summary : item.optBoolean("done");
    }

    /** Whether a tap on that row waits for the server's answer. */
    static boolean waiting(JSONObject state, String key) {
        return last(state, key) != null;
    }

    /** Whether any tap waits for the server's answer. */
    static boolean pending(JSONObject state) {
        JSONArray queue = state.optJSONArray("queue");
        return queue != null && queue.length() > 0;
    }

    /**
     * One tap on a row of the summary (with these ticks applied): flips it, and holds the list's order for
     * the Undo unless quiet (Undo itself). Returns whether the row now shows done.
     */
    static boolean tap(JSONObject state, JSONObject task, String date, String retry, long now, boolean quiet) throws JSONException {
        String id = task.getString("id");
        String key = key(id, date);
        boolean before = shown(state, key, task.optBoolean("done"));
        JSONObject items = object(state, "items");
        if (!items.has(key)) items.put(key, new JSONObject().put("done", task.optBoolean("done")).put("text", task.optString("text")));
        JSONObject revisions = object(state, "revisions");
        revisions.put(id, Math.max(revisions.optInt(id), task.optInt("revision")));
        JSONObject last = last(state, key);
        JSONArray queue = queue(state);
        // A tap that may have reached the server is resolved by its retry first, so only unsent ones cancel.
        if (last != null && !last.has("body")) {
            for (int i = queue.length() - 1; i >= 0; i--) {
                if (queue.getJSONObject(i) == last) {
                    queue.remove(i);
                    break;
                }
            }
        } else {
            queue.put(new JSONObject().put("id", id).put("date", date).put("done", !before).put("key", retry));
        }
        state.remove("note");
        if (quiet) {
            state.remove("undo");
        } else {
            JSONObject undo = undo(state, now);
            JSONObject frozen = undo == null ? new JSONObject() : undo.getJSONObject("frozen");
            if (!frozen.has(key)) frozen.put(key, before);  // Where the row stood before this Undo began.
            state.put("undo", new JSONObject().put("key", key).put("until", now + UNDO).put("frozen", frozen));
        }
        return !before;
    }

    /** The Undo showing now, or null. */
    static JSONObject undo(JSONObject state, long now) {
        JSONObject undo = state.optJSONObject("undo");
        return undo != null && undo.optLong("until") > now ? undo : null;
    }

    /**
     * The request for the first waiting tap, or null when none waits or it must wait for a new summary. Its
     * first time out it takes the to-do's latest revision and keeps that request, so a retry repeats it
     * exactly and the server can recognise it.
     */
    static JSONObject next(JSONObject state) throws JSONException {
        JSONArray queue = queue(state);
        if (queue.length() == 0) return null;
        JSONObject tap = queue.getJSONObject(0);
        // Its to-do just changed elsewhere: the next summary brings the revision to send it with.
        if (!tap.has("body") && object(state, "stale").has(tap.getString("id"))) return null;
        if (!tap.has("body")) {
            tap.put("body", new JSONObject().put("id", tap.getString("id")).put("date", tap.getString("date"))
                    .put("revision", object(state, "revisions").optInt(tap.getString("id"))).put("done", tap.getBoolean("done"))
                    .put("key", tap.getString("key")));
        }
        return tap.getJSONObject("body");
    }

    /** The server saved the first waiting tap: later ones go out with the revision it gave. */
    static void confirmed(JSONObject state, JSONObject saved) throws JSONException {
        JSONArray queue = queue(state);
        if (queue.length() == 0) return;
        JSONObject tap = (JSONObject) queue.remove(0);
        object(state, "items").getJSONObject(key(tap)).put("done", saved.getBoolean("done"));
        // An answer can come after a newer summary; the known revision never goes back.
        JSONObject revisions = object(state, "revisions");
        revisions.put(tap.getString("id"), Math.max(revisions.optInt(tap.getString("id")), saved.getInt("revision")));
    }

    /**
     * The server refused the first waiting tap: that row drops its waiting taps and goes back to what the
     * server last confirmed, with the reason until the day turns. The to-do's taps on other days wait for
     * the next summary's revision instead of going out with one the server no longer accepts.
     */
    static void refused(JSONObject state, String reason, long now, String day) throws JSONException {
        JSONArray queue = queue(state);
        if (queue.length() == 0) return;
        String key = key(queue.getJSONObject(0));
        object(state, "stale").put(queue.getJSONObject(0).getString("id"), true);
        for (int i = queue.length() - 1; i >= 0; i--) if (key.equals(key(queue.getJSONObject(i)))) queue.remove(i);
        JSONObject item = object(state, "items").getJSONObject(key);
        state.put("note", new JSONObject().put("title", item.optString("text")).put("reason", reason)
                .put("until", now + NOTE).put("day", day));
        JSONObject undo = state.optJSONObject("undo");
        if (undo != null && key.equals(undo.optString("key"))) state.remove("undo");
    }

    /**
     * The refused tap's message while it still shows on that day, or "": with the row's title, or (titled
     * false, where the row shows beside it) the reason alone.
     */
    static String note(JSONObject state, long now, String day, boolean titled) {
        JSONObject note = state.optJSONObject("note");
        if (note == null || note.optLong("until") <= now || !note.optString("day").equals(day)) return "";
        return titled ? "“" + note.optString("title") + "”: " + note.optString("reason") : note.optString("reason");
    }

    /** Whether a tap waits because the server could not be reached. */
    static boolean offline(JSONObject state) {
        return state.optBoolean("offline") && pending(state);
    }

    /** The summary as the widgets show it: each row's mark, its to-do's latest revision, and "waiting" while a tap on it does. */
    static JSONObject apply(JSONObject data, JSONObject state) {
        JSONObject schedule = data.optJSONObject("schedule");
        JSONArray days = schedule == null ? null : schedule.optJSONArray("days");
        JSONObject items = state.optJSONObject("items");
        JSONObject revisions = state.optJSONObject("revisions");
        if (items == null || revisions == null) return data;
        for (int i = 0; days != null && i < days.length(); i++) {
            JSONObject day = days.optJSONObject(i);
            JSONArray tasks = day.optJSONArray("tasks");
            for (int j = 0; tasks != null && j < tasks.length(); j++) {
                JSONObject task = tasks.optJSONObject(j);
                String id = task.optString("id");
                if (id.isEmpty()) continue;
                String key = key(id, day.optString("date"));
                try {
                    if (revisions.has(id)) task.put("revision", Math.max(task.optInt("revision"), revisions.optInt(id)));
                    if (items.has(key) || waiting(state, key)) {
                        task.put("done", shown(state, key, task.optBoolean("done"))).put("waiting", waiting(state, key));
                    }
                } catch (JSONException ignored) {
                    // Booleans and numbers always fit.
                }
            }
        }
        return data;
    }

    /**
     * After a new summary: taps not sent yet take any newer revision it carries, and rows with no waiting
     * tap are dropped once it carries their to-do's revision or no longer has them.
     */
    static void prune(JSONObject state, JSONObject data) throws JSONException {
        JSONObject items = object(state, "items");
        JSONObject revisions = object(state, "revisions");
        for (Iterator<String> ids = revisions.keys(); ids.hasNext(); ) {
            String id = ids.next();
            int newest = revisions.getInt(id);
            JSONObject schedule = data.optJSONObject("schedule");
            JSONArray days = schedule == null ? null : schedule.optJSONArray("days");
            for (int i = 0; days != null && i < days.length(); i++) {
                JSONObject task = row(data, id, days.getJSONObject(i).optString("date"));
                if (task != null) newest = Math.max(newest, task.optInt("revision"));
            }
            revisions.put(id, newest);
        }
        state.remove("stale");  // Every to-do now has the summary's revision.
        List<String> settled = new ArrayList<>();
        for (Iterator<String> keys = items.keys(); keys.hasNext(); ) {
            String key = keys.next();
            if (waiting(state, key)) continue;
            int split = key.lastIndexOf('|');
            String id = key.substring(0, split);
            JSONObject task = row(data, id, key.substring(split + 1));
            if (task == null || task.optInt("revision") >= revisions.optInt(id)) settled.add(key);
        }
        for (String key : settled) items.remove(key);
        List<String> known = new ArrayList<>();
        for (Iterator<String> ids = revisions.keys(); ids.hasNext(); ) known.add(ids.next());
        for (String id : known) {
            boolean used = false;
            for (Iterator<String> keys = items.keys(); keys.hasNext(); ) used |= keys.next().startsWith(id + "|");
            JSONArray queue = queue(state);
            for (int i = 0; i < queue.length(); i++) used |= id.equals(queue.getJSONObject(i).optString("id"));
            if (!used) revisions.remove(id);
        }
    }

    static JSONObject row(JSONObject data, String id, String date) {
        JSONObject schedule = data.optJSONObject("schedule");
        JSONArray days = schedule == null ? null : schedule.optJSONArray("days");
        for (int i = 0; days != null && i < days.length(); i++) {
            JSONObject day = days.optJSONObject(i);
            if (!date.equals(day.optString("date"))) continue;
            JSONArray tasks = day.optJSONArray("tasks");
            for (int j = 0; tasks != null && j < tasks.length(); j++) {
                if (id.equals(tasks.optJSONObject(j).optString("id"))) return tasks.optJSONObject(j);
            }
        }
        return null;
    }

    /** A row the widgets may tick: a planned to-do or habit, not a deadline. They show it only on the account's today. */
    static boolean tickable(JSONObject task) {
        return !task.optString("id").isEmpty() && !"deadline".equals(task.optString("kind"));
    }

    /** A day's checklist, as the Today widget shows it. */
    static final class Checklist {
        final String date;
        /** Rows by where they stand: open first, then under "Done · N". */
        final List<JSONObject> open = new ArrayList<>(), done = new ArrayList<>();
        /** Rows that count, without optional ones, and how many of them are done. */
        int total, finished;

        Checklist(String date) {
            this.date = date;
        }

        boolean allDone() {
            return total > 0 && finished == total && open.isEmpty();
        }
    }

    /**
     * Timed rows first, by their time of day (a part of day counts as its start), then untimed ones; at the
     * same time and among untimed rows, routines before other to-dos, each in the schedule's order. Events,
     * deadlines and stopped habits stay out. While an Undo shows, rows ticked since it began stay where they were.
     */
    static Checklist checklist(JSONObject day, JSONObject state, long now) {
        Checklist list = new Checklist(day.optString("date"));
        JSONObject undo = undo(state, now);
        JSONObject frozen = undo == null ? new JSONObject() : undo.optJSONObject("frozen");
        JSONArray tasks = day.optJSONArray("tasks");
        List<JSONObject> rows = new ArrayList<>();
        for (int i = 0; tasks != null && i < tasks.length(); i++) {
            if (tickable(tasks.optJSONObject(i))) rows.add(tasks.optJSONObject(i));
        }
        // A stable sort, so rows that tie keep the schedule's order.
        rows.sort(Comparator.comparingInt((JSONObject task) -> minutes(task.optString("time_of_day")))
                .thenComparing(task -> !"routine".equals(task.optString("kind"))));
        for (JSONObject task : rows) {
            String key = key(task.optString("id"), list.date);
            boolean placed = frozen.has(key) ? frozen.optBoolean(key) : task.optBoolean("done");
            (placed ? list.done : list.open).add(task);
            if (task.optBoolean("optional")) continue;
            list.total++;
            if (task.optBoolean("done")) list.finished++;
        }
        return list;
    }

    /**
     * A row's time of day if valid, else "" (untimed): "HH:MM" from 00:00 to 23:59 in ASCII digits, or a part of
     * day, as the server checks it. A cached value from anywhere else never breaks the widget.
     */
    static String timeOfDay(String time) {
        return time.matches("morning|afternoon|evening|([01][0-9]|2[0-3]):[0-5][0-9]") ? time : "";
    }

    /** Minutes from midnight for a time of day, a part of day at its start, as on the website; untimed rows last. */
    static int minutes(String time) {
        switch (timeOfDay(time)) {
            case "morning": return 6 * 60;
            case "afternoon": return 12 * 60;
            case "evening": return 18 * 60;
            case "": return Integer.MAX_VALUE;  // Untimed, invalid, or a summary from before times of day.
            default: return Integer.parseInt(time.substring(0, 2)) * 60 + Integer.parseInt(time.substring(3));
        }
    }

    // The saved state and the network. The state shares the summary's lock, so a tap, a new summary and
    // its pruning never interleave.

    private static SharedPreferences prefs(Context context) {
        return context.getSharedPreferences("ticks", Context.MODE_PRIVATE);
    }

    static JSONObject load(Context context) {
        synchronized (Sync.CACHE) {
            try {
                return new JSONObject(prefs(context).getString("state", "{}"));
            } catch (JSONException unreadable) {
                return new JSONObject();
            }
        }
    }

    /** On disk before it returns, so a tap survives the process ending right after its broadcast. */
    @SuppressLint("ApplySharedPref")
    private static void save(Context context, JSONObject state) {
        prefs(context).edit().putString("state", state.toString()).commit();
    }

    @SuppressLint("ApplySharedPref")
    static void forget(Context context) {
        synchronized (Sync.CACHE) {
            prefs(context).edit().clear().commit();
        }
        context.getSystemService(JobScheduler.class).cancel(Jobs.TICKS);
        context.getSystemService(JobScheduler.class).cancel(Jobs.TAP);
    }

    /**
     * A tap from a widget on that to-do of that day, saved before this returns; ignored when the summary no
     * longer has the row. A job sends it, so it goes out even if the app is closed right after.
     */
    static void tap(Context context, String id, String date, boolean quiet) {
        tap(context, id, date, quiet, true);
    }

    /**
     * Records a tap on disk; callers that need the fastest widget redraw pass {@code arm = false} and call
     * {@link #arm(Context, int)} right after updating the tapped widget, before their broadcast ends.
     */
    static boolean tap(Context context, String id, String date, boolean quiet, boolean arm) {
        synchronized (Sync.CACHE) {
            JSONObject task = row(Sync.cached(context), id, date);
            if (task == null) return false;
            JSONObject state = load(context);
            try {
                tap(state, task, date, UUID.randomUUID().toString(), System.currentTimeMillis(), quiet);
            } catch (JSONException ignored) {
                return false;  // Strings, booleans and numbers always fit.
            }
            save(context, state);
        }
        if (arm) arm(context, Jobs.TAP);
        return true;
    }

    /** Called with the summary's lock held, right after a new summary is saved. */
    static void settle(Context context, JSONObject data) {
        JSONObject state = load(context);
        try {
            prune(state, data);
        } catch (JSONException ignored) {
            return;
        }
        save(context, state);
    }

    /**
     * Sends the waiting taps one at a time and redraws the widgets after each answer. Unreachable, it stops
     * and leaves them for the job. Returns the last refusal's message, or null.
     */
    static String send(Context context) {
        String token = Api.token(context);
        if (token == null) return null;
        String refusal = null;
        synchronized (SENDING) {
            while (true) {
                JSONObject body;
                synchronized (Sync.CACHE) {
                    JSONObject state = load(context);
                    try {
                        body = next(state);
                    } catch (JSONException unreadable) {
                        body = null;
                    }
                    if (body == null) {
                        if (state.remove("offline") != null) save(context, state);
                        break;
                    }
                    save(context, state);
                }
                try {
                    JSONObject saved = Api.tick(context, token, body);
                    synchronized (Sync.CACHE) {
                        JSONObject state = load(context);
                        confirmed(state, saved);
                        state.remove("offline");
                        save(context, state);
                    }
                } catch (Api.Failure failure) {
                    if (failure.status == 403 || failure.status == 429 || failure.status >= 500) {
                        unreachable(context);  // Unlinked (the sync shows the prompt) or busy: the tap waits.
                        break;
                    }
                    // The server's 409 sentence is written for its web page; the app says it in its own words.
                    String reason = Language.apply(context).getString(failure.status == 409 ? R.string.widget_tick_changed
                            : R.string.widget_tick_failed);
                    long now = System.currentTimeMillis();
                    synchronized (Sync.CACHE) {
                        JSONObject state = load(context);
                        JSONObject today = Sync.today(Sync.cached(context), Sync.clock(context));
                        String day = today == null ? "" : today.optString("date");
                        try {
                            refused(state, reason, now, day);
                        } catch (JSONException ignored) {
                            // Strings always fit.
                        }
                        save(context, state);
                        refusal = note(state, now, day, true);
                    }
                    Widgets.redrawAt(context, now + NOTE, Widgets.NOTE_ENDS);
                } catch (IOException | JSONException offline) {
                    unreachable(context);
                    break;
                } finally {
                    Widgets.updateTicks(context, AppWidgetManager.INVALID_APPWIDGET_ID);
                }
            }
        }
        return refusal;
    }

    private static void unreachable(Context context) {
        synchronized (Sync.CACHE) {
            JSONObject state = load(context);
            try {
                state.put("offline", true);
            } catch (JSONException ignored) {
                // Booleans always fit.
            }
            save(context, state);
        }
    }

    /**
     * Whether to schedule that job for the waiting taps. A tap always schedules its own job, even while
     * one runs: one that just found the queue empty may still count as pending until Android removes it,
     * and would never see the tap. The retry job is scheduled once and asks to run again from inside
     * ({@link SyncJob}), backing off from 30 seconds.
     */
    static boolean schedules(int job, boolean waiting, boolean scheduled) {
        return waiting && (job == Jobs.TAP || !scheduled);
    }

    /** Makes sure a job sends the waiting taps once there is a network, even after the app is closed or the phone restarts. */
    static void arm(Context context, int job) {
        JobScheduler scheduler = context.getSystemService(JobScheduler.class);
        if (!schedules(job, pending(load(context)), scheduler.getPendingJob(job) != null)) return;
        JobInfo.Builder builder = new JobInfo.Builder(job, new ComponentName(context, SyncJob.class))
                .setRequiredNetworkType(JobInfo.NETWORK_TYPE_ANY)
                .setPersisted(true);
        if (job == Jobs.TICKS) builder.setBackoffCriteria(30_000L, JobInfo.BACKOFF_POLICY_EXPONENTIAL);
        scheduler.schedule(builder.build());
    }
}
