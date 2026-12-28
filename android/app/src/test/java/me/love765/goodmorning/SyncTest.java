package me.love765.goodmorning;

import static org.junit.Assert.assertEquals;
import static org.junit.Assert.assertFalse;
import static org.junit.Assert.assertNull;
import static org.junit.Assert.assertSame;
import static org.junit.Assert.assertTrue;

import org.json.JSONArray;
import org.json.JSONObject;
import org.junit.Test;

import java.lang.reflect.Field;
import java.time.Instant;
import java.time.ZoneId;
import java.util.HashSet;
import java.util.Set;

public class SyncTest {
    private static JSONObject summary() throws Exception {
        JSONArray tasks = new JSONArray()
                .put(new JSONObject().put("text", "Pick up a parcel").put("done", false).put("kind", "todo").put("id", "task_a").put("revision", 2))
                .put(new JSONObject().put("text", "Stretch").put("done", false).put("kind", "routine").put("id", "cu_b").put("revision", 5))
                .put(new JSONObject().put("text", "Report due").put("done", false).put("kind", "deadline"));
        JSONArray tomorrow = new JSONArray()
                .put(new JSONObject().put("text", "Stretch").put("done", false).put("kind", "routine").put("id", "cu_b").put("revision", 5));
        JSONArray days = new JSONArray()
                .put(new JSONObject().put("date", "2026-10-13").put("events", new JSONArray()).put("tasks", tasks))
                .put(new JSONObject().put("date", "2026-10-14").put("events", new JSONArray()).put("tasks", tomorrow));
        return new JSONObject().put("schedule", new JSONObject().put("timezone", "Europe/London").put("days", days));
    }

    private static JSONObject task(JSONObject data, int index) throws Exception {
        return data.getJSONObject("schedule").getJSONArray("days").getJSONObject(0).getJSONArray("tasks").getJSONObject(index);
    }

    private static final String TODAY = "2026-10-13";
    private static final String TOMORROW = "2026-10-14";

    private static JSONObject day(JSONObject data, int index) throws Exception {
        return data.getJSONObject("schedule").getJSONArray("days").getJSONObject(index);
    }

    private static JSONObject stretch(JSONObject data, int day) throws Exception {
        return day(data, day).getJSONArray("tasks").getJSONObject(day == 0 ? 1 : 0);
    }

    @Test
    public void waitingTapsCancelOutAndGoOutInOrderWithTheLatestRevision() throws Exception {
        JSONObject state = new JSONObject();
        // An unsent tap and its opposite cancel out: nothing goes out.
        Ticks.tap(state, task(summary(), 0), TODAY, "key-one-0000000000", 0, false);
        Ticks.tap(state, task(Ticks.apply(summary(), state), 0), TODAY, "key-two-0000000000", 0, false);
        assertNull(Ticks.next(state));
        assertFalse(task(Ticks.apply(summary(), state), 0).getBoolean("done"));

        assertTrue(Ticks.tap(state, task(Ticks.apply(summary(), state), 0), TODAY, "key-three-00000000", 0, false));
        JSONObject body = Ticks.next(state);
        assertEquals("task_a", body.getString("id"));
        assertEquals(TODAY, body.getString("date"));
        assertTrue(body.getBoolean("done"));
        assertEquals(2, body.getInt("revision"));
        assertEquals("key-three-00000000", body.getString("key"));
        // Once it may have reached the server, the opposite tap waits behind it instead of cancelling it.
        assertFalse(Ticks.tap(state, task(Ticks.apply(summary(), state), 0), TODAY, "key-four-000000000", 0, false));
        assertTrue(task(Ticks.apply(summary(), state), 0).getBoolean("waiting"));
        Ticks.confirmed(state, new JSONObject().put("done", true).put("revision", 3));
        JSONObject second = Ticks.next(state);
        assertFalse(second.getBoolean("done"));
        assertEquals(3, second.getInt("revision"));
        assertEquals("key-four-000000000", second.getString("key"));
        Ticks.confirmed(state, new JSONObject().put("done", false).put("revision", 4));
        assertNull(Ticks.next(state));
        JSONObject shown = task(Ticks.apply(summary(), state), 0);
        assertEquals(4, shown.getInt("revision"));
        assertFalse(shown.getBoolean("waiting"));
    }

