package me.love765.goodmorning;

import android.annotation.SuppressLint;
import android.app.AlarmManager;
import android.app.PendingIntent;
import android.appwidget.AppWidgetManager;
import android.appwidget.AppWidgetProvider;
import android.content.ComponentName;
import android.content.Context;
import android.content.Intent;
import android.content.SharedPreferences;
import android.graphics.Bitmap;
import android.graphics.BitmapFactory;
import android.graphics.BitmapShader;
import android.graphics.Canvas;
import android.graphics.Color;
import android.graphics.Matrix;
import android.graphics.Paint;
import android.graphics.Shader;
import android.graphics.drawable.Icon;
import android.net.Uri;
import android.os.Bundle;
import android.os.Handler;
import android.os.HandlerThread;
import android.text.SpannableString;
import android.text.Spanned;
import android.text.format.DateFormat;
import android.text.style.StrikethroughSpan;
import android.view.View;
import android.widget.RemoteViews;

import org.json.JSONArray;
import org.json.JSONObject;

import java.io.File;
import java.time.DateTimeException;
import java.time.Instant;
import java.time.LocalDate;
import java.time.LocalDateTime;
import java.time.ZoneId;
import java.time.format.DateTimeFormatter;
import java.time.format.TextStyle;
import java.util.ArrayList;
import java.util.List;

/** Home screen widgets drawn from the last summary the app received; see {@link Sync}. */
public abstract class Widgets extends AppWidgetProvider {
    private static final String REFRESH = "me.love765.goodmorning.REFRESH";
    private static final String EDITION = "me.love765.goodmorning.EDITION";
    private static final String GENERATE = "me.love765.goodmorning.GENERATE";
    private static final String TICK = "me.love765.goodmorning.TICK";
    // Named SCHEME when it only followed the day and night switch; alarms already set still carry it.
    private static final String REDRAW = "me.love765.goodmorning.SCHEME";
    /** The account's day turned: redraw, and check for the new day's summary. */
    private static final String DAY = "me.love765.goodmorning.DAY";
    /** Alarm request codes for redraws when a tick's Undo or a refused tap's message ends. */
    static final int UNDO_ENDS = 6, NOTE_ENDS = 7;
    /** Before this hour the briefings widget opens on the morning edition, from it on the evening one. */
    private static final int EVENING = 17;
    /** Hours before this still belong to the previous day's evening, as on the website. */
    private static final int ROLLOVER = Sync.ROLLOVER.getHour();

    /** Today's events and to-dos. */
    public static class Today extends Widgets {
        @Override
        RemoteViews draw(Context context, int id) {
            return super.list(context, id, "today");
        }
    }

    /** Today's routines and to-dos to tick off: the next one when small, the whole list from about 3×3. */
    public static class Checklist extends Widgets {
        @Override
        RemoteViews draw(Context context, int id) {
            return super.checklist(context, id);
        }
    }

    /** Seven days from today. */
    public static class Week extends Widgets {
        @Override
        RemoteViews draw(Context context, int id) {
            return super.list(context, id, "week");
        }
    }

    /** The latest secretary conversation, with the composer that opens Ask. */
    public static class Chat extends Widgets {
        @Override
        RemoteViews draw(Context context, int id) {
            // As many whole reply lines as the widget's height holds, so text never stops mid-line.
            // Portrait phones report their height as the maximum; small widgets drop the title.
            Bundle size = AppWidgetManager.getInstance(context).getAppWidgetOptions(id);
            int height = size.getInt(AppWidgetManager.OPTION_APPWIDGET_MAX_HEIGHT, 180);
            boolean compact = height < 190;
            int lines = Math.max(1, Math.min(12, (height - (compact ? 150 : 176)) / 18));
            RemoteViews views = new RemoteViews(context.getPackageName(), R.layout.widget_chat);
            views.setInt(R.id.reply, "setMaxLines", lines);
            views.setViewVisibility(R.id.title, compact ? View.GONE : View.VISIBLE);
            Palette.Schemes schemes = Palette.of(context);
            card(context, views, schemes, id, p -> p.border, p -> p.paper);
            Palette.tint(views, schemes, R.id.portrait_ring, p -> p.wash);
            Palette.tint(views, schemes, R.id.bubble_border, p -> p.bubbleLine);
            Palette.tint(views, schemes, R.id.bubble_fill, p -> p.bubble);
            Palette.tint(views, schemes, R.id.field_border, p -> p.border);
            Palette.tint(views, schemes, R.id.field_fill, p -> p.surface);
            Palette.tint(views, schemes, R.id.send_circle, p -> p.ink);
            Palette.tint(views, schemes, R.id.send_icon, p -> p.surface);
            Palette.text(views, schemes, R.id.label, p -> p.muted);
            Palette.text(views, schemes, R.id.name, p -> p.ink);
            Palette.text(views, schemes, R.id.title, p -> p.ink);
            Palette.text(views, schemes, R.id.state, p -> p.accent);
            Palette.text(views, schemes, R.id.reply, p -> p.ink);
            Palette.text(views, schemes, R.id.placeholder, p -> p.muted);

            JSONObject data = Sync.cached(context);
            JSONObject secretary = data.optJSONObject("secretary");
            String name = secretary == null || secretary.optString("name").isEmpty() || secretary.isNull("name")
                    ? context.getString(R.string.chat_name_default) : secretary.optString("name");
            views.setTextViewText(R.id.label, context.getString(R.string.chat_label).toUpperCase(Language.of(context)));
            views.setTextViewText(R.id.name, name);
            portrait(context, views, secretary);
            views.setTextViewText(R.id.placeholder, context.getString(R.string.chat_placeholder, name));
            if (!Sync.linked(context)) {
                views.setTextViewText(R.id.title, "");
                views.setTextViewText(R.id.state, "");
                views.setTextViewText(R.id.reply, context.getString(R.string.widget_link));
                views.setViewVisibility(R.id.composer, View.GONE);
                views.setViewVisibility(R.id.confirm, View.GONE);
                views.setOnClickPendingIntent(R.id.root, screen(context, LinkActivity.class));
                return views;
            }
            JSONObject latest = data.optJSONObject("chat");
            JSONObject unsent = latest == null ? null : latest.optJSONObject("undelivered");
            if (unsent != null) {
                // A message that never reached the secretary stays until it is sent again, even past the
                // 15-minute fresh start: a queued one can be dropped up to a day later.
                views.setTextViewText(R.id.title, latest.optString("title"));
                views.setTextViewText(R.id.state, context.getString(R.string.chat_unsent));
                Palette.text(views, schemes, R.id.state, p -> p.error);  // Red like "Not sent" on the website.
                views.setViewVisibility(R.id.state, View.VISIBLE);
                views.setViewVisibility(R.id.confirm, View.GONE);
                views.setTextViewText(R.id.reply, context.getString(R.string.chat_unsent_reply, name, excerpt(unsent.optString("text"))));
                views.setViewVisibility(R.id.composer, View.VISIBLE);
                PendingIntent resend = PendingIntent.getActivity(context, "resend".hashCode(),
                        new Intent(context, AskActivity.class).putExtra(AskActivity.RESEND, latest.optString("id"))
                                .addFlags(Intent.FLAG_ACTIVITY_NEW_TASK),
                        PendingIntent.FLAG_IMMUTABLE | PendingIntent.FLAG_UPDATE_CURRENT);
                views.setOnClickPendingIntent(R.id.root, resend);
                views.setOnClickPendingIntent(R.id.composer, screen(context, AskActivity.class));
                return views;
            }
            JSONObject confirm = latest == null ? null : latest.optJSONObject("confirm");
            views.setViewVisibility(R.id.confirm, confirm == null ? View.GONE : View.VISIBLE);
            if (confirm != null) {
                Palette.tint(views, schemes, R.id.confirm_border, p -> p.border);
                Palette.tint(views, schemes, R.id.confirm_fill, p -> p.wash);
                Palette.text(views, schemes, R.id.confirm_text, p -> p.accent);
                views.setTextViewText(R.id.confirm_text, context.getString(R.string.chat_confirm_row, change(context, confirm)));
                views.setOnClickPendingIntent(R.id.confirm, PendingIntent.getActivity(context, "confirm".hashCode(),
                        new Intent(context, AskActivity.class).putExtra(AskActivity.CONFIRM, confirm.optInt("seq"))
                                .addFlags(Intent.FLAG_ACTIVITY_NEW_TASK),
                        PendingIntent.FLAG_IMMUTABLE | PendingIntent.FLAG_UPDATE_CURRENT));
            }
            JSONObject chat = Sync.current(context, data);
            String state = chat == null ? "" : chat.optString("state");
            String reply = chat == null ? "" : chat.optString("reply");
            views.setTextViewText(R.id.title, chat == null ? "" : chat.optString("title"));
            views.setTextViewText(R.id.state, "running".equals(state) ? context.getString(R.string.chat_working, name)
                    : "waiting".equals(state) ? context.getString(R.string.chat_waiting, name) : "");
            views.setViewVisibility(R.id.state, "running".equals(state) || "waiting".equals(state) ? View.VISIBLE : View.GONE);
            views.setTextViewText(R.id.reply, reply.isEmpty() && !"running".equals(state) ? context.getString(R.string.chat_empty, name) : reply);
            views.setViewVisibility(R.id.composer, View.VISIBLE);
            views.setOnClickPendingIntent(R.id.root, screen(context, ConversationActivity.class));
            views.setOnClickPendingIntent(R.id.composer, screen(context, AskActivity.class));
            return views;
        }
    }

