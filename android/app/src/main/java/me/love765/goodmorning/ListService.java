package me.love765.goodmorning;

import android.content.Context;
import android.content.Intent;
import android.net.Uri;
import android.text.SpannableString;
import android.text.Spanned;
import android.text.style.StrikethroughSpan;
import android.view.View;
import android.widget.RemoteViews;
import android.widget.RemoteViewsService;

import org.json.JSONArray;
import org.json.JSONObject;

import java.util.ArrayList;
import java.util.List;

/** Rows for the schedule and briefing widgets, built from the cached summary in the account's colors. */
public class ListService extends RemoteViewsService {
    @Override
    public RemoteViewsFactory onGetViewFactory(Intent intent) {
        return new Rows(getApplicationContext(), intent.getStringExtra("kind"),
                intent.getIntExtra(android.appwidget.AppWidgetManager.EXTRA_APPWIDGET_ID, 0));
    }

    private static final class Rows implements RemoteViewsFactory {
        private static final int[][] SLOTS = {
                {R.id.event1, R.id.bar1, R.id.time1, R.id.text1},
                {R.id.event2, R.id.bar2, R.id.time2, R.id.text2},
                {R.id.event3, R.id.bar3, R.id.time3, R.id.text3}};
        private final Context base;
        private final String kind;
        private final int widget;
        private final List<RemoteViews> rows = new ArrayList<>();
        private Context context;
        private Palette.Schemes schemes;

        Rows(Context context, String kind, int widget) {
            this.base = context;
            this.kind = kind;
            this.widget = widget;
        }

        @Override
        public void onDataSetChanged() {
            rows.clear();
            context = Language.apply(base);  // The language may have changed since the last rows.
            schemes = Palette.of(context);
            if ("briefing".equals(kind) || "news".equals(kind)) {
                briefing("news".equals(kind));
                return;
            }
            JSONObject data = Sync.cached(context);
            if ("today".equals(kind) || "checklist".equals(kind)) {
                JSONObject day = Sync.today(data, Sync.clock(context));
                if (day == null) return;
                if ("today".equals(kind)) today(day);
                else checklist(Ticks.checklist(day, Ticks.load(context), System.currentTimeMillis()));
                return;
            }
            JSONObject schedule = data.optJSONObject("schedule");
            JSONArray days = schedule == null ? null : schedule.optJSONArray("days");
            if (days == null || days.length() == 0) return;
 for (int offset = 0; offset < days.length(); offset++) day(days.optJSONObject(offset), offset);
        }

        private void today(JSONObject day) {
            JSONArray events = day.optJSONArray("events");
            JSONArray tasks = day.optJSONArray("tasks");
            String page = "/schedule?view=day";
            if (events.length() == 0 && tasks.length() == 0) return;  // The empty view says so.
            for (int i = 0; i < events.length(); i++) {
                JSONObject event = events.optJSONObject(i);
                RemoteViews row = card(R.layout.row_event, page);
                Palette.tint(row, schemes, R.id.bar, event.optBoolean("tbc") ? (p -> p.line) : (p -> p.accent));
                Palette.text(row, schemes, R.id.time, p -> p.accent);
                Palette.text(row, schemes, R.id.text, p -> p.ink);
                Palette.text(row, schemes, R.id.detail, p -> p.muted);
                row.setTextViewText(R.id.time, time(event));
                row.setTextViewText(R.id.text, event.optString("subject"));
                String detail = detail(event);
                row.setTextViewText(R.id.detail, detail);
                row.setViewVisibility(R.id.detail, detail.isEmpty() ? View.GONE : View.VISIBLE);
                rows.add(row);
            }
            if (tasks.length() > 0) rows.add(section(R.drawable.desk_secretary, R.string.section_todos, page));
            for (int i = 0; i < tasks.length(); i++) {
                JSONObject task = tasks.optJSONObject(i);
                boolean done = task.optBoolean("done");
                RemoteViews row = card(R.layout.row_todo, page);
                Palette.text(row, schemes, R.id.mark, p -> p.accent);
                Palette.text(row, schemes, R.id.text, done ? (p -> p.muted) : (p -> p.ink));
                row.setTextViewText(R.id.mark, done ? "✓" : "○");
                if (Ticks.tickable(task, day.optString("date"), day.optString("date"))) {
                    row.setOnClickFillInIntent(R.id.mark, new Intent().putExtra("id", task.optString("id"))
                            .putExtra("date", day.optString("date")).putExtra("revision", task.optInt("revision")).putExtra("done", !done));
                    row.setContentDescription(R.id.mark, context.getString(done ? R.string.widget_tick_open : R.string.widget_tick_done,
                            task.optString("text")));
                }
                SpannableString text = new SpannableString(task.optString("text"));
                if (done) text.setSpan(new StrikethroughSpan(), 0, text.length(), Spanned.SPAN_EXCLUSIVE_EXCLUSIVE);
                row.setTextViewText(R.id.text, text);
                // A tap the server hasn't confirmed yet says so, as in the Today widget.
                shown(row, R.id.waiting, task.optBoolean("waiting") ? context.getString(R.string.checklist_waiting) : "");
                Palette.text(row, schemes, R.id.waiting, p -> p.muted);
                rows.add(row);
            }
        }

