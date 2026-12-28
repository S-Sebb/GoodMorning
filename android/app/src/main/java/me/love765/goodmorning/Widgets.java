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
import android.content.res.Configuration;
import android.graphics.Bitmap;
import android.graphics.BitmapFactory;
import android.graphics.BitmapShader;
import android.graphics.Canvas;
import android.graphics.Color;
import android.graphics.Matrix;
import android.graphics.Paint;
import android.graphics.Shader;
import android.graphics.Typeface;
import android.graphics.drawable.Icon;
import android.net.Uri;
import android.os.Build;
import android.os.Bundle;
import android.os.Handler;
import android.os.HandlerThread;
import android.text.SpannableString;
import android.text.Spanned;
import android.text.format.DateFormat;
import android.text.style.StrikethroughSpan;
import android.text.style.StyleSpan;
import android.util.SizeF;
import android.view.View;
import android.widget.RemoteViews;

import org.json.JSONArray;
import org.json.JSONObject;

import java.io.File;
import java.nio.charset.StandardCharsets;
import java.security.MessageDigest;
import java.security.NoSuchAlgorithmException;
import java.time.DateTimeException;
import java.time.Instant;
import java.time.LocalDate;
import java.time.LocalDateTime;
import java.time.ZoneId;
import java.time.format.DateTimeFormatter;
import java.time.format.TextStyle;
import java.util.ArrayList;
import java.util.Arrays;
import java.util.HashMap;
import java.util.LinkedHashMap;
import java.util.List;
import java.util.Map;
import java.util.concurrent.ConcurrentHashMap;
import java.util.concurrent.RejectedExecutionException;

/** Home screen widgets drawn from the last summary the app received; see {@link Sync}. */
public abstract class Widgets extends AppWidgetProvider {
    private static final String REFRESH = "me.love765.goodmorning.REFRESH";
    private static final String EDITION = "me.love765.goodmorning.EDITION";
    private static final String GENERATE = "me.love765.goodmorning.GENERATE";
    private static final String TICK = "me.love765.goodmorning.TICK";
    // Named SCHEME when it only followed the day and night switch; alarms already set still carry it.
    private static final String REDRAW = "me.love765.goodmorning.SCHEME";
    /** Tick Undo or refusal message ended: redraw only tick-showing widgets. */
    private static final String REDRAW_TICKS = "me.love765.goodmorning.REDRAW_TICKS";
    /** The account's day turned: redraw, and check for the new day's summary. */
    private static final String DAY = "me.love765.goodmorning.DAY";
    /** Alarm request codes for redraws when a tick's Undo or a refused tap's message ends. */
    static final int UNDO_ENDS = 6, NOTE_ENDS = 7;
    /** Stable item IDs for non-task checklist rows (task IDs start at 10). */
    private static final long ITEM_ID_ALL_DONE = 1L, ITEM_ID_DONE_HEADER = 2L;
    /** Above this row count, API 31+ falls back to ListService to stay safely under Binder's transaction limit. */
    static final int INLINE_CHECKLIST_LIMIT = 30;
    /** Cached rendered scenery bitmaps so rapid widget redraws (e.g. ticks) skip WebP decoding. */
    private static final Map<String, Bitmap> SCENES = new LinkedHashMap<String, Bitmap>(8, 0.75f, true) {
        @Override
        protected boolean removeEldestEntry(Map.Entry<String, Bitmap> eldest) {
            return size() > 4;
        }
    };
    /** Last rendered payload hash per widget kind so unchanged widgets are skipped on sync. */
    private static final Map<String, String> LAST_HASHES = new ConcurrentHashMap<>();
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