    /** A change asked for from the widget, named with its one target: "Unlink Pixel 8". */
    static String change(Context context, JSONObject confirm) {
        String name = confirm.optString("name");
        switch (confirm.optString("setting")) {
            case "language": return context.getString(R.string.confirm_language, name);
            case "device_notifications_off": return context.getString(R.string.confirm_notifications_off, name);
            default: return context.getString(R.string.confirm_unlink, name);
        }
    }

    /** The words of a message quoted inside a sentence, which adds its own full stop after the quote. */
    static String excerpt(String text) {
        return text.trim().replaceAll("[.。!！?？…\\s]+$", "");
    }

    /** Just the secretary's portrait, with a dot while a reply runs or waits; opens the latest conversation. */
    public static class Portrait extends Widgets {
        @Override
        RemoteViews draw(Context context, int id) {
            RemoteViews views = new RemoteViews(context.getPackageName(), R.layout.widget_portrait);
            Palette.Schemes schemes = Palette.of(context);
            Palette.tint(views, schemes, R.id.portrait_ring, p -> p.wash);
            Palette.tint(views, schemes, R.id.dot_ring, p -> p.surface);
            Palette.tint(views, schemes, R.id.dot_fill, p -> p.accent);

            JSONObject data = Sync.cached(context);
            JSONObject secretary = data.optJSONObject("secretary");
            String name = secretary == null || secretary.optString("name").isEmpty() || secretary.isNull("name")
                    ? context.getString(R.string.chat_name_default) : secretary.optString("name");
            portrait(context, views, secretary);
            if (!Sync.linked(context)) {
                views.setViewVisibility(R.id.dot, View.GONE);
                views.setContentDescription(R.id.root, context.getString(R.string.widget_link));
                views.setOnClickPendingIntent(R.id.root, screen(context, LinkActivity.class));
                return views;
            }
            JSONObject chat = Sync.current(context, data);
            String state = chat == null ? "" : chat.optString("state");
            boolean busy = "running".equals(state) || "waiting".equals(state);
            views.setViewVisibility(R.id.dot, busy ? View.VISIBLE : View.GONE);
            views.setContentDescription(R.id.root, "running".equals(state) ? context.getString(R.string.chat_working, name)
                    : "waiting".equals(state) ? context.getString(R.string.chat_waiting, name)
                    : context.getString(R.string.portrait_open, name));
            views.setOnClickPendingIntent(R.id.root, screen(context, ConversationActivity.class));
            return views;
        }
    }


    /** Today's morning or evening briefing, switched in the widget. */
    public static class Briefing extends Widgets {
        @Override
        RemoteViews draw(Context context, int id) {
            return briefing(context, id, edition(context, id), false);
        }
    }

    /** The news sections of today's morning briefing. */
    public static class News extends Widgets {
        @Override
        RemoteViews draw(Context context, int id) {
            return briefing(context, id, "gm", true);
        }
    }

    /** Temperature, rain and air headlines side by side. */
    public static class Weather extends Widgets {
        @Override
        RemoteViews draw(Context context, int id) {
            return weather(context, id, null, false, size(context, id));
        }
    }

    /** The three weather tiles with their hourly charts. */
    public static class WeatherFull extends Widgets {
        @Override
        RemoteViews draw(Context context, int id) {
            return weather(context, id, null, true, size(context, id));
        }
    }

    public static class Temperature extends Widgets {
        @Override
        RemoteViews draw(Context context, int id) {
            return weather(context, id, WeatherChart.Kind.TEMPERATURE, true, size(context, id));
        }
    }

    public static class Rain extends Widgets {
        @Override
        RemoteViews draw(Context context, int id) {
            return weather(context, id, WeatherChart.Kind.RAIN, true, size(context, id));
        }
    }

    public static class Air extends Widgets {
        @Override
        RemoteViews draw(Context context, int id) {
            return weather(context, id, WeatherChart.Kind.AIR, true, size(context, id));
        }
    }

    /** The newest quick note as a sticky note, with up to five earlier notes peeking out behind it. */
    public static class QuickNote extends Widgets {
        private static final int[][] TABS = {
                {R.id.tab1, R.id.tab1_fill, R.id.tab1_title, R.id.tab1_time}, {R.id.tab2, R.id.tab2_fill, R.id.tab2_title, R.id.tab2_time},
                {R.id.tab3, R.id.tab3_fill, R.id.tab3_title, R.id.tab3_time}, {R.id.tab4, R.id.tab4_fill, R.id.tab4_title, R.id.tab4_time},
                {R.id.tab5, R.id.tab5_fill, R.id.tab5_title, R.id.tab5_time}};