    @Test
    public void aTimedOutRequestIsRetriedExactlyEvenWhenANewerRevisionArrives() throws Exception {
        // The server saved the tap but its answer timed out; a summary with the saved revision came in between.
        JSONObject state = new JSONObject();
        Ticks.tap(state, task(summary(), 0), TODAY, "key-one-0000000000", 0, true);
        JSONObject sent = new JSONObject(Ticks.next(state).toString());
        JSONObject saved = summary();
        task(saved, 0).put("done", true).put("revision", 3);
        Ticks.prune(state, saved);
        assertEquals(sent.toString(), Ticks.next(state).toString());  // Same key and revision: the server recognises it.
        Ticks.confirmed(state, new JSONObject().put("done", true).put("revision", 3));
        assertTrue(task(Ticks.apply(saved, state), 0).getBoolean("done"));
    }

    @Test
    public void aRoutinesTapsAcrossTheDayTurnShareOneRevisionInOrder() throws Exception {
        // Yesterday's tap waited offline; after 04:00 the same routine is tapped on the new day.
        JSONObject state = new JSONObject();
        Ticks.tap(state, stretch(summary(), 0), TODAY, "key-yesterday-0000", 0, true);
        Ticks.tap(state, stretch(Ticks.apply(summary(), state), 1), TOMORROW, "key-today-00000000", 0, true);
        JSONObject first = Ticks.next(state);
        assertEquals(TODAY, first.getString("date"));
        assertEquals(5, first.getInt("revision"));
        Ticks.confirmed(state, new JSONObject().put("done", true).put("revision", 6));
        JSONObject second = Ticks.next(state);
        assertEquals(TOMORROW, second.getString("date"));
        assertEquals(6, second.getInt("revision"));  // Not the 5 both days were cached with.
        JSONObject shown = Ticks.apply(summary(), state);
        assertTrue(stretch(shown, 0).getBoolean("done"));
        assertTrue(stretch(shown, 1).getBoolean("waiting"));
        assertEquals(6, stretch(shown, 1).getInt("revision"));
    }

    @Test
    public void aRefusedTapPutsOnlyItsRowBackWithTheServersReasonForThatDay() throws Exception {
        // The parcel changed elsewhere: its tap is refused; the routine's tap behind it still goes out.
        JSONObject state = new JSONObject();
        Ticks.tap(state, task(summary(), 0), TODAY, "key-one-0000000000", 0, false);
        Ticks.next(state);
        Ticks.tap(state, task(Ticks.apply(summary(), state), 0), TODAY, "key-two-0000000000", 0, false);
        Ticks.tap(state, stretch(summary(), 0), TODAY, "key-three-00000000", 0, true);
        Ticks.refused(state, "This task changed.", 0, TODAY);
        assertEquals("cu_b", Ticks.next(state).getString("id"));
        JSONObject shown = task(Ticks.apply(summary(), state), 0);
        assertFalse(shown.getBoolean("done"));
        assertFalse(shown.getBoolean("waiting"));
        assertEquals("“Pick up a parcel”: This task changed.", Ticks.note(state, 1, TODAY, true));
        assertEquals("This task changed.", Ticks.note(state, 1, TODAY, false));  // Beside the row itself.
        assertEquals("", Ticks.note(state, 1, TOMORROW, true));  // Gone once the day turns,
        assertEquals("", Ticks.note(state, Ticks.NOTE, TODAY, true));  // or after ten minutes.
        assertNull(Ticks.undo(state, 1));
    }

