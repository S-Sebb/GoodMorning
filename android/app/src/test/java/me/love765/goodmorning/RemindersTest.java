package me.love765.goodmorning;

import static org.junit.Assert.assertEquals;
import static org.junit.Assert.assertFalse;
import static org.junit.Assert.assertTrue;

import org.json.JSONObject;
import org.junit.Test;

import java.util.Arrays;
import java.util.HashSet;

public class RemindersTest {
    private static final long NOW = 1_800_000_000_000L;

    @Test
    public void prunesExpiredAndEvictsOldestEntriesDeterministically() throws Exception {
        JSONObject fired = new JSONObject();
        fired.put("expired-event", NOW - Reminders.FIRED_TTL_MS - 1_000L);
        fired.put("recent-event", NOW - 60_000L);

        assertFalse(Reminders.recordFired(fired, "recent-event", NOW));
        assertFalse(fired.has("expired-event"));
        assertTrue(fired.has("recent-event"));

        // Fill past MAX_FIRED with monotonically increasing timestamps.
        for (int i = 0; i < Reminders.MAX_FIRED + 5; i++) {
            assertTrue(Reminders.recordFired(fired, "ev-" + i, NOW + i));
        }
        assertEquals(Reminders.MAX_FIRED, fired.length());
        // 1 ("recent-event") + 205 ("ev-0".."ev-204") = 206 total; oldest 6 ("recent-event", ev-0..ev-4) evicted.
        assertFalse(fired.has("recent-event"));
        assertFalse(fired.has("ev-0"));
        assertFalse(fired.has("ev-4"));
        assertTrue(fired.has("ev-5"));
        assertTrue(fired.has("ev-" + (Reminders.MAX_FIRED + 4)));
    }

    @Test
    public void migratesLegacyStringSetWithoutLosingKeys() {
        JSONObject migrated = Reminders.parseFired(
                null, new HashSet<>(Arrays.asList("legacy-1", "legacy-2")), NOW);
        assertTrue(migrated.has("legacy-1"));
        assertTrue(migrated.has("legacy-2"));
        assertEquals(NOW, migrated.optLong("legacy-1"));
    }
}