        @Override
        RemoteViews draw(Context context, int id) {
            boolean pixel = Palette.pixel(context);
            RemoteViews views = new RemoteViews(context.getPackageName(), pixel ? R.layout.widget_note_pixel : R.layout.widget_note);
            Palette.Schemes schemes = Palette.of(context);
            views.setImageViewResource(R.id.note_fill, pixel ? R.drawable.note_square : R.drawable.note_paper);
            views.setImageViewResource(R.id.note_shadow, pixel ? R.drawable.note_square : R.drawable.note_shadow);
            views.setImageViewResource(R.id.tape, pixel ? R.drawable.note_tape_pixel : R.drawable.note_tape);
            if (pixel) {
                Palette.tint(views, schemes, R.id.note_shadow, p -> p.border);
                for (int shape : new int[] {R.id.add_fill, R.id.chip_fill, R.id.sort_fill}) views.setImageViewResource(shape, R.drawable.note_square);
            }
            Palette.tint(views, schemes, R.id.note_fill, p -> p.note);
            Palette.tint(views, schemes, R.id.tape, p -> p.tape);
            views.setInt(R.id.tape, "setImageAlpha", 210);
            Palette.tint(views, schemes, R.id.add_fill, p -> p.ink);
            Palette.tint(views, schemes, R.id.add_icon, p -> p.note);
            Palette.tint(views, schemes, R.id.chip_fill, p -> p.surface);
            Palette.tint(views, schemes, R.id.sort_fill, p -> p.ink);
            Palette.text(views, schemes, R.id.sort_text, p -> p.note);
            Palette.text(views, schemes, R.id.label, p -> p.muted);
            views.setContentDescription(R.id.add, context.getString(R.string.note_new));
            views.setOnClickPendingIntent(R.id.add, NoteActivity.fresh(context));
            portrait(context, views, Sync.cached(context).optJSONObject("secretary"));

            // Each earlier title takes 24dp; the front note keeps room for at least three lines.
            int height = AppWidgetManager.getInstance(context).getAppWidgetOptions(id).getInt(AppWidgetManager.OPTION_APPWIDGET_MAX_HEIGHT, 280);
            int fit = Math.max(0, Math.min(TABS.length, (height - 200) / 24));
            List<Notes.Note> notes = Notes.visible(context);
            boolean stacked = fit > 0 && notes.size() > 1;
            views.setViewVisibility(R.id.tabs, stacked ? View.VISIBLE : View.GONE);
            views.setViewVisibility(R.id.tape, stacked ? View.GONE : View.VISIBLE);  // It would cover the nearest title.
            for (int i = 0; i < TABS.length; i++) {
                int[] tab = TABS[i];
                Notes.Note earlier = i + 1 < notes.size() && i < fit ? notes.get(i + 1) : null;
                views.setViewVisibility(tab[0], earlier == null ? View.GONE : View.VISIBLE);
                if (earlier == null) continue;
                views.setImageViewResource(tab[1], pixel ? R.drawable.note_square : R.drawable.note_tab);
                Palette.tint(views, schemes, tab[1], i % 2 == 0 ? (p -> p.noteBehind) : (p -> p.noteBack));
                Palette.text(views, schemes, tab[2], p -> p.ink);
                Palette.text(views, schemes, tab[3], p -> p.muted);
                views.setTextViewText(tab[2], earlier.text.split("\n", 2)[0]);
                views.setTextViewText(tab[3], Notes.shortWhen(context, earlier.created));
                views.setOnClickPendingIntent(tab[0], NoteActivity.open(context, earlier.id));
            }
            Notes.Note front = notes.isEmpty() ? null : notes.get(0);
            String label = front == null ? context.getString(R.string.note_label) : Notes.when(context, front.created);
            views.setTextViewText(R.id.label, label.toUpperCase(Language.of(context)));
            views.setTextViewText(R.id.text, front == null ? context.getString(R.string.note_empty) : front.text);
            Palette.text(views, schemes, R.id.text, front == null ? (p -> p.muted) : (p -> p.ink));
            views.setInt(R.id.text, "setMaxLines", Math.max(2, (height - fit * 24 - 150) / 22));
            views.setViewVisibility(R.id.status, front == null ? View.GONE : View.VISIBLE);
            views.setOnClickPendingIntent(R.id.note, front == null ? NoteActivity.fresh(context) : NoteActivity.open(context, front.id));
            if (front != null) {
                views.setTextViewText(R.id.chip_text, Notes.status(context, front));
                boolean needed = "question".equals(front.state) && front.sent;
                Palette.text(views, schemes, R.id.chip_text, needed ? (p -> p.accent) : (p -> p.muted));
            }
            int pending = Notes.pending(context);
            boolean sort = Sync.linked(context) && pending > 0;
            views.setViewVisibility(R.id.sort, sort ? View.VISIBLE : View.GONE);
            if (sort) {
                views.setTextViewText(R.id.sort_text, context.getResources().getQuantityString(R.plurals.note_sort, pending, pending, Notes.name(context, false)));
                views.setOnClickPendingIntent(R.id.sort, NoteActivity.sort(context));
            }
            return views;
        }
    }

    abstract RemoteViews draw(Context context, int id);

    @Override
    public void onUpdate(Context context, AppWidgetManager manager, int[] ids) {
        for (int id : ids) manager.updateAppWidget(id, draw(Language.apply(context), id));
        manager.notifyAppWidgetViewDataChanged(ids, R.id.list);
        schemeSwitch(context);
        conversationTimeout(context);
        dayTurns(context);
    }

    @Override
    public void onAppWidgetOptionsChanged(Context context, AppWidgetManager manager, int id, Bundle options) {
        manager.updateAppWidget(id, draw(Language.apply(context), id));  // Resized: fit the content again.
    }

    @Override
    public void onReceive(Context context, Intent intent) {
        super.onReceive(context, intent);
        String action = intent.getAction();
        if (EDITION.equals(action)) {
            int id = intent.getIntExtra(AppWidgetManager.EXTRA_APPWIDGET_ID, 0);
            choose(context, id, intent.getStringExtra("edition"));
            AppWidgetManager manager = AppWidgetManager.getInstance(context);
            manager.updateAppWidget(id, draw(Language.apply(context), id));
            manager.notifyAppWidgetViewDataChanged(id, R.id.list);
            return;
        }
        Context app = context.getApplicationContext();
        if (REDRAW.equals(action) || DAY.equals(action)) {
            PendingResult pending = goAsync();
            Background.HANDLER.post(() -> {
                try {
                    updateAll(app);
                    if (DAY.equals(action)) Sync.check(app, Jobs.DAY);
                } finally {
                    pending.finish();
                }
            });
            return;
        }
        if (TICK.equals(action) && intent.hasExtra("id")) {
            // Saved and redrawn before the broadcast ends; then sent at once, and by the job (Ticks.arm) if the
            // process ends first, so the broadcast never waits for the network.
            PendingResult pending = goAsync();
            Background.HANDLER.post(() -> {
                try {
                    boolean undo = intent.getBooleanExtra("undo", false);
                    Ticks.tap(app, intent.getStringExtra("id"), intent.getStringExtra("date"), undo);
                    updateAll(app);
                    // RemoteViews can't time anything: redraw in the settled order once the Undo ends.
                    if (!undo) redrawAt(app, System.currentTimeMillis() + Ticks.UNDO + 200, UNDO_ENDS);
                } finally {
                    pending.finish();
                }
                new Thread(() -> Ticks.send(app)).start();
            });
            return;
        }
        if (!REFRESH.equals(action) && !GENERATE.equals(action)) return;
        PendingResult pending = goAsync();
        new Thread(() -> {
            try {
                if (GENERATE.equals(action)) Sync.generate(context.getApplicationContext(), intent.getStringExtra("edition"));
                else Sync.run(context.getApplicationContext());
            } finally {
                pending.finish();
            }
        }).start();
    }

    /** Redraws every widget of every kind, for example after a new summary. */
    static void updateAll(Context context) {
        AppWidgetManager manager = AppWidgetManager.getInstance(context);
        for (Widgets kind : new Widgets[] {new Today(), new Checklist(), new Week(), new Chat(), new Portrait(), new Briefing(), new News(),
                new Weather(), new WeatherFull(), new Temperature(), new Rain(), new Air(), new QuickNote()}) {
            int[] ids = manager.getAppWidgetIds(new ComponentName(context, kind.getClass()));
            if (ids.length > 0) kind.onUpdate(context, manager, ids);
        }
    }

    /**
     * Redraws the widgets at the next switch between the day and night schemes, within the ten minutes
     * Android allows an inexact alarm. It does not wake the phone: while the screen is off it waits until
     * the widgets can be seen again.
     */
    private static void schemeSwitch(Context context) {
        LocalDateTime now = LocalDateTime.now();
        LocalDateTime at = now.toLocalDate().atTime(Palette.DAY_STARTS, 0);
        if (!at.isAfter(now)) at = now.toLocalDate().atTime(Palette.NIGHT_STARTS, 0);
        if (!at.isAfter(now)) at = now.toLocalDate().plusDays(1).atTime(Palette.DAY_STARTS, 0);
        // Any provider can redraw them all.
        PendingIntent intent = PendingIntent.getBroadcast(context, 0, new Intent(context, Today.class).setAction(REDRAW),
                PendingIntent.FLAG_IMMUTABLE | PendingIntent.FLAG_UPDATE_CURRENT);
        context.getSystemService(AlarmManager.class).setWindow(AlarmManager.RTC,
                at.atZone(ZoneId.systemDefault()).toInstant().toEpochMilli(), 10 * 60_000, intent);
    }

    /** Redraws the chat widgets when their conversation would open fresh, so a settled one gives way on time. */
    private static void conversationTimeout(Context context) {
        PendingIntent intent = PendingIntent.getBroadcast(context, 1, new Intent(context, Today.class).setAction(REDRAW),
                PendingIntent.FLAG_IMMUTABLE | PendingIntent.FLAG_UPDATE_CURRENT);
        long at = Sync.freshAt(context, Sync.cached(context));
        AlarmManager alarms = context.getSystemService(AlarmManager.class);
        if (at == Long.MAX_VALUE || at <= System.currentTimeMillis()) alarms.cancel(intent);
        else alarms.setWindow(AlarmManager.RTC, at, 60_000, intent);
    }