    @Test
    public void afterARefusalTheToDosOtherTapsWaitForTheNextSummarysRevision() throws Exception {
        // Today's and tomorrow's Stretch were ticked; today's was refused, so revision 5 is out of date.
        JSONObject state = new JSONObject();
        Ticks.tap(state, stretch(summary(), 0), TODAY, "key-one-0000000000", 0, true);
        Ticks.tap(state, stretch(summary(), 1), TOMORROW, "key-two-0000000000", 0, true);
        Ticks.next(state);
        Ticks.refused(state, "Changed.", 0, TODAY);
        assertNull(Ticks.next(state));
        JSONObject fresh = summary();
        stretch(fresh, 0).put("revision", 6);
        stretch(fresh, 1).put("revision", 6);
        Ticks.prune(state, fresh);
        JSONObject body = Ticks.next(state);
        assertEquals(TOMORROW, body.getString("date"));
        assertEquals(6, body.getInt("revision"));
    }

    @Test
    public void aLateAnswerNeverLowersTheKnownRevision() throws Exception {
        JSONObject state = new JSONObject();
        Ticks.tap(state, task(summary(), 0), TODAY, "key-one-0000000000", 0, true);
        Ticks.next(state);
        JSONObject newer = summary();
        task(newer, 0).put("revision", 4);  // Edited elsewhere after this save, and fetched before its answer.
        Ticks.prune(state, newer);
        Ticks.confirmed(state, new JSONObject().put("done", true).put("revision", 3));
        assertEquals(4, state.getJSONObject("revisions").getInt("task_a"));
    }

    @Test
    public void everyJobHasItsOwnId() throws Exception {
        // Android keeps one pending job per ID, so a shared ID silently replaces the other job.
        Set<Integer> ids = new HashSet<>();
        for (Field field : Jobs.class.getDeclaredFields()) {
            if (field.getType() == int.class) assertTrue(field.getName(), ids.add(field.getInt(null)));
        }
        assertEquals(11, ids.size());
    }

    @Test
    public void everyTapSchedulesItsOwnJobWhileTheRetryJobIsScheduledOnce() {
        // A tap job that just found the queue empty can still be pending; a new tap must not count on it.
        assertTrue(Ticks.schedules(Jobs.TAP, true, true));
        assertFalse(Ticks.schedules(Jobs.TICKS, true, true));
        assertTrue(Ticks.schedules(Jobs.TICKS, true, false));
        assertFalse(Ticks.schedules(Jobs.TAP, false, false));
    }

    @Test
    public void aConfirmedRevisionHoldsUntilASummaryCarriesIt() throws Exception {
        JSONObject state = new JSONObject();
        Ticks.tap(state, task(summary(), 0), TODAY, "key-one-0000000000", 0, true);
        Ticks.next(state);
        Ticks.confirmed(state, new JSONObject().put("done", true).put("revision", 3));
        Ticks.prune(state, summary());  // A summary fetched before the save still has revision 2.
        assertEquals(3, task(Ticks.apply(summary(), state), 0).getInt("revision"));
        assertTrue(task(Ticks.apply(summary(), state), 0).getBoolean("done"));
        JSONObject fresh = summary();
        task(fresh, 0).put("done", true).put("revision", 3);
        Ticks.prune(state, fresh);
        assertEquals(0, state.getJSONObject("items").length());
        assertEquals(0, state.getJSONObject("revisions").length());
    }

    @Test
    public void rowsStayPutUntilTheUndoEndsAndRoutinesComeFirst() throws Exception {
        JSONObject state = new JSONObject();
        Ticks.tap(state, task(summary(), 0), TODAY, "key-one-0000000000", 1000, false);
        JSONObject day = day(Ticks.apply(summary(), state), 0);
        Ticks.Checklist during = Ticks.checklist(day, state, 1000 + Ticks.UNDO - 1);
        assertEquals("cu_b", during.open.get(0).getString("id"));
        assertEquals("task_a", during.open.get(1).getString("id"));  // Done, but still where it was tapped.
        assertEquals(1, during.finished);
        assertEquals(2, during.total);  // The deadline is not part of the list.
        Ticks.Checklist after = Ticks.checklist(day, state, 1000 + Ticks.UNDO);
        assertEquals(1, after.open.size());
        assertEquals("task_a", after.done.get(0).getString("id"));
        assertTrue(after.done.get(0).getBoolean("waiting"));  // Still not confirmed once the Undo has gone.
    }

