package me.love765.goodmorning;

import android.app.AlarmManager;
import android.app.Notification;
import android.app.NotificationChannel;
import android.app.NotificationManager;
import android.app.PendingIntent;
import android.content.BroadcastReceiver;
import android.content.Context;
import android.content.Intent;
import android.content.SharedPreferences;
import android.os.Build;

import org.json.JSONArray;
import org.json.JSONException;
import org.json.JSONObject;

import java.util.ArrayList;
import java.util.Iterator;
import java.util.List;
import java.util.Set;

/**
 * Event reminders as alarms on the phone, for phones without Web Push: they fire on time even
 * offline, and need no server contact at all once scheduled.
 */
public class Reminders extends BroadcastReceiver {
    static final int MAX_FIRED = 200;
    static final long FIRED_TTL_MS = 30L * 24 * 60 * 60 * 1000L;
    private static final String PREF_FIRED_LEGACY = "fired";
    private static final String PREF_FIRED_AT = "fired_at";
    private static final Object FIRED_LOCK = new Object();

    private static SharedPreferences prefs(Context context) {
        return context.getSharedPreferences("reminders", Context.MODE_PRIVATE);
    }

    private static JSONObject loadFired(SharedPreferences prefs, long now) {
        String raw = prefs.getString(PREF_FIRED_AT, null);
        Set<String> legacy = prefs.contains(PREF_FIRED_LEGACY) ? Sync.strings(prefs, PREF_FIRED_LEGACY) : null;
        return parseFired(raw, legacy, now);
    }

    static JSONObject parseFired(String raw, Set<String> legacyFired, long now) {
        JSONObject fired = new JSONObject();
        if (raw != null && !raw.isEmpty()) {
            try {
                fired = new JSONObject(raw);
            } catch (JSONException ignored) {
                fired = new JSONObject();
            }
        }
        if (legacyFired != null) {
            for (String key : legacyFired) {
                if (key != null && !key.isEmpty() && !fired.has(key)) {
                    try {
                        fired.put(key, now);
                    } catch (JSONException ignored) {
                        // String keys and long timestamps cannot fail.
                    }
                }
            }
        }
        pruneFired(fired, now, MAX_FIRED);
        return fired;
    }

    static boolean recordFired(JSONObject fired, String key, long now) {
        pruneFired(fired, now, MAX_FIRED);
        if (key == null || key.isEmpty() || fired.has(key)) return false;
        try {
            fired.put(key, now);
        } catch (JSONException ignored) {
            return false;
        }
        pruneFired(fired, now, MAX_FIRED);
        return true;
    }

    static void pruneFired(JSONObject fired, long now, int maxEntries) {
        long cutoff = now - FIRED_TTL_MS;
        List<String> expired = new ArrayList<>();
        Iterator<String> keys = fired.keys();
        while (keys.hasNext()) {
            String k = keys.next();
            long ts = fired.optLong(k, -1L);
            if (ts <= 0 || ts < cutoff) {
                expired.add(k);
            }
        }
        for (String k : expired) {
            fired.remove(k);
        }
        while (fired.length() > maxEntries) {
            String oldestKey = null;
            long oldestTs = Long.MAX_VALUE;
            Iterator<String> remaining = fired.keys();
            while (remaining.hasNext()) {
                String k = remaining.next();
                long ts = fired.optLong(k, Long.MIN_VALUE);
                if (oldestKey == null || ts < oldestTs || (ts == oldestTs && k.compareTo(oldestKey) < 0)) {
                    oldestKey = k;
                    oldestTs = ts;
                }
            }
            if (oldestKey == null) break;
            fired.remove(oldestKey);
        }
    }

    private static PendingIntent alarm(Context context, String key, JSONObject event) {
        Intent intent = new Intent(context, Reminders.class).setAction(key);
        if (event != null) {
            intent.putExtra("subject", event.optString("subject")).putExtra("time", event.optString("time"))
                    .putExtra("location", event.optString("location"));
        }
        return PendingIntent.getBroadcast(context, key.hashCode(), intent,
                PendingIntent.FLAG_IMMUTABLE | PendingIntent.FLAG_UPDATE_CURRENT);
    }