    /**
     * Redraws the widgets when the account's day turns at 04:00 on its own wall clock, so they move on to the
     * cached next day; the time follows the server's clock, and the alarm the phone's.
     */
    private static void dayTurns(Context context) {
        JSONObject schedule = Sync.cached(context).optJSONObject("schedule");
        ZoneId zone;
        try {
            zone = ZoneId.of(schedule == null ? "" : schedule.optString("timezone"));
        } catch (DateTimeException unknown) {
            zone = ZoneId.systemDefault();
        }
        Instant now = Sync.clock(context);
        long at = LocalDate.parse(Sync.date(now, zone)).plusDays(1).atTime(Sync.ROLLOVER).atZone(zone).toInstant().toEpochMilli()
                - (now.toEpochMilli() - System.currentTimeMillis());
        PendingIntent intent = PendingIntent.getBroadcast(context, 2, new Intent(context, Today.class).setAction(DAY),
                PendingIntent.FLAG_IMMUTABLE | PendingIntent.FLAG_UPDATE_CURRENT);
        context.getSystemService(AlarmManager.class).setWindow(AlarmManager.RTC, at, 10 * 60_000, intent);
    }

    /** Widget work off the main thread, in order: cache reads and redraws. Started on first use. */
    private static final class Background {
        static final Handler HANDLER = start();

        private static Handler start() {
            HandlerThread thread = new HandlerThread("widgets");
            thread.start();
            return new Handler(thread.getLooper());
        }
    }

    /**
     * Redraws every widget at that time: soon from this process, and by an alarm in case Android ends the
     * process first (it may then come a little late). The request code keeps one alarm per reason.
     */
    static void redrawAt(Context context, long at, int request) {
        Context app = context.getApplicationContext();
        Background.HANDLER.postDelayed(() -> updateAll(app), Math.max(0, at - System.currentTimeMillis()));
        PendingIntent intent = PendingIntent.getBroadcast(app, request, new Intent(app, Today.class).setAction(REDRAW),
                PendingIntent.FLAG_IMMUTABLE | PendingIntent.FLAG_UPDATE_CURRENT);
        app.getSystemService(AlarmManager.class).set(AlarmManager.RTC, at, intent);
    }

    private static SharedPreferences choices(Context context) {
        return context.getSharedPreferences("widgets", Context.MODE_PRIVATE);
    }

    /** Morning or evening by the clock; a choice in the widget holds until the clock passes the next switch. */
    static String edition(Context context, int id) {
        SharedPreferences prefs = choices(context);
        String chosen = prefs.getString("edition" + id, null);
        String period = period(LocalDateTime.now());
        return chosen != null && prefs.getString("period" + id, "").equals(period) ? chosen : period.endsWith("pm") ? "gn" : "gm";
    }

    private static void choose(Context context, int id, String edition) {
        choices(context).edit().putString("edition" + id, "gn".equals(edition) ? "gn" : "gm").putString("period" + id, period(LocalDateTime.now())).apply();
    }

    /** The briefing day and its half: from 17:00 until 04:00 the next morning is that day's "pm". */
    static String period(LocalDateTime now) {
        int hour = now.getHour();
        LocalDate day = hour < ROLLOVER ? now.toLocalDate().minusDays(1) : now.toLocalDate();
        return day + (hour >= EVENING || hour < ROLLOVER ? "pm" : "am");
    }

    /** A broadcast to this widget's provider; the data keeps each widget's and edition's intents apart. */
    private PendingIntent action(Context context, String action, int id, String edition) {
        Intent intent = new Intent(context, getClass()).setAction(action).setData(Uri.parse("widget:" + id + "/" + edition))
                .putExtra(AppWidgetManager.EXTRA_APPWIDGET_ID, id).putExtra("edition", edition);
        return PendingIntent.getBroadcast(context, id, intent, PendingIntent.FLAG_IMMUTABLE);
    }

    private static PendingIntent screen(Context context, Class<?> activity) {
        return PendingIntent.getActivity(context, activity.getName().hashCode(),
                new Intent(context, activity).addFlags(Intent.FLAG_ACTIVITY_NEW_TASK), PendingIntent.FLAG_IMMUTABLE);
    }

    /** The rounded card with its 1dp border, both in this phone's colors, over the scheme's scenery where it has some. */
    @SuppressLint("NewApi")  // schemes.dark is null only on Android 12 and newer; see Palette.of().
    static void card(Context context, RemoteViews views, Palette.Schemes schemes, int id, Palette.Pick border, Palette.Pick fill) {
        Palette.tint(views, schemes, R.id.card_border, border);
        boolean scenery = (!Boolean.TRUE.equals(schemes.dark) && schemes.day.scene != 0) || (!Boolean.FALSE.equals(schemes.dark) && schemes.night.scene != 0);
        if (!scenery) {
            Palette.tint(views, schemes, R.id.card_fill, fill);
            return;
        }
        int[] size = size(context, id);
        // A widget redraw reapplies to the same view, so drop the flat color a previous scheme left on the image.
        views.setInt(R.id.card_fill, "setColorFilter", Color.TRANSPARENT);
        if (schemes.dark == null) {
            views.setIcon(R.id.card_fill, "setImageIcon", Icon.createWithBitmap(scene(context, schemes.day, fill, size)),
                    Icon.createWithBitmap(scene(context, schemes.night, fill, size)));
        } else {
            views.setImageViewBitmap(R.id.card_fill, scene(context, schemes.now(), fill, size));
        }
    }

    /**
     * The scheme's scenery at full strength, as the website's page background, or the card's fill on flat schemes,
     * with the card's rounded corners. Rows carry their own see-through cards over the scenery (round_glass).
     */
    private static Bitmap scene(Context context, Palette palette, Palette.Pick fill, int[] size) {
        float density = context.getResources().getDisplayMetrics().density, scale = Math.min(density, 2f);
        int width = Math.round((size[0] - 2) * scale), height = Math.round((size[1] - 2) * scale);  // Inside the 1dp border.
        Bitmap content = Bitmap.createBitmap(width, height, Bitmap.Config.ARGB_8888);
        Canvas canvas = new Canvas(content);
        if (palette.scene == 0) canvas.drawColor(fill.from(palette));
        else {
            // The scene covers the card and shows its own part of its height, as the website anchors it.
            Bitmap art = BitmapFactory.decodeResource(context.getResources(), palette.scene);
            float zoom = Math.max((float) width / art.getWidth(), (float) height / art.getHeight());
            Matrix place = new Matrix();
            place.setScale(zoom, zoom);
            place.postTranslate((width - art.getWidth() * zoom) / 2, (height - art.getHeight() * zoom) * palette.sceneAt);
            canvas.drawBitmap(art, place, new Paint(Paint.FILTER_BITMAP_FLAG));
            art.recycle();
        }
        Bitmap card = Bitmap.createBitmap(width, height, Bitmap.Config.ARGB_8888);
        Paint paint = new Paint(Paint.ANTI_ALIAS_FLAG);
        paint.setShader(new BitmapShader(content, Shader.TileMode.CLAMP, Shader.TileMode.CLAMP));
        float radius = (context.getResources().getDimension(R.dimen.widget_radius) / density - 1) * scale;
        new Canvas(card).drawRoundRect(0, 0, width, height, radius, radius, paint);
        content.recycle();
        return card;
    }

    /** The account's portrait: a built-in secretary, or the uploaded one once the app has it. */
    private static void portrait(Context context, RemoteViews views, JSONObject secretary) {
        String avatar = secretary == null ? "f1" : secretary.optString("avatar", "f1");
        File custom = new File(context.getFilesDir(), "portrait.png");
        if ("custom".equals(avatar) && custom.exists()) {
            Bitmap image = BitmapFactory.decodeFile(custom.getPath());
            if (image != null) {
                views.setImageViewBitmap(R.id.portrait, image);
                return;
            }
        }
        int resource = "f2".equals(avatar) ? R.drawable.portrait_f2 : "m1".equals(avatar) ? R.drawable.portrait_m1
                : "m2".equals(avatar) ? R.drawable.portrait_m2 : R.drawable.portrait_f1;
        views.setImageViewResource(R.id.portrait, resource);
    }

    static String day(Context context, String date, String skeleton) {
        String pattern = DateFormat.getBestDateTimePattern(Language.of(context), skeleton);
        return LocalDate.parse(date).format(DateTimeFormatter.ofPattern(pattern, Language.of(context)));
    }