    @Test
    public void timedRowsComeFirstInTimeOrderThenRoutinesThenToDos() throws Exception {
        JSONArray tasks = new JSONArray();
        String[][] rows = {
            {"Pick up a parcel", "todo", ""}, {"Take vitamins", "routine", ""}, {"Walk the dog", "routine", "evening"},
            {"Collect the prescription", "todo", "17:30"}, {"Call the bank", "todo", "afternoon"},
            {"Stretch", "routine", "08:00"}, {"Old summary row", "todo", null},
        };
        for (int i = 0; i < rows.length; i++) {
            JSONObject row = new JSONObject().put("text", rows[i][0]).put("kind", rows[i][1]).put("id", "task_" + i).put("revision", 1);
            if (rows[i][2] != null) row.put("time_of_day", rows[i][2]);  // A summary from before #395 has no field.
            tasks.put(row);
        }
        Ticks.Checklist list = Ticks.checklist(new JSONObject().put("date", TODAY).put("tasks", tasks), new JSONObject(), 0);
        StringBuilder order = new StringBuilder();
        for (JSONObject row : list.open) order.append(row.getString("text")).append("|");
        assertEquals("Stretch|Call the bank|Collect the prescription|Walk the dog|Take vitamins|Pick up a parcel|Old summary row|",
                order.toString());
    }

    @Test
    public void anInvalidCachedTimeReadsAsUntimed() {
        for (String bad : new String[] {"bad", "24:00", "0\uD835\uDFE0:00", "99:99", "8:00", "٠٨:٠٠", "evening "}) {
            assertEquals(bad, "", Ticks.timeOfDay(bad));
            assertEquals(bad, Integer.MAX_VALUE, Ticks.minutes(bad));
        }
        assertEquals(23 * 60 + 59, Ticks.minutes("23:59"));
    }

    @Test
    public void theDayTurnsAtFourOnTheAccountsWallClock() throws Exception {
        JSONObject data = summary();
        // 03:59 in London (BST) on the 14th is still the 13th, like the website's briefing day.
        assertEquals(TODAY, Sync.today(data, Instant.parse("2026-10-14T02:59:00Z")).getString("date"));
        JSONObject next = Sync.today(data, Instant.parse("2026-10-14T03:00:00Z"));
        assertEquals(TOMORROW, next.getString("date"));
        JSONObject stretch = next.getJSONArray("tasks").getJSONObject(0);
        assertTrue(Ticks.tickable(stretch));
        assertNull(Sync.today(data, Instant.parse("2026-10-16T12:00:00Z")));  // Beyond the cache.
        // On the days the clocks change, 04:00 is still 04:00 on the wall, not four hours after midnight.
        ZoneId london = ZoneId.of("Europe/London");
        assertEquals("2026-03-28", Sync.date(Instant.parse("2026-03-29T02:59:00Z"), london));  // 03:59 BST
        assertEquals("2026-03-29", Sync.date(Instant.parse("2026-03-29T03:00:00Z"), london));  // 04:00 BST
        assertEquals("2026-10-24", Sync.date(Instant.parse("2026-10-25T03:59:00Z"), london));  // 03:59 GMT
        assertEquals("2026-10-25", Sync.date(Instant.parse("2026-10-25T04:00:00Z"), london));  // 04:00 GMT
    }

    @Test
    public void aCachedNextDayWithoutTickIdsWaitsForTheNextSummary() throws Exception {
        // A summary from a server that named only today's to-dos: the next day can't be ticked from it.
        JSONObject data = summary();
        data.getJSONObject("schedule").put("today", TODAY);
        stretch(data, 1).remove("id");
        assertEquals(TODAY, Sync.today(data, Instant.parse("2026-10-14T02:59:00Z")).getString("date"));
        assertNull(Sync.today(data, Instant.parse("2026-10-14T03:00:00Z")));
        stretch(data, 1).put("id", "cu_b");
        assertEquals(TOMORROW, Sync.today(data, Instant.parse("2026-10-14T03:00:00Z")).getString("date"));
    }