    static void schedule(Context context, JSONObject data) {
        JSONArray events = data.optJSONArray("reminders");
        JSONObject settings = data.optJSONObject("settings");
        if (events == null || settings == null) return;
        AlarmManager alarms = context.getSystemService(AlarmManager.class);
        SharedPreferences prefs = prefs(context);
        synchronized (FIRED_LOCK) {
            Set<String> scheduled = Sync.strings(prefs, "scheduled");
            long now = System.currentTimeMillis();
            JSONObject fired = loadFired(prefs, now);
            List<String> wanted = new ArrayList<>();
            long lead = settings.optLong("lead", 15) * 60_000L;
            if (settings.optBoolean("events", true)) {
                for (int i = 0; i < events.length(); i++) {
                    JSONObject event = events.optJSONObject(i);
                    String key = event.optString("key");
                    long starts = (long) (event.optDouble("starts") * 1000);
                    if (key.isEmpty() || starts <= now || fired.has(key)) continue;
                    wanted.add(key);
                    PendingIntent intent = alarm(context, key, event);
                    long at = Math.max(starts - lead, now);
                    if (Build.VERSION.SDK_INT < 31 || alarms.canScheduleExactAlarms()) alarms.setExactAndAllowWhileIdle(AlarmManager.RTC_WAKEUP, at, intent);
                    else alarms.setAndAllowWhileIdle(AlarmManager.RTC_WAKEUP, at, intent);
                }
            }
            for (String key : scheduled) {
                if (!wanted.contains(key)) alarms.cancel(alarm(context, key, null));  // Moved, deleted or switched off.
            }
            prefs.edit()
                    .putStringSet("scheduled", new java.util.HashSet<>(wanted))
                    .putString(PREF_FIRED_AT, fired.toString())
                    .remove(PREF_FIRED_LEGACY)
                    .apply();
        }
    }

    static void cancelAll(Context context) {
        AlarmManager alarms = context.getSystemService(AlarmManager.class);
        SharedPreferences prefs = prefs(context);
        synchronized (FIRED_LOCK) {
            for (String key : Sync.strings(prefs, "scheduled")) alarms.cancel(alarm(context, key, null));
            prefs.edit().clear().apply();
        }
    }

    @Override
    public void onReceive(Context context, Intent intent) {
        String key = intent.getAction();
        SharedPreferences prefs = prefs(context);
        synchronized (FIRED_LOCK) {
            long now = System.currentTimeMillis();
            JSONObject fired = loadFired(prefs, now);
            if (!recordFired(fired, key, now)) return;
            prefs.edit()
                    .putString(PREF_FIRED_AT, fired.toString())
                    .remove(PREF_FIRED_LEGACY)
                    .apply();
        }
        NotificationManager manager = context.getSystemService(NotificationManager.class);
        if (!manager.areNotificationsEnabled()) return;
        context = Language.apply(context);
        manager.createNotificationChannel(new NotificationChannel("reminders",
                context.getString(R.string.channel_reminders), NotificationManager.IMPORTANCE_HIGH));
        String location = intent.getStringExtra("location");
        String body = location == null || location.isEmpty()
                ? context.getString(R.string.reminder_body, intent.getStringExtra("time"))
                : context.getString(R.string.reminder_body_place, intent.getStringExtra("time"), location);
        manager.notify(key, 2, new Notification.Builder(context, "reminders")
                .setSmallIcon(R.drawable.ic_notification)
                .setContentTitle(intent.getStringExtra("subject"))
                .setContentText(body)
                .setCategory(Notification.CATEGORY_REMINDER)
                .setContentIntent(Sync.open(context, "/schedule?view=day", key.hashCode()))
                .setAutoCancel(true)
                .build());
    }
}