    RemoteViews list(Context context, int id, String kind) {
        boolean today = "today".equals(kind);
        RemoteViews views = new RemoteViews(context.getPackageName(), today ? R.layout.widget_today : R.layout.widget_week);
        Palette.Schemes schemes = Palette.of(context);
        card(context, views, schemes, id, p -> p.line, p -> p.surface);
        Palette.tint(views, schemes, R.id.rule, p -> p.line);
        Palette.tint(views, schemes, R.id.refresh, p -> p.muted);
        Palette.text(views, schemes, R.id.label, p -> p.muted);
        Palette.text(views, schemes, R.id.title, p -> p.ink);
        Palette.text(views, schemes, R.id.empty_text, p -> p.muted);
        Palette.text(views, schemes, R.id.link_text, p -> p.ink);
        Palette.tint(views, schemes, R.id.empty_fill, p -> p.surface);
        Palette.tint(views, schemes, R.id.link_fill, p -> p.surface);
        views.setContentDescription(R.id.refresh, context.getString(R.string.widget_refresh));

        JSONObject data = Sync.cached(context);
        JSONObject schedule = data.optJSONObject("schedule");
        JSONArray days = schedule == null ? null : schedule.optJSONArray("days");
        views.setTextViewText(R.id.label, context.getString(today ? R.string.widget_label_today : R.string.widget_label_week)
                .toUpperCase(Language.of(context)));
        String title = context.getString(today ? R.string.widget_today_name : R.string.widget_week_name);
        JSONObject shown = today ? Sync.today(data, Sync.clock(context)) : days == null ? null : days.optJSONObject(0);
        if (shown != null) {
            String first = shown.optString("date");
            title = today ? day(context, first, "EEEEMMMMd")
                    : context.getString(R.string.widget_week_range, day(context, first, "MMMd"), day(context, days.optJSONObject(days.length() - 1).optString("date"), "MMMd"));
        }
        views.setTextViewText(R.id.title, title);
        boolean linked = Sync.linked(context);
        views.setViewVisibility(R.id.list, linked ? View.VISIBLE : View.GONE);
        views.setViewVisibility(R.id.refresh, linked ? View.VISIBLE : View.GONE);
        views.setViewVisibility(R.id.link, linked ? View.GONE : View.VISIBLE);
        views.setTextViewText(R.id.link_text, context.getString(R.string.widget_link));
        if (!linked) {
            views.setOnClickPendingIntent(R.id.root, screen(context, LinkActivity.class));
            return views;
        }
        Intent service = new Intent(context, ListService.class).putExtra("kind", kind)
                .putExtra(AppWidgetManager.EXTRA_APPWIDGET_ID, id);
        service.setData(Uri.parse(service.toUri(Intent.URI_INTENT_SCHEME)));  // One adapter per widget.
        views.setRemoteAdapter(R.id.list, service);
        views.setTextViewText(R.id.empty_text, context.getString(schedule == null ? R.string.widget_loading
                : today ? R.string.widget_empty_today : R.string.widget_empty_week));
        views.setEmptyView(R.id.list, R.id.empty);
        String page = today ? "/schedule?view=day" : "/schedule";
        views.setOnClickPendingIntent(R.id.title, Sync.open(context, page, 3000 + id));
        // Rows fill in their own page, and Today's to-dos their tick; the template must stay mutable for that.
        Intent template = new Intent(context, today ? RowActivity.class : Launcher.class).addFlags(Intent.FLAG_ACTIVITY_NEW_TASK);
        views.setPendingIntentTemplate(R.id.list, PendingIntent.getActivity(context, 4000 + id, template,
                PendingIntent.FLAG_MUTABLE | PendingIntent.FLAG_UPDATE_CURRENT));
        Intent refresh = new Intent(context, getClass()).setAction(REFRESH);
        views.setOnClickPendingIntent(R.id.refresh, PendingIntent.getBroadcast(context, 5000 + id, refresh, PendingIntent.FLAG_IMMUTABLE));
        return views;
    }

    /**
     * The Today widget: a progress bar over today's checklist. Large, the whole list scrolls, with Undo in the
     * header and a line for a refused or waiting tick; small, the next row alone with a footer for them.
     */
    RemoteViews checklist(Context context, int id) {
        int[] size = size(context, id);
        boolean small = size[0] < 200 || size[1] < 230;
        boolean pixel = Palette.pixel(context);
        RemoteViews views = new RemoteViews(context.getPackageName(), small ? R.layout.widget_checklist_small : R.layout.widget_checklist);
        Palette.Schemes schemes = Palette.of(context);
        card(context, views, schemes, id, p -> p.line, p -> p.surface);
        Palette.text(views, schemes, R.id.label, p -> p.muted);
        Palette.text(views, schemes, R.id.title, p -> p.ink);
        Palette.text(views, schemes, R.id.message_title, p -> p.ink);
        Palette.text(views, schemes, R.id.message_text, p -> p.muted);
        Palette.tint(views, schemes, R.id.message_fill, p -> p.surface);
        Palette.tint(views, schemes, R.id.note_fill, p -> p.surface);
        Palette.tint(views, schemes, R.id.undo_fill, p -> p.accent);
        Palette.text(views, schemes, R.id.undo_text, p -> p.surface);
        if (pixel) {
            for (int shape : new int[] {R.id.message_fill, R.id.note_fill, R.id.undo_fill}) views.setImageViewResource(shape, R.drawable.note_square);
        }
        views.setTextViewText(R.id.undo_text, context.getString(R.string.checklist_undo));
        views.setViewVisibility(R.id.undo, View.GONE);
        views.setViewVisibility(R.id.bar, View.GONE);
        String label = context.getString(R.string.widget_label_today);
        views.setTextViewText(R.id.label, label.toUpperCase(Language.of(context)));
        views.setTextViewText(R.id.title, context.getString(R.string.widget_checklist_name));
        if (!Sync.linked(context)) {
            checklistMessage(views, small, "", context.getString(R.string.widget_link));
            views.setOnClickPendingIntent(R.id.root, screen(context, LinkActivity.class));
            return views;
        }
        views.setOnClickPendingIntent(R.id.root, Sync.open(context, "/schedule?view=day", 3000 + id));
        JSONObject day = Sync.today(Sync.cached(context), Sync.clock(context));
        if (day == null) {
            checklistMessage(views, small, "", context.getString(R.string.widget_loading));
            return views;
        }
        String date = day.optString("date");
        JSONObject state = Ticks.load(context);
        long now = System.currentTimeMillis();
        Ticks.Checklist list = Ticks.checklist(day, state, now);
        boolean empty = list.open.isEmpty() && list.done.isEmpty();
        if (!small) views.setTextViewText(R.id.label, (label + " · " + day(context, date, "EEEMMMd")).toUpperCase(Language.of(context)));
        views.setTextViewText(R.id.title, empty || list.total == 0 ? (small ? day(context, date, "EEEMMMd") : context.getString(R.string.checklist_empty_title))
                : list.finished == list.total ? context.getString(small ? R.string.checklist_all_done_short : R.string.checklist_all_done)
                : small ? context.getString(R.string.checklist_progress_short, list.finished, list.total)
                : context.getString(R.string.checklist_progress, list.finished, list.total));
        if (list.total > 0) bar(context, views, schemes, list.finished, list.total, size[0] - (small ? 28 : 32));

        JSONObject undo = Ticks.undo(state, now);
        String undoing = undo == null ? "" : undo.optString("key");
        if (undo != null) {
            int split = undoing.lastIndexOf('|');
            Intent again = new Intent(context, Checklist.class).setAction(TICK).setData(Uri.parse("widget:" + id + "/undo"))
                    .putExtra("id", undoing.substring(0, split)).putExtra("date", undoing.substring(split + 1)).putExtra("undo", true);
            views.setViewVisibility(R.id.undo, View.VISIBLE);
            views.setOnClickPendingIntent(R.id.undo, PendingIntent.getBroadcast(context, 8000 + id, again,
                    PendingIntent.FLAG_IMMUTABLE | PendingIntent.FLAG_UPDATE_CURRENT));
        }
        // The 2×2 shows the row beside its message, so the message leaves out the title.
        String refusal = Ticks.note(state, now, date, !small);
        boolean offline = Ticks.offline(state);
        if (small) {
            JSONObject next = list.open.isEmpty() ? null : list.open.get(0);
            views.setViewVisibility(R.id.row, next == null ? View.GONE : View.VISIBLE);
            if (next == null) {
                checklistMessage(views, true, "", context.getString(empty ? R.string.widget_empty_today : R.string.checklist_all_done_short));
            } else {
                views.setViewVisibility(R.id.message, View.GONE);
                if (pixel) views.setImageViewResource(R.id.card_row, R.drawable.note_square);
                Palette.tint(views, schemes, R.id.card_row, p -> p.surface);
                checkRow(context, views, schemes, next, pixel, R.id.row_title);
                Intent tick = new Intent(context, Checklist.class).setAction(TICK).setData(Uri.parse("widget:" + id + "/tick"))
                        .putExtra("id", next.optString("id")).putExtra("date", date);
                views.setOnClickPendingIntent(R.id.row, PendingIntent.getBroadcast(context, 9000 + id, tick,
                        PendingIntent.FLAG_IMMUTABLE | PendingIntent.FLAG_UPDATE_CURRENT));
            }
            // Any tap still waiting says so, also after its Undo ends; a confirmed one says Saved while its Undo shows.
            String status = !refusal.isEmpty() ? refusal : Ticks.pending(state) ? context.getString(R.string.checklist_waiting)
                    : undo != null ? context.getString(R.string.checklist_saved) : "";
            views.setViewVisibility(R.id.note, status.isEmpty() ? View.INVISIBLE : View.VISIBLE);
            views.setTextViewText(R.id.note_text, status);
            if (refusal.isEmpty()) Palette.text(views, schemes, R.id.note_text, p -> p.muted);
            else Palette.pair(views, schemes, R.id.note_text, "setTextColor", 0xFFB3261E, 0xFFF2B8B5);
            return views;
        }
        String note = !refusal.isEmpty() ? refusal : offline ? context.getString(R.string.checklist_offline) : "";
        views.setViewVisibility(R.id.note, note.isEmpty() ? View.GONE : View.VISIBLE);
        views.setViewVisibility(R.id.note_mark, refusal.isEmpty() ? View.GONE : View.VISIBLE);
        Palette.pair(views, schemes, R.id.note_mark, "setColorFilter", 0xFFB3261E, 0xFFF2B8B5);
        Palette.text(views, schemes, R.id.note_text, p -> p.ink);
        views.setTextViewText(R.id.note_text, note);
        Intent service = new Intent(context, ListService.class).putExtra("kind", "checklist")
                .putExtra(AppWidgetManager.EXTRA_APPWIDGET_ID, id);
        service.setData(Uri.parse(service.toUri(Intent.URI_INTENT_SCHEME)));  // One adapter per widget.
        views.setRemoteAdapter(R.id.list, service);
        views.setViewVisibility(R.id.message_title, View.GONE);
        views.setTextViewText(R.id.message_text, context.getString(R.string.checklist_empty));
        views.setEmptyView(R.id.list, R.id.message);
        // Rows fill in their own to-do; the template must stay mutable for that.
        views.setPendingIntentTemplate(R.id.list, PendingIntent.getBroadcast(context, 4000 + id,
                new Intent(context, Checklist.class).setAction(TICK), PendingIntent.FLAG_MUTABLE | PendingIntent.FLAG_UPDATE_CURRENT));
        return views;
    }