        private void day(JSONObject day, int offset) {
            String page = "/schedule?view=day&day=" + offset;
            // On flat schemes the days' cards take the wash color, so they still stand apart.
            RemoteViews row = view(R.layout.row_day, page);
            Palette.tint(row, schemes, R.id.card_fill, p -> p.scene == 0 ? p.wash : p.surface);
            String date = day.optString("date");
            // Today's date sits in a filled circle, as in the website's week header.
            Palette.tint(row, schemes, R.id.circle, offset == 0 ? (p -> p.ink) : (p -> p.surface));
            Palette.text(row, schemes, R.id.number, offset == 0 ? (p -> p.surface) : (p -> p.ink));
            Palette.text(row, schemes, R.id.weekday, offset == 0 ? (p -> p.ink) : (p -> p.muted));
            Palette.text(row, schemes, R.id.note, p -> p.muted);
            row.setTextViewText(R.id.weekday, Widgets.day(context, date, "EEE").toUpperCase(Language.of(context)));
            row.setTextViewText(R.id.number, String.valueOf(Integer.parseInt(date.substring(8))));
            JSONArray events = day.optJSONArray("events");
            JSONArray tasks = day.optJSONArray("tasks");
            for (int i = 0; i < SLOTS.length; i++) {
                int[] slot = SLOTS[i];
                JSONObject event = events.optJSONObject(i);
                row.setViewVisibility(slot[0], event == null ? View.GONE : View.VISIBLE);
                if (event == null) continue;
                Palette.tint(row, schemes, slot[1], event.optBoolean("tbc") ? (p -> p.line) : (p -> p.accent));
                Palette.text(row, schemes, slot[2], p -> p.accent);
                Palette.text(row, schemes, slot[3], p -> p.ink);
                row.setTextViewText(slot[2], time(event));
                row.setTextViewText(slot[3], event.optString("subject"));
            }
            List<String> notes = new ArrayList<>();
            if (events.length() > SLOTS.length) notes.add(context.getString(R.string.widget_more, events.length() - SLOTS.length));
            if (tasks.length() > 0) {
                int done = 0;
                for (int i = 0; i < tasks.length(); i++) if (tasks.optJSONObject(i).optBoolean("done")) done++;
                notes.add(context.getString(R.string.widget_tasks, done, tasks.length()));
            }
            if (events.length() == 0 && tasks.length() == 0) notes.add(context.getString(R.string.widget_free));
            row.setTextViewText(R.id.note, String.join(" · ", notes));
            row.setViewVisibility(R.id.note, notes.isEmpty() ? View.GONE : View.VISIBLE);
            rows.add(row);
        }