        @Override
        boolean hasRemoteList(Context context) {
            return true;
        }
    }

    /** Today's routines and to-dos to tick off: scrollable compact list below 3×3, full rows from about 3×3. */
    public static class Checklist extends Widgets {
        @Override
        RemoteViews draw(Context context, int id) {
            return super.checklist(context, id, Sync.cached(context), Ticks.load(context));
        }

        RemoteViews draw(Context context, int id, JSONObject data, JSONObject state) {
            return super.checklist(context, id, data, state);
        }

        @Override
        boolean hasRemoteList(Context context) {
            // API 31+ populates the ListView synchronously with RemoteCollectionItems unless the list exceeds Binder's safe cap.
            return !usesInlineChecklist(context, Sync.cached(context), Ticks.load(context));
        }
    }

    /** Seven days from today. */
    public static class Week extends Widgets {
        @Override
        RemoteViews draw(Context context, int id) {
            return super.list(context, id, "week");
        }

        @Override
        boolean hasRemoteList(Context context) {
            return true;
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

        @Override
        boolean hasRemoteList(Context context) {
            return true;
        }
    }

    /** The news sections of today's morning briefing. */
    public static class News extends Widgets {
        @Override
        RemoteViews draw(Context context, int id) {
            return briefing(context, id, "gm", true);
        }

        @Override
        boolean hasRemoteList(Context context) {
            return true;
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

    /** The newest quick note as an index-card memo sheet in the shared widget card system. */
    public static class QuickNote extends Widgets {
        static final int[][] TABS = {
                {R.id.tab1, R.id.tab1_fill, R.id.tab1_dot, R.id.tab1_title, R.id.tab1_time},
                {R.id.tab2, R.id.tab2_fill, R.id.tab2_dot, R.id.tab2_title, R.id.tab2_time},
                {R.id.tab3, R.id.tab3_fill, R.id.tab3_dot, R.id.tab3_title, R.id.tab3_time},
                {R.id.tab4, R.id.tab4_fill, R.id.tab4_dot, R.id.tab4_title, R.id.tab4_time},
                {R.id.tab5, R.id.tab5_fill, R.id.tab5_dot, R.id.tab5_title, R.id.tab5_time}};

        @SuppressLint("NewApi")
        @Override
        RemoteViews draw(Context context, int id) {
            if (Build.VERSION.SDK_INT >= Build.VERSION_CODES.S) {
                Bundle options = AppWidgetManager.getInstance(context).getAppWidgetOptions(id);
                @SuppressWarnings("deprecation")
                ArrayList<SizeF> sizes = options.getParcelableArrayList(AppWidgetManager.OPTION_APPWIDGET_SIZES);
                if (sizes != null && !sizes.isEmpty()) {
                    Map<SizeF, RemoteViews> responsive = new LinkedHashMap<>();
                    for (SizeF slot : sizes) {
                        int w = Math.round(slot.getWidth()), h = Math.round(slot.getHeight());
                        if (w <= 0 || h <= 0) continue;
                        responsive.put(slot, drawForSize(context, new int[] {w, h}));
                        if (responsive.size() >= 4) break;
                    }
                    if (responsive.size() == 1) return responsive.values().iterator().next();
                    if (responsive.size() > 1) return new RemoteViews(responsive);
                }
            }
            return drawForSize(context, currentSize(context, id));
        }

        private RemoteViews drawForSize(Context context, int[] size) {
            boolean small = isSmallQuickNote(size);
            boolean pixel = Palette.pixel(context);
            RemoteViews views = new RemoteViews(context.getPackageName(), small ? R.layout.widget_note_small : R.layout.widget_note);
            Palette.Schemes schemes = Palette.of(context);
            card(context, views, schemes, size, p -> p.line, p -> p.surface);

            int glassTile = pixel ? R.drawable.square_glass : R.drawable.round_glass;
            int pill = pixel ? R.drawable.note_square : R.drawable.round_pill;
            int dot = pixel ? R.drawable.note_square : R.drawable.round_circle;
            views.setImageViewResource(R.id.note_fill, glassTile);
            views.setImageViewResource(R.id.add_fill, dot);
            views.setImageViewResource(R.id.status_dot, dot);
            views.setImageViewResource(R.id.sort_border, pill);
            views.setImageViewResource(R.id.sort_fill, pill);
            if (small) {
                views.setImageViewResource(R.id.header_sort_border, pill);
                views.setImageViewResource(R.id.header_sort_fill, pill);
            }

            Palette.tint(views, schemes, R.id.icon, p -> p.accent);
            Palette.tint(views, schemes, R.id.note_fill, p -> p.scene == 0 ? p.wash : p.surface);
            Palette.tint(views, schemes, R.id.note_rule, p -> p.accent);
            Palette.tint(views, schemes, R.id.add_fill, p -> p.accent);
            Palette.tint(views, schemes, R.id.add_icon, p -> p.surface);
            Palette.tint(views, schemes, R.id.sort_border, p -> p.border);
            Palette.tint(views, schemes, R.id.sort_fill, p -> p.surface);
            Palette.text(views, schemes, R.id.sort_text, p -> p.accentText);
            Palette.text(views, schemes, R.id.title, p -> p.ink);
            if (small) {
                Palette.tint(views, schemes, R.id.header_sort_border, p -> p.border);
                Palette.tint(views, schemes, R.id.header_sort_fill, p -> p.surface);
                Palette.text(views, schemes, R.id.header_sort_text, p -> p.accentText);
            } else {
                Palette.text(views, schemes, R.id.note_time, p -> p.muted);
            }

            views.setContentDescription(R.id.add, context.getString(R.string.note_new));
            views.setOnClickPendingIntent(R.id.add, NoteActivity.fresh(context));

            List<Notes.Note> notes = Notes.visible(context);
            Notes.Note front = notes.isEmpty() ? null : notes.get(0);
            int pending = Notes.pending(context);
            boolean sort = Sync.linked(context) && pending > 0;

            String heading = context.getString(R.string.note_label);
            if (!small) {
                countPill(context, views, schemes, pixel, notes.size() > 1 && showsCountPill(size) ? notes.size() : 0, R.plurals.widget_count_notes);
            } else if (front != null && !quickNoteShowsStatus(size, true) && size[0] >= 200) {
                // Ultra-short wide cards hide the in-card meta line, so keep the timestamp right beside the heading.
                heading = context.getString(R.string.note_when, heading, Notes.shortWhen(context, front.created));
            }
            views.setTextViewText(R.id.title, heading);

            int fit = quickNoteEarlierFit(size, small, front != null, sort);
            int shownEarlier = Math.min(fit, Math.max(0, notes.size() - 1));
            if (!small) {
                views.setViewVisibility(R.id.tabs, shownEarlier > 0 ? View.VISIBLE : View.GONE);
                for (int i = 0; i < TABS.length; i++) {
                    int[] tab = TABS[i];
                    Notes.Note earlier = i < shownEarlier ? notes.get(i + 1) : null;
                    views.setViewVisibility(tab[0], earlier == null ? View.GONE : View.VISIBLE);
                    if (earlier == null) continue;
                    views.setImageViewResource(tab[1], glassTile);
                    views.setImageViewResource(tab[2], dot);
                    Palette.tint(views, schemes, tab[1], p -> p.scene == 0 ? p.wash : p.surface);
                    Palette.tint(views, schemes, tab[2], p -> p.accent);
                    Palette.text(views, schemes, tab[3], p -> p.ink);
                    Palette.text(views, schemes, tab[4], p -> p.muted);
                    views.setTextViewText(tab[3], earlier.text.split("\n", 2)[0]);
                    views.setTextViewText(tab[4], Notes.shortWhen(context, earlier.created));
                    views.setOnClickPendingIntent(tab[0], NoteActivity.open(context, earlier.id));
                }
            }

            views.setTextViewText(R.id.text, front == null ? context.getString(R.string.note_empty) : front.text);
            Palette.text(views, schemes, R.id.text, front == null ? (p -> p.muted) : (p -> p.ink));
            views.setInt(R.id.text, "setMaxLines", quickNoteMaxLines(size, small, front != null, sort, shownEarlier));

            PendingIntent openFront = front == null ? NoteActivity.fresh(context) : NoteActivity.open(context, front.id);
            views.setOnClickPendingIntent(R.id.root, openFront);
            views.setOnClickPendingIntent(R.id.note, openFront);

            boolean showMeta = front != null && quickNoteShowsStatus(size, small);
            views.setViewVisibility(R.id.note_meta, showMeta ? View.VISIBLE : View.GONE);
            if (showMeta) {
                boolean needed = "question".equals(front.state) && front.sent;
                boolean sorted = "sorted".equals(front.state) && front.sent;
                String statusText = Notes.status(context, front);
                views.setViewVisibility(R.id.status_dot, sorted ? View.GONE : View.VISIBLE);
                Palette.tint(views, schemes, R.id.status_dot, needed ? (p -> p.accent) : (p -> p.muted));
                Palette.text(views, schemes, R.id.chip_text, needed ? (p -> p.accentText) : (p -> p.muted));
                if (small) {
                    views.setTextViewText(R.id.chip_text, context.getString(R.string.note_when, Notes.shortWhen(context, front.created), statusText));
                } else {
                    views.setTextViewText(R.id.note_time, Notes.when(context, front.created).toUpperCase(Language.of(context)));
                    views.setTextViewText(R.id.chip_text, statusText);
                }
            }

            boolean showHeaderSort = sort && quickNoteUsesHeaderSort(size, small);
            boolean showBottomSort = sort && quickNoteShowsBottomSort(size, small);
            if (small) {
                views.setViewVisibility(R.id.header_sort, showHeaderSort ? View.VISIBLE : View.GONE);
                if (showHeaderSort) {
                    views.setTextViewText(R.id.header_sort_text, context.getResources().getQuantityString(R.plurals.note_sort_short, pending, pending));
                    views.setOnClickPendingIntent(R.id.header_sort, NoteActivity.sort(context));
                }
            }
            views.setViewVisibility(R.id.sort, showBottomSort ? View.VISIBLE : View.GONE);
            if (showBottomSort) {
                String sortLabel = size[0] < 200
                        ? context.getResources().getQuantityString(R.plurals.note_sort_short, pending, pending)
                        : context.getResources().getQuantityString(R.plurals.note_sort, pending, pending, Notes.name(context, false));
                views.setTextViewText(R.id.sort_text, sortLabel);
                views.setOnClickPendingIntent(R.id.sort, NoteActivity.sort(context));
            }
            return views;
        }
    }

    abstract RemoteViews draw(Context context, int id);

    /** Whether this widget's ListView is backed by {@link ListService} (needs notifyAppWidgetViewDataChanged). */
    boolean hasRemoteList(Context context) {
        return false;
    }

    @Override
    public void onUpdate(Context context, AppWidgetManager manager, int[] ids) {
        Context localized = Language.apply(context);
        for (int id : ids) manager.updateAppWidget(id, draw(localized, id));
        if (hasRemoteList(localized)) manager.notifyAppWidgetViewDataChanged(ids, R.id.list);
        schemeSwitch(context);
        conversationTimeout(context);
        dayTurns(context);
    }

    @Override
    public void onAppWidgetOptionsChanged(Context context, AppWidgetManager manager, int id, Bundle options) {
        Context localized = Language.apply(context);
        manager.updateAppWidget(id, draw(localized, id));  // Resized: fit the content again.
        if (hasRemoteList(localized)) manager.notifyAppWidgetViewDataChanged(id, R.id.list);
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
        if (REDRAW_TICKS.equals(action)) {
            PendingResult pending = goAsync();
            Background.HANDLER.post(() -> {
                try {
                    updateTicks(app, AppWidgetManager.INVALID_APPWIDGET_ID);
                } finally {
                    pending.finish();
                }
            });
            return;
        }
        if (TICK.equals(action) && intent.hasExtra("id")) {
            // Fast path: save tap, redraw the tapped checklist widget FIRST (plus other tick-showing widgets),
            // then always arm the persisted job and Undo timer before the broadcast finishes even if a redraw fails.
            PendingResult pending = goAsync();
            int priorityId = intent.getIntExtra(AppWidgetManager.EXTRA_APPWIDGET_ID, AppWidgetManager.INVALID_APPWIDGET_ID);
            boolean undo = intent.getBooleanExtra("undo", false);
            String taskId = intent.getStringExtra("id");
            String date = intent.getStringExtra("date");
            Background.HANDLER.post(() -> {
                boolean recorded = false;
                try {
                    recorded = Ticks.tap(app, taskId, date, undo, false);
                    try {
                        updateTicks(app, priorityId);
                    } finally {
                        if (recorded) {
                            Ticks.arm(app, Jobs.TAP);
                            // RemoteViews can't time anything: redraw in the settled order once the Undo ends.
                            if (!undo) redrawAt(app, System.currentTimeMillis() + Ticks.UNDO + 200, UNDO_ENDS);
                        }
                    }
                } finally {
                    pending.finish();
                }
                if (recorded) {
                    try {
                        Sync.WORKER.execute(() -> Ticks.send(app));
                    } catch (RejectedExecutionException ignored) {
                        // Ticks.arm already persisted the retry job.
                    }
                }
            });
            return;
        }
        if (!REFRESH.equals(action) && !GENERATE.equals(action)) return;
        PendingResult pending = goAsync();
        boolean generate = GENERATE.equals(action);
        String edition = intent.getStringExtra("edition");
        // Hand off promptly via JobScheduler (durable, coalesced) so broadcasts never hold PendingResult
        // behind slow network calls or silently drop Generate requests when the executor is busy.
        Background.HANDLER.post(() -> {
            try {
                if (generate) {
                    Sync.scheduleGenerate(app, edition);
                } else {
                    Sync.scheduleRefresh(app);
                    Sync.inBackground(app);
                }
            } finally {
                pending.finish();
            }
        });
    }

    /** Redraws only widgets that display tick state (Checklist first, with the tapped instance first, then Today and Week). */
    static void updateTicks(Context context, int priorityChecklistId) {
        AppWidgetManager manager = AppWidgetManager.getInstance(context);
        Context localized = Language.apply(context);
        JSONObject data = Sync.cached(localized);
        JSONObject state = Ticks.load(localized);
        Checklist checklist = new Checklist();
        int[] checklistIds = manager.getAppWidgetIds(new ComponentName(context, Checklist.class));
        if (checklistIds.length > 0) {
            boolean needsServiceRefresh = !usesInlineChecklist(localized, data, state);
            if (priorityChecklistId != AppWidgetManager.INVALID_APPWIDGET_ID) {
                for (int id : checklistIds) {
                    if (id == priorityChecklistId) {
                        manager.updateAppWidget(id, checklist.draw(localized, id, data, state));
                        break;
                    }
                }
            }
            for (int id : checklistIds) {
                if (id != priorityChecklistId) {
                    manager.updateAppWidget(id, checklist.draw(localized, id, data, state));
                }
            }
            if (needsServiceRefresh) manager.notifyAppWidgetViewDataChanged(checklistIds, R.id.list);
        }
        int[] todayIds = manager.getAppWidgetIds(new ComponentName(context, Today.class));
        if (todayIds.length > 0) {
            Today today = new Today();
            for (int id : todayIds) manager.updateAppWidget(id, today.draw(localized, id));
            manager.notifyAppWidgetViewDataChanged(todayIds, R.id.list);
        }
        // Week's today row shows "N of M to-dos done"; refreshing its list adapter updates it without redrawing its card.
        int[] weekIds = manager.getAppWidgetIds(new ComponentName(context, Week.class));
        if (weekIds.length > 0) manager.notifyAppWidgetViewDataChanged(weekIds, R.id.list);
    }

    /** Whether a checklist with this row count fits safely within inline RemoteCollectionItems on API 31+. */
    static boolean fitsInlineChecklist(Ticks.Checklist list) {
        int rows = list.open.size() + list.done.size() + (list.done.isEmpty() ? 0 : 1) + (list.allDone() ? 1 : 0);
        return rows <= INLINE_CHECKLIST_LIMIT;
    }

    private static boolean usesInlineChecklist(Ticks.Checklist list) {
        return Build.VERSION.SDK_INT >= Build.VERSION_CODES.S && fitsInlineChecklist(list);
    }

    private static boolean usesInlineChecklist(Context context, JSONObject data, JSONObject state) {
        if (Build.VERSION.SDK_INT < Build.VERSION_CODES.S) return false;
        JSONObject day = Sync.today(data, Sync.clock(context));
        if (day == null) return true;
        return fitsInlineChecklist(Ticks.checklist(day, state, System.currentTimeMillis()));
    }

    /** Redraws every widget of every kind, for example on scheme switch, day turn, or unlink. */
    static void updateAll(Context context) {
        updateAll(context, false);
    }

    /** Redraws only widget kinds whose relevant payload slice or display state changed since last update. */
    static void updateChanged(Context context) {
        updateAll(context, true);
    }

    private static void updateAll(Context context, boolean onlyChanged) {
        if (!onlyChanged) LAST_HASHES.clear();
        AppWidgetManager manager = AppWidgetManager.getInstance(context);
        Context localized = Language.apply(context);
        JSONObject data = Sync.cached(localized);
        JSONObject ticks = Ticks.load(localized);
        Palette.Schemes schemes = Palette.of(localized);
        String common = commonWidgetSlice(localized, data, schemes);
        for (Widgets kind : new Widgets[] {new Today(), new Checklist(), new Week(), new Chat(), new Portrait(), new Briefing(), new News(),
                new Weather(), new WeatherFull(), new Temperature(), new Rain(), new Air(), new QuickNote()}) {
            String key = kind.getClass().getSimpleName();
            int[] ids = manager.getAppWidgetIds(new ComponentName(context, kind.getClass()));
            if (ids.length == 0) {
                LAST_HASHES.remove(key);
                continue;
            }
            String hash = widgetSliceHash(key, common + "|" + Arrays.toString(ids), widgetSlice(localized, kind, data, ticks));
            if (onlyChanged && !shouldUpdateWidgetKind(LAST_HASHES, key, hash)) continue;
            LAST_HASHES.put(key, hash);
            kind.onUpdate(context, manager, ids);
        }
    }

    static String widgetSliceHash(String kind, String common, String slice) {
        try {
            MessageDigest digest = MessageDigest.getInstance("SHA-256");
            digest.update(kind.getBytes(StandardCharsets.UTF_8));
            digest.update((byte) 0);
            digest.update(common.getBytes(StandardCharsets.UTF_8));
            digest.update((byte) 0);
            digest.update(slice.getBytes(StandardCharsets.UTF_8));
            byte[] bytes = digest.digest();
            char[] hex = new char[bytes.length * 2];
            final char[] digits = "0123456789abcdef".toCharArray();
            for (int i = 0; i < bytes.length; i++) {
                int v = bytes[i] & 0xFF;
                hex[i * 2] = digits[v >>> 4];
                hex[i * 2 + 1] = digits[v & 0x0F];
            }
            return new String(hex);
        } catch (NoSuchAlgorithmException impossible) {
            return kind + ":" + common.hashCode() + ":" + slice.hashCode() + ":" + slice.length();
        }
    }

    static boolean shouldUpdateWidgetKind(Map<String, String> previous, String kind, String newHash) {
        String oldHash = previous.get(kind);
        return oldHash == null || !oldHash.equals(newHash);
    }

    private static String commonWidgetSlice(Context context, JSONObject data, Palette.Schemes schemes) {
        JSONObject appearance = data.optJSONObject("appearance");
        JSONObject today = Sync.today(data, Sync.clock(context));
        String dayKey = today == null ? LocalDate.now().toString() : today.optString("date");
        return Sync.linked(context)
                + "|" + Language.of(context).toLanguageTag()
                + "|" + (appearance == null ? "" : appearance.toString())
                + "|" + schemes.day.surface + "/" + schemes.night.surface + "/" + schemes.dark
                + "|" + Palette.pixel(context)
                + "|" + dayKey;
    }

    private static String widgetSlice(Context context, Widgets kind, JSONObject data, JSONObject ticks) {
        if (kind instanceof Today || kind instanceof Checklist || kind instanceof Week) {
            JSONObject schedule = data.optJSONObject("schedule");
            return (schedule == null ? "" : schedule.toString()) + "|" + (ticks == null ? "" : ticks.toString());
        }
        if (kind instanceof Chat) {
            JSONObject secretary = data.optJSONObject("secretary");
            JSONObject chat = data.optJSONObject("chat");
            JSONObject current = Sync.current(context, data);
            return (secretary == null ? "" : secretary.toString())
                    + "|" + (chat == null ? "" : chat.toString())
                    + "|" + (current == null ? "" : current.toString())
                    + "|" + Sync.freshAt(context, data)
                    + "|" + portraitStamp(context);
        }
        if (kind instanceof Portrait) {
            JSONObject secretary = data.optJSONObject("secretary");
            JSONObject current = Sync.current(context, data);
            return (secretary == null ? "" : secretary.toString())
                    + "|" + (current == null ? "" : current.toString())
                    + "|" + Sync.freshAt(context, data)
                    + "|" + portraitStamp(context);
        }
        if (kind instanceof Briefing || kind instanceof News) {
            JSONObject briefings = data.optJSONObject("briefings");
            return briefingSlice(briefings, kind instanceof Briefing, LocalDateTime.now());
        }
        if (kind instanceof QuickNote) {
            JSONObject secretary = data.optJSONObject("secretary");
            StringBuilder sb = new StringBuilder();
            sb.append(data.optString("device")).append('|')
                    .append(secretary == null ? "" : secretary.optString("name")).append('|')
                    .append(Notes.pending(context)).append('|');
            for (Notes.Note note : Notes.visible(context)) {
                sb.append(note.id).append('|').append(note.text).append('|')
                        .append(note.state).append('|').append(note.sent).append('|')
                        .append(note.link).append('|').append(note.created).append('\n');
            }
            return sb.toString();
        }
        // Weather, WeatherFull, Temperature, Rain, Air.
        JSONObject weather = data.optJSONObject("weather");
        LocalDateTime now = LocalDateTime.now();
        return (weather == null ? "" : weather.toString()) + "|" + now.toLocalDate() + "T" + now.getHour();
    }

    static String briefingSlice(JSONObject briefings, boolean includePeriod, LocalDateTime now) {
        return (briefings == null ? "" : briefings.toString())
                + (includePeriod ? "|" + period(now) : "");
    }

    private static String portraitStamp(Context context) {
        File custom = new File(context.getFilesDir(), "portrait.png");
        return custom.exists() ? custom.length() + "@" + custom.lastModified() : "none";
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
        static final Map<Integer, Runnable> SCHEDULED = new HashMap<>();

        private static Handler start() {
            HandlerThread thread = new HandlerThread("widgets");
            thread.start();
            return new Handler(thread.getLooper());
        }
    }

    /**
     * Redraws tick-showing widgets at that time: soon from this process, and by an alarm in case Android ends the
     * process first (it may then come a little late). The request code keeps one timer and alarm per reason.
     */
    static void redrawAt(Context context, long at, int request) {
        Context app = context.getApplicationContext();
        synchronized (Background.SCHEDULED) {
            Runnable previous = Background.SCHEDULED.remove(request);
            if (previous != null) Background.HANDLER.removeCallbacks(previous);
            final Runnable[] holder = new Runnable[1];
            holder[0] = () -> {
                synchronized (Background.SCHEDULED) {
                    if (Background.SCHEDULED.get(request) == holder[0]) Background.SCHEDULED.remove(request);
                }
                updateTicks(app, AppWidgetManager.INVALID_APPWIDGET_ID);
            };
            Background.SCHEDULED.put(request, holder[0]);
            Background.HANDLER.postDelayed(holder[0], Math.max(0, at - System.currentTimeMillis()));
        }
        PendingIntent intent = PendingIntent.getBroadcast(app, request, new Intent(app, Checklist.class).setAction(REDRAW_TICKS),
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
    static void card(Context context, RemoteViews views, Palette.Schemes schemes, int id, Palette.Pick border, Palette.Pick fill) {
        card(context, views, schemes, size(context, id), border, fill);
    }

    @SuppressLint("NewApi")  // schemes.dark is null only on Android 12 and newer; see Palette.of().
    static void card(Context context, RemoteViews views, Palette.Schemes schemes, int[] size, Palette.Pick border, Palette.Pick fill) {
        Palette.tint(views, schemes, R.id.card_border, border);
        boolean scenery = (!Boolean.TRUE.equals(schemes.dark) && schemes.day.scene != 0) || (!Boolean.FALSE.equals(schemes.dark) && schemes.night.scene != 0);
        if (!scenery) {
            Palette.tint(views, schemes, R.id.card_fill, fill);
            return;
        }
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
        int width = Math.max(1, Math.round((size[0] - 2) * scale));
        int height = Math.max(1, Math.round((size[1] - 2) * scale));  // Inside the 1dp border.
        float radius = (context.getResources().getDimension(R.dimen.widget_radius) / density - 1) * scale;
        String key = palette.scene + ":" + fill.from(palette) + ":" + width + "x" + height + ":" + Math.round(radius * 10);
        synchronized (SCENES) {
            Bitmap cached = SCENES.get(key);
            if (cached != null) return cached;
        }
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
        new Canvas(card).drawRoundRect(0, 0, width, height, radius, radius, paint);
        content.recycle();
        synchronized (SCENES) {
            SCENES.put(key, card);
        }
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
        boolean pixel = Palette.pixel(context);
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
            views.setViewVisibility(R.id.count, View.GONE);
            views.setOnClickPendingIntent(R.id.root, screen(context, LinkActivity.class));
            return views;
        }
        int total = today ? countTodayItems(shown) : countWeekItems(days);
        countPill(context, views, schemes, pixel, showsCountPill(size(context, id)) ? total : 0, R.plurals.widget_count_items);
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

    /** Subtle header count pill for list widgets; hidden when zero, square corners in Pixel style. */
    private static void countPill(Context context, RemoteViews views, Palette.Schemes schemes, boolean pixel, int count, int pluralRes) {
        views.setViewVisibility(R.id.count, count > 0 ? View.VISIBLE : View.GONE);
        if (count <= 0) return;
        views.setImageViewResource(R.id.count_fill, pixel ? R.drawable.note_square : R.drawable.round_glass_pill);
        Palette.tint(views, schemes, R.id.count_fill, p -> p.scene == 0 || p.dark ? p.wash : p.surface);
        Palette.text(views, schemes, R.id.count_text, p -> p.muted);
        views.setTextViewText(R.id.count_text, context.getResources().getQuantityString(pluralRes, count, count));
    }

    /** Minimum widget width in dp to show the header count pill without crowding the date title. */
    static boolean showsCountPill(int[] size) {
        return size[0] >= 220;
    }

    static int countTodayItems(JSONObject day) {
        if (day == null) return 0;
        JSONArray events = day.optJSONArray("events");
        JSONArray tasks = day.optJSONArray("tasks");
        return (events == null ? 0 : events.length()) + (tasks == null ? 0 : tasks.length());
    }

    static int countWeekItems(JSONArray days) {
        if (days == null) return 0;
        int total = 0;
        for (int i = 0; i < days.length(); i++) total += countTodayItems(days.optJSONObject(i));
        return total;
    }

    static int countBriefingSections(JSONObject edition) {
        if (edition == null) return 0;
        JSONArray sections = edition.optJSONArray("sections");
        return sections == null ? 0 : sections.length();
    }

    static int countNewsStories(JSONObject edition) {
        if (edition == null) return 0;
        JSONArray sections = edition.optJSONArray("sections");
        if (sections == null) return 0;
        int stories = 0;
        for (int i = 0; i < sections.length(); i++) {
            JSONObject section = sections.optJSONObject(i);
            if (section == null || !"news".equals(section.optString("type"))) continue;
            JSONArray rows = section.optJSONArray("rows");
            for (int j = 0; rows != null && j < rows.length(); j++) {
                JSONObject item = rows.optJSONObject(j);
                if (item != null && "story".equals(item.optString("style"))) stories++;
            }
        }
        return stories;
    }

    static boolean isSmallChecklist(int[] size) {
        return size[0] < 200 || size[1] < 250;
    }

    static boolean isSmallChecklist(Context context, int id) {
        return isSmallChecklist(size(context, id));
    }

    /** Short or narrow Quick note placements switch to widget_note_small so text and actions stay unclipped. */
    static boolean isSmallQuickNote(int[] size) {
        return size[0] < 190 || size[1] < 220;
    }

    /** Compact widgets below 145dp hide the status strip so the front note still shows two full lines. */
    static boolean quickNoteShowsStatus(int[] size, boolean small) {
        return !small || size[1] >= 145;
    }

    /** Very short wide widgets (<170dp tall, >=200dp wide) place a compact Sort pill in the header. */
    static boolean quickNoteUsesHeaderSort(int[] size, boolean small) {
        return small && size[1] < 170 && size[0] >= 200;
    }

    /** Bottom Sort pill appears in the regular layout and in compact layouts tall enough to keep >=3 lines of text. */
    static boolean quickNoteShowsBottomSort(int[] size, boolean small) {
        return !small || size[1] >= 170;
    }

    /** How many earlier-note rows fit below the front note while reserving at least three full lines for it. */
    static int quickNoteEarlierFit(int[] size, boolean small, boolean hasFront, boolean sort) {
        if (small || !hasFront) return 0;
        int chrome = 112 + (sort ? 40 : 0);
        int available = size[1] - chrome - 70;
        return Math.max(0, Math.min(QuickNote.TABS.length, available / 34));
    }

    /** Whole lines of front-note text that fit cleanly inside the note card after visible chrome and earlier rows. */
    static int quickNoteMaxLines(int[] size, boolean small, boolean hasFront, boolean sort, int shownEarlier) {
        if (small) {
            int chrome = 62
                    + (hasFront && quickNoteShowsStatus(size, true) ? 22 : 0)
                    + (sort && quickNoteShowsBottomSort(size, true) ? 36 : 0);
            return Math.max(1, Math.min(8, (size[1] - chrome) / 19));
        }
        int chrome = 84
                + (hasFront ? 28 : 0)
                + (sort ? 40 : 0)
                + (shownEarlier > 0 ? 4 + shownEarlier * 34 : 0);
        return Math.max(2, Math.min(12, (size[1] - chrome) / 21));
    }

    /** Stable positive item ID (>= 10) for a task row in RemoteCollectionItems. */
    static long taskItemId(String id) {
        long hash = 0xcbf29ce484222325L;
        for (int i = 0; i < id.length(); i++) {
            hash ^= id.charAt(i);
            hash *= 0x100000001b3L;
        }
        return (hash & 0x3FFFFFFFFFFFFFFFL) + 10L;
    }

    /**
     * The Today widget: a progress bar and scrollable checklist at every size. Below 3×3 it uses a compact
     * layout with a collapsible footer for Undo, waiting, and refusal messages; from about 3×3 it shows the
     * full rows with times/metadata and Undo in the header.
     */
    @SuppressLint("NewApi")
    RemoteViews checklist(Context context, int id, JSONObject data, JSONObject state) {
        int[] size = size(context, id);
        boolean small = isSmallChecklist(size);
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
        views.setImageViewResource(R.id.message_fill, pixel ? R.drawable.note_square : R.drawable.round_tile);
        views.setImageViewResource(R.id.note_fill, pixel ? R.drawable.note_square : R.drawable.round_tile);
        views.setImageViewResource(R.id.undo_fill, pixel ? R.drawable.note_square : R.drawable.round_pill);
        views.setTextViewText(R.id.undo_text, context.getString(R.string.checklist_undo));
        views.setViewVisibility(R.id.undo, View.GONE);
        views.setViewVisibility(R.id.bar, View.GONE);
        String label = context.getString(R.string.widget_label_today);
        views.setTextViewText(R.id.label, label.toUpperCase(Language.of(context)));
        // At the smallest heights (~120dp), drop the eyebrow label so the list still fits a full >=44dp row with the footer open.
        views.setViewVisibility(R.id.label, small && size[1] < 140 ? View.GONE : View.VISIBLE);
        views.setTextViewText(R.id.title, context.getString(R.string.widget_checklist_name));
        if (!Sync.linked(context)) {
            checklistMessage(views, "", context.getString(R.string.widget_link));
            views.setOnClickPendingIntent(R.id.root, screen(context, LinkActivity.class));
            return views;
        }
        views.setOnClickPendingIntent(R.id.root, Sync.open(context, "/schedule?view=day", 3000 + id));
        JSONObject day = Sync.today(data, Sync.clock(context));
        if (day == null) {
            checklistMessage(views, "", context.getString(R.string.widget_loading));
            return views;
        }
        String date = day.optString("date");
        long now = System.currentTimeMillis();
        Ticks.Checklist list = Ticks.checklist(day, state, now);
        boolean empty = list.open.isEmpty() && list.done.isEmpty();
        if (!small) views.setTextViewText(R.id.label, (label + " · " + day(context, date, "EEEMMMd")).toUpperCase(Language.of(context)));
        views.setTextViewText(R.id.title, empty || list.total == 0 ? (small ? day(context, date, "EEEMMMd") : context.getString(R.string.checklist_empty_title))
                : list.finished == list.total ? context.getString(small ? R.string.checklist_all_done_short : R.string.checklist_all_done)
                : small ? context.getString(R.string.checklist_progress_short, list.finished, list.total)
                : context.getString(R.string.checklist_progress, list.finished, list.total));
        if (list.total > 0) bar(context, views, schemes, list.finished, list.total, size[0] - (small ? 26 : 32));

        JSONObject undo = Ticks.undo(state, now);
        String undoing = undo == null ? "" : undo.optString("key");
        if (undo != null) {
            int split = undoing.lastIndexOf('|');
            Intent again = new Intent(context, Checklist.class).setAction(TICK).setData(Uri.parse("widget:" + id + "/undo"))
                    .putExtra(AppWidgetManager.EXTRA_APPWIDGET_ID, id)
                    .putExtra("id", undoing.substring(0, split)).putExtra("date", undoing.substring(split + 1)).putExtra("undo", true);
            views.setViewVisibility(R.id.undo, View.VISIBLE);
            views.setOnClickPendingIntent(R.id.undo, PendingIntent.getBroadcast(context, 8000 + id, again,
                    PendingIntent.FLAG_IMMUTABLE | PendingIntent.FLAG_UPDATE_CURRENT));
        }
        String refusal = Ticks.note(state, now, date, !small);
        boolean offline = Ticks.offline(state);
        if (small) {
            // Collapse the footer completely when empty so small widgets like 4×2 show 2+ rows immediately.
            String status = !refusal.isEmpty() ? refusal : Ticks.pending(state) ? context.getString(R.string.checklist_waiting)
                    : undo != null ? context.getString(R.string.checklist_saved) : "";
            views.setViewVisibility(R.id.note, status.isEmpty() && undo == null ? View.GONE : View.VISIBLE);
            views.setTextViewText(R.id.note_text, status);
            if (refusal.isEmpty()) Palette.text(views, schemes, R.id.note_text, p -> p.muted);
            else Palette.pair(views, schemes, R.id.note_text, "setTextColor", 0xFFB3261E, 0xFFF2B8B5);
        } else {
            String note = !refusal.isEmpty() ? refusal : offline ? context.getString(R.string.checklist_offline) : "";
            views.setViewVisibility(R.id.note, note.isEmpty() ? View.GONE : View.VISIBLE);
            views.setViewVisibility(R.id.note_mark, refusal.isEmpty() ? View.GONE : View.VISIBLE);
            Palette.pair(views, schemes, R.id.note_mark, "setColorFilter", 0xFFB3261E, 0xFFF2B8B5);
            Palette.text(views, schemes, R.id.note_text, p -> p.ink);
            views.setTextViewText(R.id.note_text, note);
        }

        if (empty) {
            views.setViewVisibility(R.id.list, View.GONE);
            views.setViewVisibility(R.id.message, View.VISIBLE);
            views.setViewVisibility(R.id.message_title, View.GONE);
            views.setTextViewText(R.id.message_text, context.getString(small ? R.string.widget_empty_today : R.string.checklist_empty));
            return views;
        }
        views.setViewVisibility(R.id.list, View.VISIBLE);
        views.setViewVisibility(R.id.message, View.GONE);
        views.setViewVisibility(R.id.message_title, View.GONE);
        views.setTextViewText(R.id.message_text, context.getString(small ? R.string.widget_empty_today : R.string.checklist_empty));
        views.setEmptyView(R.id.list, R.id.message);
        if (usesInlineChecklist(list)) {
            views.setRemoteAdapter(R.id.list, checklistItems(context, schemes, list, small, pixel));
        } else {
            Intent service = new Intent(context, ListService.class).putExtra("kind", "checklist")
                    .putExtra(AppWidgetManager.EXTRA_APPWIDGET_ID, id);
            service.setData(Uri.parse(service.toUri(Intent.URI_INTENT_SCHEME)));  // One adapter per widget.
            views.setRemoteAdapter(R.id.list, service);
        }
        // Rows fill in their own to-do; the template must stay mutable for that.
        views.setPendingIntentTemplate(R.id.list, PendingIntent.getBroadcast(context, 4000 + id,
                new Intent(context, Checklist.class).setAction(TICK).putExtra(AppWidgetManager.EXTRA_APPWIDGET_ID, id),
                PendingIntent.FLAG_MUTABLE | PendingIntent.FLAG_UPDATE_CURRENT));
        return views;
    }

    /** Builds the checklist rows synchronously for API 31+ RemoteCollectionItems (no ListService IPC round-trip). */
    @SuppressLint("NewApi")
    private static RemoteViews.RemoteCollectionItems checklistItems(
            Context context, Palette.Schemes schemes, Ticks.Checklist list, boolean small, boolean pixel) {
        RemoteViews.RemoteCollectionItems.Builder builder = new RemoteViews.RemoteCollectionItems.Builder()
                .setHasStableIds(true)
                .setViewTypeCount(4);
        if (!small && list.allDone()) {
            builder.addItem(ITEM_ID_ALL_DONE, checklistAllDoneRow(context, schemes, list, pixel));
        }
        for (JSONObject task : list.open) {
            builder.addItem(taskItemId(task.optString("id")), checklistRow(context, schemes, task, list.date, small, pixel));
        }
        if (!list.done.isEmpty()) {
            builder.addItem(ITEM_ID_DONE_HEADER, checklistDoneHeaderRow(context, schemes, list.done.size(), pixel));
        }
        for (JSONObject task : list.done) {
            builder.addItem(taskItemId(task.optString("id")), checklistRow(context, schemes, task, list.date, small, pixel));
        }
        return builder.build();
    }

    /** Builds checklist rows as a List for the API 26–30 ListService fallback. */
    static void buildChecklistRows(
            Context context, Palette.Schemes schemes, Ticks.Checklist list, boolean small, boolean pixel, List<RemoteViews> out) {
        if (!small && list.allDone()) out.add(checklistAllDoneRow(context, schemes, list, pixel));
        for (JSONObject task : list.open) out.add(checklistRow(context, schemes, task, list.date, small, pixel));
        if (!list.done.isEmpty()) out.add(checklistDoneHeaderRow(context, schemes, list.done.size(), pixel));
        for (JSONObject task : list.done) out.add(checklistRow(context, schemes, task, list.date, small, pixel));
    }

    private static RemoteViews checklistAllDoneRow(Context context, Palette.Schemes schemes, Ticks.Checklist list, boolean pixel) {
        RemoteViews row = new RemoteViews(context.getPackageName(), R.layout.row_check_note);
        row.setImageViewResource(R.id.card_fill, pixel ? R.drawable.note_square : R.drawable.round_tile);
        Palette.tint(row, schemes, R.id.card_fill, p -> p.surface);
        Palette.text(row, schemes, R.id.title, p -> p.ink);
        Palette.text(row, schemes, R.id.text, p -> p.muted);
        row.setTextViewText(R.id.title, context.getString(R.string.checklist_all_done));
        boolean routines = false;
        for (JSONObject task : list.done) routines |= "routine".equals(task.optString("kind"));
        shownText(row, R.id.text, routines ? context.getString(R.string.checklist_all_done_routines) : "");
        return row;
    }

    private static RemoteViews checklistDoneHeaderRow(Context context, Palette.Schemes schemes, int doneCount, boolean pixel) {
        RemoteViews chip = new RemoteViews(context.getPackageName(), R.layout.row_check_done);
        chip.setImageViewResource(R.id.card_fill, pixel ? R.drawable.note_square : R.drawable.round_pill);
        Palette.tint(chip, schemes, R.id.card_fill, p -> p.surface);
        Palette.text(chip, schemes, R.id.text, p -> p.muted);
        chip.setTextViewText(R.id.text, context.getString(R.string.checklist_done, doneCount));
        return chip;
    }

    @SuppressLint("NewApi")
    private static RemoteViews checklistRow(
            Context context, Palette.Schemes schemes, JSONObject task, String date, boolean small, boolean pixel) {
        boolean v31 = Build.VERSION.SDK_INT >= Build.VERSION_CODES.S;
        int layout;
        if (v31) {
            layout = small ? (pixel ? R.layout.row_check_small_pixel : R.layout.row_check_small)
                    : (pixel ? R.layout.row_check_pixel : R.layout.row_check);
        } else {
            layout = small ? R.layout.row_check_small : R.layout.row_check;
        }
        RemoteViews row = new RemoteViews(context.getPackageName(), layout);
        if (!v31) row.setImageViewResource(R.id.card_fill, pixel ? R.drawable.note_square : R.drawable.round_tile);
        Palette.tint(row, schemes, R.id.card_fill, p -> p.surface);

        boolean done = task.optBoolean("done");
        String titleText = task.optString("text");
        row.setTextViewText(R.id.title, struck(titleText, done));
        // Done rows fade, as on the website; RemoteViews can't set a view's alpha everywhere, so their text mutes.
        Palette.text(row, schemes, R.id.title, done ? (p -> p.muted) : (p -> p.ink));
        Palette.text(row, schemes, R.id.waiting, p -> p.muted);
        // Small widgets already show "Not sent yet" in their footer, leaving more room for titles at 2×2.
        shownText(row, R.id.waiting, !small && task.optBoolean("waiting") ? context.getString(R.string.checklist_waiting) : "");

        if (!small) {
            Palette.text(row, schemes, R.id.time, done ? (p -> p.muted) : (p -> p.accentText));
            Palette.text(row, schemes, R.id.meta, p -> p.muted);
            String time = time(context, task), meta = meta(context, task);
            SpannableString timed = new SpannableString(time);
            if (!done) timed.setSpan(new StyleSpan(Typeface.BOLD), 0, time.length(), Spanned.SPAN_EXCLUSIVE_EXCLUSIVE);
            row.setTextViewText(R.id.time, timed);
            row.setViewVisibility(R.id.time, time.isEmpty() ? View.GONE : View.VISIBLE);
            shownText(row, R.id.meta, !time.isEmpty() && !meta.isEmpty() ? "· " + meta : meta);
            row.setViewVisibility(R.id.line, time.isEmpty() && meta.isEmpty() ? View.GONE : View.VISIBLE);
        }

        Intent fillIn = new Intent().putExtra("id", task.optString("id")).putExtra("date", date);
        String actionLabel = context.getString(done ? R.string.widget_tick_open : R.string.widget_tick_done, titleText);
        if (v31) {
            row.setCompoundButtonChecked(R.id.check, done);
            Palette.tintList(row, schemes, R.id.check, "setButtonTintList", p -> p.accent);
            row.setContentDescription(R.id.check, actionLabel);
            row.setOnCheckedChangeResponse(R.id.check, RemoteViews.RemoteResponse.fromFillInIntent(fillIn));
        } else {
            box(row, schemes, done, pixel);
            row.setContentDescription(R.id.row, actionLabel);
            row.setOnClickFillInIntent(R.id.row, fillIn);
        }
        return row;
    }

    private static void shownText(RemoteViews row, int id, String text) {
        row.setTextViewText(id, text);
        row.setViewVisibility(id, text.isEmpty() ? View.GONE : View.VISIBLE);
    }

    /** A message in place of the checklist list (unlinked or loading). */
    private static void checklistMessage(RemoteViews views, String title, String text) {
        views.setViewVisibility(R.id.message, View.VISIBLE);
        views.setViewVisibility(R.id.list, View.GONE);
        views.setViewVisibility(R.id.note, View.GONE);
        views.setViewVisibility(R.id.message_title, title.isEmpty() ? View.GONE : View.VISIBLE);
        views.setTextViewText(R.id.message_title, title);
        views.setTextViewText(R.id.message_text, text);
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
        boolean pixel = Palette.pixel(context);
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
            views.setViewVisibility(R.id.count, View.GONE);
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
        if ("ready".equals(state) && showsCountPill(size(context, id))) {
            if (news) countPill(context, views, schemes, pixel, countNewsStories(edition), R.plurals.widget_count_stories);
            else countPill(context, views, schemes, pixel, countBriefingSections(edition), R.plurals.widget_count_sections);
        } else {
            views.setViewVisibility(R.id.count, View.GONE);
        }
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
        if (past < 0 || (only == WeatherChart.Kind.AIR && !frame.hasAir())) {
            message(views, context.getString(data == null ? R.string.weather_loading : R.string.weather_unavailable));
            return views;
        }
        views.setViewVisibility(R.id.message, View.GONE);
        int width = size[0], height = size[1];
        int topics = frame.hasAir() ? 3 : 2;
        // A single topic stacks its chart under the headline; the details widget puts each chart beside it.
        // What is left after the text decides the chart's size; too little hides it.
        int chartWidth = only != null ? width - 44 : (width - 48) * 3 / 5;
        int chart = only != null ? Math.min(180, height - 112) : Math.min(120, (height - 82) / topics - 20);
        float density = context.getResources().getDisplayMetrics().density;
        for (WeatherChart.Kind kind : WeatherChart.Kind.values()) {
            if ((only != null && kind != only) || (kind == WeatherChart.Kind.AIR && !frame.hasAir())) continue;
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
                boolean showChart = chart >= 56 && (kind != WeatherChart.Kind.AIR || frame.air != null);
                tile.setViewVisibility(R.id.tile_chart, showChart ? View.VISIBLE : View.GONE);
                if (showChart) {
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

    /** Orientation-aware widget size in dp, falling back cleanly when a launcher omits either bound. */
    static int[] currentSize(Context context, int id) {
        Bundle options = AppWidgetManager.getInstance(context).getAppWidgetOptions(id);
        boolean landscape = context.getResources().getConfiguration().orientation == Configuration.ORIENTATION_LANDSCAPE;
        return resolveSize(
                options.getInt(AppWidgetManager.OPTION_APPWIDGET_MIN_WIDTH, 0),
                options.getInt(AppWidgetManager.OPTION_APPWIDGET_MAX_WIDTH, 0),
                options.getInt(AppWidgetManager.OPTION_APPWIDGET_MIN_HEIGHT, 0),
                options.getInt(AppWidgetManager.OPTION_APPWIDGET_MAX_HEIGHT, 0),
                landscape);
    }

    static int[] resolveSize(int minWidth, int maxWidth, int minHeight, int maxHeight, boolean landscape) {
        int width = landscape ? (maxWidth > 0 ? maxWidth : minWidth) : (minWidth > 0 ? minWidth : maxWidth);
        int height = landscape ? (minHeight > 0 ? minHeight : maxHeight) : (maxHeight > 0 ? maxHeight : minHeight);
        return new int[] {width > 0 ? width : 250, height > 0 ? height : 250};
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
            int[] levels = {R.string.weather_aqi_good, R.string.weather_aqi_moderate, R.string.weather_aqi_sensitive,
                    R.string.weather_aqi_unhealthy, R.string.weather_aqi_very_unhealthy, R.string.weather_aqi_hazardous};
            String level = context.getString(levels[frame.airLevel(past)]);
            if (frame.air == null && frame.airNowUs != null) {
                String sub = frame.airNowCn != null
                        ? context.getString(R.string.weather_aqi_now_cn, frame.airNowUs, frame.airNowCn)
                        : context.getString(R.string.weather_aqi_now, frame.airNowUs);
                return new String[] {level, sub};
            }
            int low = frame.airLow(past), high = frame.airHigh(past);
            String span = low == high ? String.valueOf(low) : low + "–" + high;
            return new String[] {level,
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