    /** A message in place of the list or the next row; small widgets show only its text. */
    private static void checklistMessage(RemoteViews views, boolean small, String title, String text) {
        views.setViewVisibility(R.id.message, View.VISIBLE);
        views.setViewVisibility(small ? R.id.row : R.id.list, View.GONE);
        views.setViewVisibility(R.id.note, small ? View.INVISIBLE : View.GONE);
        views.setViewVisibility(R.id.message_title, title.isEmpty() ? View.GONE : View.VISIBLE);
        views.setTextViewText(R.id.message_title, title);
        views.setTextViewText(R.id.message_text, text);
    }

    /** A square tick box, as on the website: an outline when open, filled with a ✓ when done; hard corners in Pixel style. */
    /** A Today row's box, title and spoken action, in the 2×2 widget and in the large list alike. */
    static void checkRow(Context context, RemoteViews row, Palette.Schemes schemes, JSONObject task, boolean pixel, int title) {
        boolean done = task.optBoolean("done");
        box(row, schemes, done, pixel);
        row.setTextViewText(title, struck(task.optString("text"), done));
        // Done rows fade, as on the website; RemoteViews can't set a view's alpha everywhere, so their text mutes.
        Palette.text(row, schemes, title, done ? (p -> p.muted) : (p -> p.ink));
        row.setContentDescription(R.id.row, context.getString(done ? R.string.widget_tick_open : R.string.widget_tick_done, task.optString("text")));
    }

    /** A to-do's title, struck through once done. */
    static CharSequence struck(String text, boolean done) {
        SpannableString shown = new SpannableString(text);
        if (done) shown.setSpan(new StrikethroughSpan(), 0, shown.length(), Spanned.SPAN_EXCLUSIVE_EXCLUSIVE);
        return shown;
    }

    static void box(RemoteViews row, Palette.Schemes schemes, boolean done, boolean pixel) {
        row.setImageViewResource(R.id.box_line, pixel ? R.drawable.check_box_pixel : R.drawable.check_box);
        row.setImageViewResource(R.id.box_fill, pixel ? R.drawable.note_square : R.drawable.check_fill);
        Palette.tint(row, schemes, R.id.box_line, p -> p.accent);
        Palette.tint(row, schemes, R.id.box_fill, p -> p.accent);
        Palette.tint(row, schemes, R.id.box_check, p -> p.surface);
        row.setViewVisibility(R.id.box_fill, done ? View.VISIBLE : View.GONE);
        row.setViewVisibility(R.id.box_check, done ? View.VISIBLE : View.GONE);
    }

    /** A row's time of day as it leads the second line: the clock time, or the part of day in words. */
    static String time(Context context, JSONObject task) {
        String time = Ticks.timeOfDay(task.optString("time_of_day"));
        switch (time) {
            case "morning": return context.getString(R.string.time_morning);
            case "afternoon": return context.getString(R.string.time_afternoon);
            case "evening": return context.getString(R.string.time_evening);
            default: return time;
        }
    }

    /** A row's second line: a routine's repeat or a to-do's project, then its Partial, Blocked or Optional tag. */
    static String meta(Context context, JSONObject task) {
        List<String> parts = new ArrayList<>();
        String first = "routine".equals(task.optString("kind")) ? task.optString("cadence") : task.optString("project");
        if (!first.isEmpty()) parts.add(first);
        String status = task.optString("status");
        if ("partial".equals(status)) parts.add(context.getString(R.string.checklist_partial));
        if ("blocked".equals(status)) parts.add(context.getString(R.string.checklist_blocked));
        if (task.optBoolean("optional")) parts.add(context.getString(R.string.checklist_optional));
        return String.join(" · ", parts);
    }

    /** The progress bar in the day and night colors, drawn because RemoteViews can't size a fill. */
    @SuppressLint("NewApi")  // schemes.dark is null only on Android 12 and newer; see Palette.of().
    private static void bar(Context context, RemoteViews views, Palette.Schemes schemes, int done, int total, int width) {
        views.setViewVisibility(R.id.bar, View.VISIBLE);
        if (schemes.dark == null) {
            views.setIcon(R.id.bar, "setImageIcon", Icon.createWithBitmap(bar(context, schemes.day, done, total, width)),
                    Icon.createWithBitmap(bar(context, schemes.night, done, total, width)));
        } else {
            views.setImageViewBitmap(R.id.bar, bar(context, schemes.now(), done, total, width));
        }
    }