        /**
         * The Today widget's list: an all-done note, open rows, then "Done · N" and the done rows. A whole row
         * ticks; it flips in place and moves only once its Undo ends (Ticks.checklist).
         */
        private void checklist(Ticks.Checklist list) {
            boolean pixel = Palette.pixel(context);
            if (list.allDone()) {
                RemoteViews row = new RemoteViews(context.getPackageName(), R.layout.row_check_note);
                solid(row, pixel);
                Palette.text(row, schemes, R.id.title, p -> p.ink);
                Palette.text(row, schemes, R.id.text, p -> p.muted);
                row.setTextViewText(R.id.title, context.getString(R.string.checklist_all_done));
                boolean routines = false;
                for (JSONObject task : list.done) routines |= "routine".equals(task.optString("kind"));
                shown(row, R.id.text, routines ? context.getString(R.string.checklist_all_done_routines) : "");
                rows.add(row);
            }
            for (JSONObject task : list.open) rows.add(check(task, list.date, pixel));
            if (!list.done.isEmpty()) {
                RemoteViews chip = new RemoteViews(context.getPackageName(), R.layout.row_check_done);
                Palette.tint(chip, schemes, R.id.card_fill, p -> p.surface);
                if (pixel) chip.setImageViewResource(R.id.card_fill, R.drawable.note_square);
                Palette.text(chip, schemes, R.id.text, p -> p.muted);
                chip.setTextViewText(R.id.text, context.getString(R.string.checklist_done, list.done.size()));
                rows.add(chip);
            }
            for (JSONObject task : list.done) rows.add(check(task, list.date, pixel));
        }

        private RemoteViews check(JSONObject task, String date, boolean pixel) {
            RemoteViews row = new RemoteViews(context.getPackageName(), R.layout.row_check);
            solid(row, pixel);
            Widgets.box(row, schemes, task.optBoolean("done"), pixel);
            boolean done = task.optBoolean("done");
            String title = task.optString("text");
            SpannableString text = new SpannableString(title);
            if (done) text.setSpan(new StrikethroughSpan(), 0, text.length(), Spanned.SPAN_EXCLUSIVE_EXCLUSIVE);
            row.setTextViewText(R.id.title, text);
            // Done rows fade, as on the website; RemoteViews can't set a view's alpha everywhere, so their text mutes.
            Palette.text(row, schemes, R.id.title, done ? (p -> p.muted) : (p -> p.ink));
            Palette.text(row, schemes, R.id.meta, p -> p.muted);
            Palette.text(row, schemes, R.id.waiting, p -> p.muted);
            shown(row, R.id.meta, Widgets.meta(context, task));
            shown(row, R.id.waiting, task.optBoolean("waiting") ? context.getString(R.string.checklist_waiting) : "");
            row.setContentDescription(R.id.row, context.getString(done ? R.string.widget_tick_open : R.string.widget_tick_done, title));
            row.setOnClickFillInIntent(R.id.row, new Intent().putExtra("id", task.optString("id")).putExtra("date", date));
            return row;
        }

        /** Rows and notes on solid cards, so text stays readable over busy scenery; square in Pixel style. */
        private void solid(RemoteViews row, boolean pixel) {
            if (pixel) row.setImageViewResource(R.id.card_fill, R.drawable.note_square);
            Palette.tint(row, schemes, R.id.card_fill, p -> p.surface);
        }