    private static final long MINUTE = 60_000L;
    private static final long NOW = 1_800_000_000_000L;

    private static JSONObject chat(String state) throws Exception {
        return new JSONObject().put("id", "a").put("state", state).put("active", (NOW - 60 * MINUTE) / 1000.0);
    }

    @Test
    public void aSettledConversationOpensFreshAfterFifteenMinutesAway() throws Exception {
        JSONObject chat = chat("idle");
        assertSame(chat, Sync.current(chat, NOW - 14 * MINUTE, 0, NOW));
        assertNull(Sync.current(chat, NOW - 15 * MINUTE, 0, NOW));
        assertEquals("/chat?mode=secretary", ConversationActivity.path(Sync.current(chat, NOW - 15 * MINUTE, 0, NOW)));
        assertEquals("/chat?id=a", ConversationActivity.path(Sync.current(chat, NOW - 14 * MINUTE, 0, NOW)));
        // A message written since, on any device, counts as being there.
        chat.put("active", (NOW - MINUTE) / 1000.0);
        assertSame(chat, Sync.current(chat, NOW - 60 * MINUTE, 0, NOW));
    }

    @Test
    public void anUnknownDepartureOrAReplySinceLeavingKeepsTheConversation() throws Exception {
        JSONObject chat = chat("idle");
        assertSame(chat, Sync.current(chat, 0, 0, NOW));
        // The reply came after the user left, so they haven't read it.
        assertSame(chat, Sync.current(chat, NOW - 60 * MINUTE, NOW - 30 * MINUTE, NOW));
        assertNull(Sync.current(chat, NOW - 60 * MINUTE, NOW - 61 * MINUTE, NOW));
    }

    @Test
    public void aReplyArrivesWhenTheConversationSettlesOrItsReplyChanges() throws Exception {
        JSONObject settled = chat("idle").put("reply_id", "m2");
        // Never seen before on this phone: unknown, not a new reply.
        assertFalse(Sync.replyArrived(null, settled));
        // Seen running, even if another conversation was the latest since.
        assertTrue(Sync.replyArrived(new JSONObject().put("state", "running").put("reply", "m1"), settled));
        // Seen settled with another reply, even if its text matches.
        assertTrue(Sync.replyArrived(new JSONObject().put("state", "idle").put("reply", "m1"), settled));
        assertFalse(Sync.replyArrived(new JSONObject().put("state", "idle").put("reply", "m2"), settled));
        assertFalse(Sync.replyArrived(new JSONObject().put("state", "idle").put("reply", "m1"), chat("running")));
    }

    @Test
    public void observationsAreBoundedByTheirTime() throws Exception {
        JSONObject seen = new JSONObject();
        for (int i = 0; i < 21; i++) Sync.bounded(seen, "c" + i, new JSONObject().put("at", 100 + i).put("state", "idle"));
        assertEquals(20, seen.length());
        assertFalse(seen.has("c0"));
    }

    @Test
    public void leavingAnotherConversationKeepsThisOnesDeparture() throws Exception {
        JSONObject times = Sync.bounded(new JSONObject(), "a", 1);
        Sync.bounded(times, "b", 2);
        assertEquals(1, times.getLong("a"));
        for (int i = 0; i < 25; i++) Sync.bounded(times, "c" + i, 10 + i);
        assertEquals(20, times.length());
        assertFalse(times.has("a"));
        assertTrue(times.has("c24"));
    }

    @Test
    public void runningWaitingAndUnreadConversationsStayAfterAnyTimeAway() throws Exception {
        for (String state : new String[] {"running", "waiting", "uncertain"}) {
            JSONObject chat = chat(state);
            assertSame(state, chat, Sync.current(chat, NOW - 600 * MINUTE, 0, NOW));
        }
        JSONObject unread = chat("idle").put("unread", true);
        assertSame(unread, Sync.current(unread, NOW - 600 * MINUTE, 0, NOW));
        assertNull(Sync.current(new JSONObject(), NOW, 0, NOW));
    }
}