    /** As on the website: a segment per to-do up to ten, one continuous bar beyond. */
    private static Bitmap bar(Context context, Palette palette, int done, int total, int width) {
        float density = context.getResources().getDisplayMetrics().density;
        int w = Math.round(width * density), h = Math.round(5 * density);
        float gap = 3 * density, line = density, radius = h / 2f;
        Bitmap bar = Bitmap.createBitmap(Math.max(w, 1), Math.max(h, 1), Bitmap.Config.ARGB_8888);
        Canvas canvas = new Canvas(bar);
        Paint paint = new Paint(Paint.ANTI_ALIAS_FLAG);
        int segments = total <= 10 ? total : 1;
        float each = (w - gap * (segments - 1)) / segments;
        for (int i = 0; i < segments; i++) {
            float left = i * (each + gap), right = left + each;
            paint.setColor(palette.line);
            canvas.drawRoundRect(left, 0, right, h, radius, radius, paint);
            paint.setColor(palette.surface);
            canvas.drawRoundRect(left + line, line, right - line, h - line, radius, radius, paint);
            float filled = segments == 1 && total > 10 ? left + each * done / total : i < done ? right : left;
            if (filled > left) {
                paint.setColor(palette.accent);
                canvas.drawRoundRect(left, 0, filled, h, radius, radius, paint);
            }
        }
        return bar;
    }

    RemoteViews briefing(Context context, int id, String kind, boolean news) {
        boolean morning = "gm".equals(kind);
        RemoteViews views = new RemoteViews(context.getPackageName(), R.layout.widget_briefing);
        Palette.Schemes schemes = Palette.of(context);
        card(context, views, schemes, id, p -> p.line, p -> p.surface);
        Palette.tint(views, schemes, R.id.rule, p -> p.line);
        Palette.tint(views, schemes, R.id.refresh, p -> p.muted);
        Palette.tint(views, schemes, R.id.icon, p -> p.accent);
        Palette.text(views, schemes, R.id.label, p -> p.muted);
        Palette.text(views, schemes, R.id.title, p -> p.ink);
        Palette.text(views, schemes, R.id.empty_text, p -> p.muted);
        Palette.tint(views, schemes, R.id.empty_fill, p -> p.surface);
        Palette.tint(views, schemes, R.id.generate_fill, p -> p.ink);
        Palette.text(views, schemes, R.id.generate_text, p -> p.surface);
        views.setContentDescription(R.id.refresh, context.getString(R.string.widget_refresh));
        views.setImageViewResource(R.id.icon, news ? R.drawable.ic_news : morning ? R.drawable.ic_morning : R.drawable.ic_evening);
        views.setTextViewText(R.id.label, context.getString(news ? R.string.news_label : morning ? R.string.briefing_label_gm : R.string.briefing_label_gn)
                .toUpperCase(Language.of(context)));
        JSONObject briefings = Sync.cached(context).optJSONObject("briefings");
        String date = briefings == null ? "" : briefings.optString("date");
        views.setTextViewText(R.id.title, date.isEmpty() ? context.getString(news ? R.string.widget_news_name : R.string.widget_briefing_name)
                : day(context, date, "EEEEMMMMd"));
        // The chosen edition is a filled pill, as in the website's edition switch.
        views.setViewVisibility(R.id.editions, news ? View.GONE : View.VISIBLE);
        for (String option : new String[] {"gm", "gn"}) {
            boolean chosen = option.equals(kind);
            int fill = "gm".equals(option) ? R.id.pick_gm_fill : R.id.pick_gn_fill;
            int text = "gm".equals(option) ? R.id.pick_gm_text : R.id.pick_gn_text;
            Palette.tint(views, schemes, fill, chosen ? (p -> p.ink) : (p -> p.wash));
            Palette.text(views, schemes, text, chosen ? (p -> p.surface) : (p -> p.ink));
            views.setTextViewText(text, context.getString("gm".equals(option) ? R.string.briefing_morning : R.string.briefing_evening));
            views.setOnClickPendingIntent("gm".equals(option) ? R.id.pick_gm : R.id.pick_gn, action(context, EDITION, id, option));
        }
        boolean linked = Sync.linked(context);
        views.setViewVisibility(R.id.refresh, linked ? View.VISIBLE : View.GONE);
        if (!linked) {
            views.setViewVisibility(R.id.list, View.GONE);
            views.setViewVisibility(R.id.empty, View.VISIBLE);
            views.setViewVisibility(R.id.generate, View.GONE);
            views.setTextViewText(R.id.empty_text, context.getString(R.string.widget_link));
            views.setOnClickPendingIntent(R.id.root, screen(context, LinkActivity.class));
            return views;
        }
        JSONObject editions = briefings == null ? null : briefings.optJSONObject("editions");
        JSONObject edition = editions == null ? null : editions.optJSONObject(kind);
        String state = edition == null ? "" : edition.optString("state");
        int message = edition == null ? R.string.briefing_loading
                : "ready".equals(state) ? R.string.news_none
                : "missing".equals(state) ? (news ? R.string.news_missing : morning ? R.string.briefing_missing_gm : R.string.briefing_missing_gn)
                : "waiting".equals(state) ? R.string.briefing_waiting
                : "stopped".equals(state) ? R.string.briefing_stopped
                : "failed".equals(state) ? R.string.briefing_failed : R.string.briefing_working;
        views.setTextViewText(R.id.empty_text, context.getString(message));
        boolean offer = "missing".equals(state) || "failed".equals(state);
        views.setViewVisibility(R.id.generate, offer ? View.VISIBLE : View.GONE);
        views.setTextViewText(R.id.generate_text, context.getString(morning ? R.string.briefing_generate_gm : R.string.briefing_generate_gn));
        views.setOnClickPendingIntent(R.id.generate, action(context, GENERATE, id, kind));
        Intent service = new Intent(context, ListService.class).putExtra("kind", news ? "news" : "briefing")
                .putExtra(AppWidgetManager.EXTRA_APPWIDGET_ID, id);
        service.setData(Uri.parse(service.toUri(Intent.URI_INTENT_SCHEME)));  // One adapter per widget.
        views.setRemoteAdapter(R.id.list, service);
        views.setEmptyView(R.id.list, R.id.empty);
        String page = "/" + kind + (news ? "?section=news" : "");
        views.setOnClickPendingIntent(R.id.header, Sync.open(context, page, 3000 + id));
        views.setOnClickPendingIntent(R.id.empty, Sync.open(context, page, 6000 + id));
        Intent template = new Intent(context, Launcher.class).addFlags(Intent.FLAG_ACTIVITY_NEW_TASK);
        views.setPendingIntentTemplate(R.id.list, PendingIntent.getActivity(context, 4000 + id, template,
                PendingIntent.FLAG_MUTABLE | PendingIntent.FLAG_UPDATE_CURRENT));
        views.setOnClickPendingIntent(R.id.refresh, action(context, REFRESH, id, kind));
        return views;
    }

    /** The website's weather tile colors (briefing.css): {accent, fill} by day, then by night. */
    private static int[] tileColors(WeatherChart.Kind kind) {
        switch (kind) {
            case TEMPERATURE: return new int[] {0xFF316D97, 0xFFEDF4F8, 0xFFA2CDE9, 0xFF203345};
            case RAIN: return new int[] {0xFF706392, 0xFFF1EEF8, 0xFFC8B9EA, 0xFF2B2B43};
            default: return new int[] {0xFF387559, 0xFFEDF5EE, 0xFFAED4B7, 0xFF23392F};
        }
    }