        /** The saved briefing in reading order; the news widget keeps only its news sections. */
        private void briefing(boolean news) {
            String edition = news ? "gm" : Widgets.edition(context, widget);
            JSONObject briefings = Sync.cached(context).optJSONObject("briefings");
            JSONObject editions = briefings == null ? null : briefings.optJSONObject("editions");
            JSONObject document = editions == null ? null : editions.optJSONObject(edition);
            if (document == null || !"ready".equals(document.optString("state"))) return;  // The empty view explains.
            String page = "/" + edition + (news ? "?section=news" : "");
            if (!news) {
                heading(document.optString("greeting"), document.optString("opening"), page);
            }
            JSONArray sections = document.optJSONArray("sections");
            for (int i = 0; sections != null && i < sections.length(); i++) {
                JSONObject section = sections.optJSONObject(i);
                if (news && !"news".equals(section.optString("type"))) continue;
                heading(section.optString("title"), section.optString("note"), page);
                JSONArray items = section.optJSONArray("rows");
                for (int j = 0; items != null && j < items.length(); j++) {
                    JSONObject item = items.optJSONObject(j);
                    String style = item.optString("style");
                    if ("heading".equals(style)) {
                        RemoteViews row = card(R.layout.row_category, page);
                        row.setTextViewText(R.id.text, item.optString("title").toUpperCase(Language.of(context)));
                        Palette.text(row, schemes, R.id.text, p -> p.accent);
                        Palette.tint(row, schemes, R.id.rule, p -> p.line);
                        rows.add(row);
                    } else if ("story".equals(style)) {
                        RemoteViews row = view(R.layout.row_story, page);
                        // Flat schemes set stories apart from the card in its wash color, as before.
                        Palette.tint(row, schemes, R.id.card_fill, p -> p.scene == 0 ? p.wash : p.surface);
                        Palette.text(row, schemes, R.id.title, p -> p.ink);
                        Palette.text(row, schemes, R.id.text, p -> p.muted);
                        Palette.text(row, schemes, R.id.source, p -> p.accent);
                        shown(row, R.id.title, item.optString("title"));
                        shown(row, R.id.text, item.optString("text"));
                        String source = item.optString("source");
                        shown(row, R.id.source, source.isEmpty() ? "" : source + "  ↗");
                        rows.add(row);
                    } else if ("text".equals(style)) {
                        paragraph(item.optString("text"), page);
                    } else {
                        RemoteViews row = card(R.layout.row_item, page);
                        Palette.text(row, schemes, R.id.side, p -> p.accent);
                        Palette.text(row, schemes, R.id.title, p -> p.ink);
                        Palette.text(row, schemes, R.id.text, p -> p.muted);
                        shown(row, R.id.side, item.optString("side"));
                        shown(row, R.id.title, item.optString("title"));
                        shown(row, R.id.text, item.optString("text"));
                        rows.add(row);
                    }
                }
            }
            if (!news && !document.optString("closing").isEmpty()) paragraph(document.optString("closing"), page);
        }

        private void heading(String title, String note, String page) {
            RemoteViews row = card(R.layout.row_heading, page);
            Palette.text(row, schemes, R.id.title, p -> p.ink);
            Palette.text(row, schemes, R.id.text, p -> p.muted);
            shown(row, R.id.title, title);
            shown(row, R.id.text, note);
            rows.add(row);
        }

        private void paragraph(String text, String page) {
            RemoteViews row = card(R.layout.row_text, page);
            Palette.text(row, schemes, R.id.text, p -> p.ink);
            row.setTextViewText(R.id.text, text);
            rows.add(row);
        }

        private static void shown(RemoteViews row, int id, String text) {
            row.setTextViewText(id, text);
            row.setViewVisibility(id, text.isEmpty() ? View.GONE : View.VISIBLE);
        }

        private RemoteViews section(int icon, int label, String page) {
            RemoteViews row = card(R.layout.row_section, page);
            row.setImageViewResource(R.id.icon, icon);
            row.setTextViewText(R.id.text, context.getString(label));
            Palette.text(row, schemes, R.id.text, p -> p.muted);
            return row;
        }

        /** A row on its own see-through card in the widget's color, so it reads over scenery; unseen on flat schemes. */
        private RemoteViews card(int layout, String page) {
            RemoteViews row = view(layout, page);
            Palette.tint(row, schemes, R.id.card_fill, p -> p.surface);
            return row;
        }

        private RemoteViews view(int layout, String page) {
            RemoteViews row = new RemoteViews(context.getPackageName(), layout);
            row.setOnClickFillInIntent(R.id.row, new Intent().setData(Uri.parse(Server.get(context) + page)));
            return row;
        }

        private String time(JSONObject event) {
            if (event.optBoolean("tbc")) return context.getString(R.string.widget_tbc);
            if (event.optBoolean("all_day")) return context.getString(R.string.widget_all_day);
            return event.optString("time").isEmpty() ? "…" : event.optString("time");
        }

        private String detail(JSONObject event) {
            String place = event.optString("location");
            if (event.optString("end").isEmpty()) return place;
            String until = context.getString(R.string.widget_until, event.optString("end"));
            return place.isEmpty() ? until : until + " · " + place;
        }

        @Override public void onCreate() {}
        @Override public void onDestroy() { rows.clear(); }
        @Override public int getCount() { return rows.size(); }
        @Override public RemoteViews getViewAt(int position) { return rows.get(position); }
        @Override public RemoteViews getLoadingView() { return null; }
        @Override public int getViewTypeCount() { return 12; }
        @Override public long getItemId(int position) { return position; }
        @Override public boolean hasStableIds() { return false; }
    }
}