    /**
     * The weather widgets: all three topics or one, as headline columns or tiles with hourly charts.
     * Headlines count only the hours from now, as the briefing page does.
     */
    RemoteViews weather(Context context, int id, WeatherChart.Kind only, boolean charts, int[] size) {
        RemoteViews views = new RemoteViews(context.getPackageName(), R.layout.widget_weather);
        Palette.Schemes schemes = Palette.of(context);
        if (only == null) card(context, views, schemes, id, p -> p.line, p -> p.surface);
        else {  // A single topic takes its tile color below, so the scenery would be covered.
            Palette.tint(views, schemes, R.id.card_border, p -> p.line);
            Palette.tint(views, schemes, R.id.card_fill, p -> p.surface);
        }
        Palette.tint(views, schemes, R.id.icon, p -> p.accent);
        Palette.tint(views, schemes, R.id.refresh, p -> p.muted);
        Palette.text(views, schemes, R.id.label, p -> p.muted);
        Palette.text(views, schemes, R.id.title, p -> p.ink);
        Palette.text(views, schemes, R.id.message_text, p -> p.muted);
        Palette.tint(views, schemes, R.id.message_fill, p -> p.surface);
        views.setContentDescription(R.id.refresh, context.getString(R.string.widget_refresh));
        views.setViewVisibility(R.id.header, only == null ? View.VISIBLE : View.GONE);
        views.setViewVisibility(R.id.label, charts ? View.VISIBLE : View.GONE);  // The compact widget keeps one header line.
        views.setTextViewText(R.id.label, context.getString(R.string.weather_label).toUpperCase(Language.of(context)));
        JSONObject data = Sync.cached(context).optJSONObject("weather");
        String city = data == null ? "" : data.optString("city");
        views.setTextViewText(R.id.title, city.isEmpty() ? context.getString(R.string.widget_weather_name) : city);
        views.removeAllViews(R.id.tiles);
        views.removeAllViews(R.id.columns);
        boolean linked = Sync.linked(context);
        views.setViewVisibility(R.id.refresh, linked ? View.VISIBLE : View.GONE);
        if (!linked) {
            message(views, context.getString(R.string.widget_link));
            views.setOnClickPendingIntent(R.id.root, screen(context, LinkActivity.class));
            return views;
        }
        views.setOnClickPendingIntent(R.id.root, Sync.open(context, "/gm?section=weather", 7000 + id));
        views.setOnClickPendingIntent(R.id.refresh, action(context, REFRESH, id, "weather"));
        WeatherFrame frame = WeatherFrame.parse(data == null ? null : data.optJSONObject("frame"));
        int past = frame == null ? -1 : frame.past(LocalDateTime.now());
        if (past < 0 || (only == WeatherChart.Kind.AIR && frame.air == null)) {
            message(views, context.getString(data == null ? R.string.weather_loading : R.string.weather_unavailable));
            return views;
        }
        views.setViewVisibility(R.id.message, View.GONE);
        int width = size[0], height = size[1];
        int topics = frame.air == null ? 2 : 3;
        // A single topic stacks its chart under the headline; the details widget puts each chart beside it.
        // What is left after the text decides the chart's size; too little hides it.
        int chartWidth = only != null ? width - 44 : (width - 48) * 3 / 5;
        int chart = only != null ? Math.min(180, height - 112) : Math.min(120, (height - 82) / topics - 20);
        float density = context.getResources().getDisplayMetrics().density;
        for (WeatherChart.Kind kind : WeatherChart.Kind.values()) {
            if ((only != null && kind != only) || (kind == WeatherChart.Kind.AIR && frame.air == null)) continue;
            RemoteViews tile = new RemoteViews(context.getPackageName(), !charts ? R.layout.widget_weather_brief
                    : only != null ? R.layout.widget_weather_tile : R.layout.widget_weather_row);
            int[] colors = tileColors(kind);
            if (only != null) {
                // A single topic is the whole card, in its tile color.
                Palette.pair(views, schemes, R.id.card_fill, "setColorFilter", colors[1], colors[3]);
                tile.setViewVisibility(R.id.tile_fill, View.GONE);
            }
            Palette.pair(tile, schemes, R.id.tile_fill, "setColorFilter", colors[1], colors[3]);
            tile.setViewVisibility(R.id.tile_label, charts ? View.VISIBLE : View.GONE);  // Columns rely on their icons.
            Palette.pair(tile, schemes, R.id.tile_icon, "setColorFilter", colors[0], colors[2]);
            for (int text : new int[] {R.id.tile_label, R.id.tile_main, R.id.tile_sub}) {
                Palette.pair(tile, schemes, text, "setTextColor", colors[0], colors[2]);
            }
            tile.setImageViewResource(R.id.tile_icon, kind == WeatherChart.Kind.TEMPERATURE ? R.drawable.ic_thermometer
                    : kind == WeatherChart.Kind.RAIN ? R.drawable.ic_rain : R.drawable.ic_leaf);
            tile.setTextViewText(R.id.tile_label, context.getString(kind == WeatherChart.Kind.TEMPERATURE ? R.string.weather_temperature
                    : kind == WeatherChart.Kind.RAIN ? R.string.weather_precipitation : R.string.weather_air).toUpperCase(Language.of(context)));
            String[] headline = headline(context, frame, kind, past);
            tile.setTextViewText(R.id.tile_main, headline[0]);
            tile.setTextViewText(R.id.tile_sub, headline[1]);
            if (charts) {
                tile.setViewVisibility(R.id.tile_chart, chart >= 56 ? View.VISIBLE : View.GONE);
                if (chart >= 56) {
                    Bitmap[] layers = new WeatherChart(frame, kind, past, density, chartWidth >= 240 ? periods(context, frame) : null)
                            .draw(Math.round(chartWidth * density), Math.round(chart * density));
                    tile.setImageViewBitmap(R.id.chart_accent, layers[0]);
                    tile.setImageViewBitmap(R.id.chart_muted, layers[1]);
                    Palette.pair(tile, schemes, R.id.chart_accent, "setColorFilter", colors[0], colors[2]);
                    Palette.color(tile, schemes, R.id.chart_muted, "setColorFilter", p -> p.muted);
                }
            }
            views.addView(charts ? R.id.tiles : R.id.columns, tile);
        }
        return views;
    }

    /** The widget's portrait width and height in dp; the defaults match a 4×4 cell area. */
    private static int[] size(Context context, int id) {
        Bundle options = AppWidgetManager.getInstance(context).getAppWidgetOptions(id);
        return new int[] {options.getInt(AppWidgetManager.OPTION_APPWIDGET_MIN_WIDTH, 250),
                options.getInt(AppWidgetManager.OPTION_APPWIDGET_MAX_HEIGHT, 250)};
    }

    private static void message(RemoteViews views, String text) {
        views.setViewVisibility(R.id.message, View.VISIBLE);
        views.setTextViewText(R.id.message_text, text);
    }

    private static String[] periods(Context context, WeatherFrame frame) {
        if (!frame.late()) {
            return new String[] {context.getString(R.string.weather_this_morning), context.getString(R.string.weather_this_afternoon),
                    context.getString(R.string.weather_this_evening)};
        }
        String day = frame.start.plusDays(1).getDayOfWeek().getDisplayName(TextStyle.SHORT, Language.of(context));
        return new String[] {context.getString(R.string.weather_this_evening), context.getString(R.string.weather_overnight),
                context.getString(R.string.weather_day_morning, day)};
    }

    /** The tile's big headline and the line under it. */
    static String[] headline(Context context, WeatherFrame frame, WeatherChart.Kind kind, int past) {
        if (kind == WeatherChart.Kind.TEMPERATURE) {
            return new String[] {frame.high(past) + "°", context.getString(R.string.weather_high_low, frame.low(past))};
        }
        if (kind == WeatherChart.Kind.AIR) {
            int low = frame.airLow(past), high = frame.airHigh(past);
            String span = low == high ? String.valueOf(low) : low + "–" + high;
            int[] levels = {R.string.weather_aqi_good, R.string.weather_aqi_moderate, R.string.weather_aqi_sensitive,
                    R.string.weather_aqi_unhealthy, R.string.weather_aqi_very_unhealthy, R.string.weather_aqi_hazardous};
            return new String[] {context.getString(levels[frame.airLevel(past)]),
                    context.getString(frame.late() ? R.string.weather_aqi_night : R.string.weather_aqi_day, span)};
        }
        int peak = frame.rainPeak(past);
        boolean snow = frame.snow;
        switch (frame.rainState(past)) {
            case DRY:
                return new String[] {context.getString(R.string.weather_dry),
                        context.getString(snow ? R.string.weather_snow_chance : R.string.weather_rain_chance, peak)};
            case DRY_UNTIL:
                return new String[] {context.getString(R.string.weather_dry_until, frame.clock(frame.rainChange(past, true))),
                        context.getString(snow ? R.string.weather_then_snow : R.string.weather_then_rain, peak)};
            case EASING:
                return new String[] {context.getString(snow ? R.string.weather_snow_likely : R.string.weather_rain_likely),
                        context.getString(R.string.weather_easing, frame.clock(frame.rainChange(past, false)), peak)};
            default:
                return new String[] {context.getString(snow ? R.string.weather_snow_likely : R.string.weather_rain_likely),
                        context.getString(R.string.weather_through, frame.clock(WeatherFrame.HOURS), peak)};
        }
    }
}
