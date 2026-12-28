package me.love765.goodmorning;

import static org.junit.Assert.assertEquals;
import static org.junit.Assert.assertFalse;
import static org.junit.Assert.assertNotEquals;
import static org.junit.Assert.assertTrue;

import org.json.JSONArray;
import org.json.JSONObject;
import org.junit.Test;
import org.w3c.dom.Element;
import org.w3c.dom.NodeList;

import java.io.File;
import java.time.LocalDateTime;
import java.util.ArrayList;
import java.util.HashSet;
import java.util.List;
import java.util.Set;

import javax.xml.parsers.DocumentBuilderFactory;

public class WidgetsTest {
    // Views a widget can inflate on API 26 (minSdk); the launcher shows "Can't load widget" for any other.
    private static final Set<String> REMOTE_VIEWS = Set.of(
            "AdapterViewFlipper", "AnalogClock", "Button", "Chronometer", "FrameLayout", "GridLayout",
            "GridView", "ImageButton", "ImageView", "LinearLayout", "ListView", "ProgressBar",
            "RelativeLayout", "StackView", "TextClock", "TextView", "ViewFlipper", "include");

    // Additional views RemoteViews can inflate on API 31+ (Android 12+).
    private static final Set<String> REMOTE_VIEWS_V31;
    static {
        Set<String> v31 = new HashSet<>(REMOTE_VIEWS);
        v31.addAll(Set.of("CheckBox", "RadioButton", "RadioGroup", "Switch"));
        REMOTE_VIEWS_V31 = Set.copyOf(v31);
    }

    private static List<String> checkLayouts(File dir, Set<String> allowed) throws Exception {
        List<String> refused = new ArrayList<>();
        File[] files = dir.listFiles((d, name) -> name.startsWith("widget_") || name.startsWith("row_"));
        if (files == null) return refused;
        for (File layout : files) {
            NodeList views = DocumentBuilderFactory.newInstance().newDocumentBuilder().parse(layout)
                    .getElementsByTagName("*");
            for (int i = 0; i < views.getLength(); i++) {
                String view = views.item(i).getNodeName();
                if (!allowed.contains(view)) refused.add(dir.getName() + "/" + layout.getName() + ": " + view);
            }
        }
        return refused;
    }

    @Test
    public void widgetLayoutsUseOnlyViewsAWidgetCanInflate() throws Exception {
        // Default layouts must stay API 26 safe (widgets, rows and previews).
        assertEquals(List.of(), checkLayouts(new File("src/main/res/layout"), REMOTE_VIEWS));
        // API 31+ overrides may additionally use CompoundButtons such as CheckBox.
        assertEquals(List.of(), checkLayouts(new File("src/main/res/layout-v31"), REMOTE_VIEWS_V31));
    }

    @Test
    public void everyListWidgetEnablesFadingEdgeAndPersistentScrollbar() throws Exception {
        String[] layouts = {
                "widget_checklist.xml", "widget_checklist_small.xml",
                "widget_today.xml", "widget_week.xml", "widget_briefing.xml"
        };
        for (String name : layouts) {
            File file = new File("src/main/res/layout", name);
            NodeList lists = DocumentBuilderFactory.newInstance().newDocumentBuilder().parse(file)
                    .getElementsByTagName("ListView");
            assertEquals(name + " should have one ListView", 1, lists.getLength());
            Element list = (Element) lists.item(0);
            assertEquals(name, "vertical", list.getAttribute("android:requiresFadingEdge"));
            assertEquals(name, "vertical", list.getAttribute("android:scrollbars"));
            assertEquals(name, "false", list.getAttribute("android:fadeScrollbars"));
            assertEquals(name, "outsideOverlay", list.getAttribute("android:scrollbarStyle"));
            assertEquals(name, "@drawable/list_scrollbar", list.getAttribute("android:scrollbarThumbVertical"));
        }
    }

    @Test
    public void headerCountsMatchScheduleBriefingAndNewsData() throws Exception {
        JSONObject today = new JSONObject()
                .put("events", new JSONArray().put(new JSONObject()).put(new JSONObject()))
                .put("tasks", new JSONArray().put(new JSONObject()).put(new JSONObject()).put(new JSONObject()));
        assertEquals(5, Widgets.countTodayItems(today));
        assertEquals(0, Widgets.countTodayItems(null));

        JSONArray week = new JSONArray()
                .put(today)
                .put(new JSONObject().put("events", new JSONArray().put(new JSONObject())).put("tasks", new JSONArray()));
        assertEquals(6, Widgets.countWeekItems(week));
        assertEquals(0, Widgets.countWeekItems(null));
        assertFalse(Widgets.showsCountPill(new int[] {219, 300}));
        assertTrue(Widgets.showsCountPill(new int[] {220, 300}));

        JSONObject edition = new JSONObject().put("sections", new JSONArray()
                .put(new JSONObject().put("type", "weather").put("rows", new JSONArray().put(new JSONObject().put("style", "text"))))
                .put(new JSONObject().put("type", "news").put("rows", new JSONArray()
                        .put(new JSONObject().put("style", "heading"))
                        .put(new JSONObject().put("style", "story"))
                        .put(new JSONObject().put("style", "story"))))
                .put(new JSONObject().put("type", "news").put("rows", new JSONArray()
                        .put(new JSONObject().put("style", "story")))));
        assertEquals(3, Widgets.countBriefingSections(edition));
        assertEquals(3, Widgets.countNewsStories(edition));
        assertEquals(0, Widgets.countBriefingSections(null));
        assertEquals(0, Widgets.countNewsStories(null));
    }

    @Test
    public void checklistStableItemIdsAreDeterministicAndAboveReservedIds() {
        long a = Widgets.taskItemId("task_a");
        long b = Widgets.taskItemId("cu_b");
        assertEquals(a, Widgets.taskItemId("task_a"));
        assertNotEquals(a, b);
        assertTrue(a >= 10L);
        assertTrue(b >= 10L);
    }

    @Test
    public void checklistSmallThresholdMatchesTwoByTwoAndFourByTwo() {
        assertTrue(Widgets.isSmallChecklist(new int[] {150, 150}));  // 2×2
        assertTrue(Widgets.isSmallChecklist(new int[] {360, 235}));  // 4×2 on Pixel grid
        assertFalse(Widgets.isSmallChecklist(new int[] {250, 250})); // 3×3 / 4×4
    }

    @Test
    public void inlineChecklistFallsBackAboveBinderCap() {
        Ticks.Checklist small = new Ticks.Checklist("2026-12-01");
        for (int i = 0; i < Widgets.INLINE_CHECKLIST_LIMIT; i++) small.open.add(new JSONObject());
        assertTrue(Widgets.fitsInlineChecklist(small));

        small.open.add(new JSONObject());
        assertFalse(Widgets.fitsInlineChecklist(small));
    }

    @Test
    public void theBriefingsWidgetsEveningLastsUntilFourInTheMorning() {
        assertEquals("2026-10-30am", Widgets.period(LocalDateTime.parse("2026-10-30T16:59")));
        assertEquals("2026-10-30pm", Widgets.period(LocalDateTime.parse("2026-10-30T23:00")));
        assertEquals("2026-10-30pm", Widgets.period(LocalDateTime.parse("2026-10-31T03:59")));
        assertEquals("2026-10-31am", Widgets.period(LocalDateTime.parse("2026-10-31T04:00")));
    }

    @Test
    public void aQuotedMessageLeavesTheSentencesFullStopToTheTemplate() {
        assertEquals("Please file my notes", Widgets.excerpt("Please file my notes."));
        assertEquals("请整理我的笔记", Widgets.excerpt("请整理我的笔记。"));
        assertEquals("Please file my notes", Widgets.excerpt("Please file my notes"));
        assertEquals("Really", Widgets.excerpt("Really?! "));
    }

    @Test
    public void resolveSizeFollowsOrientationAndFallsBackCleanly() {
        int[] portrait = Widgets.resolveSize(320, 500, 110, 210, false);
        assertEquals(320, portrait[0]);
        assertEquals(210, portrait[1]);

        int[] landscape = Widgets.resolveSize(320, 500, 110, 210, true);
        assertEquals(500, landscape[0]);
        assertEquals(110, landscape[1]);

        int[] fallback = Widgets.resolveSize(0, 0, 0, 0, false);
        assertEquals(250, fallback[0]);
        assertEquals(250, fallback[1]);
    }

    @Test
    public void quickNoteAdaptsCleanlyAcrossShortCompactAndTallSizes() {
        int[] shortWide = {320, 110};    // 4×1 at minResizeHeight
        assertTrue(Widgets.isSmallQuickNote(shortWide));
        assertFalse(Widgets.quickNoteShowsStatus(shortWide, true));
        assertTrue(Widgets.quickNoteUsesHeaderSort(shortWide, true));
        assertFalse(Widgets.quickNoteShowsBottomSort(shortWide, true));
        assertEquals(0, Widgets.quickNoteEarlierFit(shortWide, true, true, true));
        assertEquals(2, Widgets.quickNoteMaxLines(shortWide, true, true, true, 0));

        int[] tinySquare = {110, 110};
        assertTrue(Widgets.isSmallQuickNote(tinySquare));
        assertFalse(Widgets.quickNoteUsesHeaderSort(tinySquare, true));
        assertEquals(2, Widgets.quickNoteMaxLines(tinySquare, true, true, true, 0));

        int[] twoByTwo = {150, 150};
        assertTrue(Widgets.isSmallQuickNote(twoByTwo));
        assertTrue(Widgets.quickNoteShowsStatus(twoByTwo, true));
        assertFalse(Widgets.quickNoteShowsBottomSort(twoByTwo, true));
        assertEquals(3, Widgets.quickNoteMaxLines(twoByTwo, true, true, true, 0));

        int[] fourByTwoShort = {320, 180};
        assertTrue(Widgets.isSmallQuickNote(fourByTwoShort));
        assertTrue(Widgets.quickNoteShowsStatus(fourByTwoShort, true));
        assertFalse(Widgets.quickNoteUsesHeaderSort(fourByTwoShort, true));
        assertTrue(Widgets.quickNoteShowsBottomSort(fourByTwoShort, true));
        assertEquals(3, Widgets.quickNoteMaxLines(fourByTwoShort, true, true, true, 0));

        int[] medium = {250, 250};       // 3×3 / default 4×4 min
        assertFalse(Widgets.isSmallQuickNote(medium));
        assertEquals(0, Widgets.quickNoteEarlierFit(medium, false, true, true));
        assertEquals(2, Widgets.quickNoteEarlierFit(medium, false, true, false));
        assertEquals(4, Widgets.quickNoteMaxLines(medium, false, true, true, 0));

        int[] tall = {340, 340};         // 4×4 tall
        assertFalse(Widgets.isSmallQuickNote(tall));
        assertEquals(3, Widgets.quickNoteEarlierFit(tall, false, true, true));
        assertEquals(3, Widgets.quickNoteMaxLines(tall, false, true, true, 3));
        // When only one note exists, the front note uses the space otherwise spent on earlier rows.
        assertEquals(8, Widgets.quickNoteMaxLines(tall, false, true, true, 0));
    }

    @Test
    public void quickNoteLayoutsUseSharedCardShellWithoutRotation() throws Exception {
        for (String name : new String[] {"widget_note.xml", "widget_note_small.xml", "widget_preview_note.xml"}) {
            File file = new File("src/main/res/layout", name);
            org.w3c.dom.Document doc = DocumentBuilderFactory.newInstance().newDocumentBuilder().parse(file);
            NodeList all = doc.getElementsByTagName("*");
            boolean hasRoundCard = false;
            for (int i = 0; i < all.getLength(); i++) {
                Element el = (Element) all.item(i);
                assertEquals(name + " should not tilt views", "", el.getAttribute("android:rotation"));
                if ("@drawable/round_card".equals(el.getAttribute("android:src"))) hasRoundCard = true;
            }
            assertTrue(name + " should use @drawable/round_card", hasRoundCard);
        }
    }

    @Test
    public void widgetSliceDiffSkipsUnchangedKindsAndFlagsChangedOnes() {
        java.util.Map<String, String> previous = new java.util.HashMap<>();
        String common = "linked|en|morning-sky|false|2026-12-28";
        String weatherA = Widgets.widgetSliceHash("Weather", common, "temp=12");
        String weatherB = Widgets.widgetSliceHash("Weather", common, "temp=15");
        String chatA = Widgets.widgetSliceHash("Chat", common, "msg=hi");

        assertTrue(Widgets.shouldUpdateWidgetKind(previous, "Weather", weatherA));
        previous.put("Weather", weatherA);
        previous.put("Chat", chatA);

        assertFalse(Widgets.shouldUpdateWidgetKind(previous, "Weather", weatherA));
        assertTrue(Widgets.shouldUpdateWidgetKind(previous, "Weather", weatherB));
        assertFalse(Widgets.shouldUpdateWidgetKind(previous, "Chat", chatA));
    }

    @Test
    public void updateActivityRecoversStuckIndeterminateProgressOnlyWhenIdleAndUnconfirmed() {
        assertTrue(UpdateActivity.shouldRecoverStuckProgress(false, false, true, true));
        assertFalse(UpdateActivity.shouldRecoverStuckProgress(true, false, true, true));
        assertFalse(UpdateActivity.shouldRecoverStuckProgress(false, true, true, true));
        assertFalse(UpdateActivity.shouldRecoverStuckProgress(false, false, false, true));
        assertFalse(UpdateActivity.shouldRecoverStuckProgress(false, false, true, false));
    }

    @Test
    public void briefingSliceHashChangesAcrossMorningAndEveningPeriodTransition() throws Exception {
        JSONObject briefings = new JSONObject().put("date", "2026-12-28");
        String common = "linked|en|morning-sky|false|2026-12-28";
        LocalDateTime beforeSwitch = LocalDateTime.parse("2026-12-28T16:59");
        LocalDateTime afterSwitch = LocalDateTime.parse("2026-12-28T17:00");

        String gmHash = Widgets.widgetSliceHash("Briefing", common, Widgets.briefingSlice(briefings, true, beforeSwitch));
        String gnHash = Widgets.widgetSliceHash("Briefing", common, Widgets.briefingSlice(briefings, true, afterSwitch));
        java.util.Map<String, String> previous = new java.util.HashMap<>();
        previous.put("Briefing", gmHash);
        assertFalse(Widgets.shouldUpdateWidgetKind(previous, "Briefing", gmHash));
        assertTrue(Widgets.shouldUpdateWidgetKind(previous, "Briefing", gnHash));

        // News always displays gm, so its hash does not churn at 17:00 when JSON is unchanged.
        String newsBefore = Widgets.widgetSliceHash("News", common, Widgets.briefingSlice(briefings, false, beforeSwitch));
        String newsAfter = Widgets.widgetSliceHash("News", common, Widgets.briefingSlice(briefings, false, afterSwitch));
        assertEquals(newsBefore, newsAfter);
    }

    @Test
    public void syncSubmitCoalescesDuplicateRefreshesAndMapsGenerateJobIds() {
        java.util.concurrent.atomic.AtomicBoolean queued = new java.util.concurrent.atomic.AtomicBoolean(false);
        java.util.List<Runnable> pending = new java.util.ArrayList<>();
        java.util.concurrent.ExecutorService capturing = new java.util.concurrent.AbstractExecutorService() {
            @Override public void shutdown() {}
            @Override public java.util.List<Runnable> shutdownNow() { return java.util.List.of(); }
            @Override public boolean isShutdown() { return false; }
            @Override public boolean isTerminated() { return false; }
            @Override public boolean awaitTermination(long timeout, java.util.concurrent.TimeUnit unit) { return true; }
            @Override public void execute(Runnable command) { pending.add(command); }
        };

        assertTrue(Sync.submitCoalesced(queued, capturing, () -> {}));
        assertFalse(Sync.submitCoalesced(queued, capturing, () -> {}));
        assertFalse(Sync.submitCoalesced(queued, capturing, () -> {}));
        assertEquals(1, pending.size());

        pending.remove(0).run();
        assertFalse(queued.get());
        assertTrue(Sync.submitCoalesced(queued, capturing, () -> {}));
        assertEquals(1, pending.size());

        // Rejected submissions reset the flag so future refreshes are not permanently suppressed.
        queued.set(false);
        java.util.concurrent.ExecutorService rejecting = new java.util.concurrent.AbstractExecutorService() {
            @Override public void shutdown() {}
            @Override public java.util.List<Runnable> shutdownNow() { return java.util.List.of(); }
            @Override public boolean isShutdown() { return false; }
            @Override public boolean isTerminated() { return false; }
            @Override public boolean awaitTermination(long timeout, java.util.concurrent.TimeUnit unit) { return true; }
            @Override public void execute(Runnable command) { throw new java.util.concurrent.RejectedExecutionException(); }
        };
        assertFalse(Sync.submitCoalesced(queued, rejecting, () -> {}));
        assertFalse(queued.get());

        assertEquals(Jobs.GENERATE_GM, Sync.generateJobId("gm"));
        assertEquals(Jobs.GENERATE_GN, Sync.generateJobId("gn"));
        assertEquals(0, Sync.generateJobId(null));
        assertEquals(0, Sync.generateJobId("other"));
    }

    @Test
    public void apiBodyStreamSelectsInputForNonErrorAndErrorFor4xx5xx() throws Exception {
        java.io.ByteArrayInputStream input = new java.io.ByteArrayInputStream(new byte[] {1});
        java.io.ByteArrayInputStream error = new java.io.ByteArrayInputStream(new byte[] {2});
        java.net.HttpURLConnection fake = new java.net.HttpURLConnection(new java.net.URL("https://example.com")) {
            @Override public void disconnect() {}
            @Override public boolean usingProxy() { return false; }
            @Override public void connect() {}
            @Override public java.io.InputStream getInputStream() { return input; }
            @Override public java.io.InputStream getErrorStream() { return error; }
        };

        assertEquals(input, Api.bodyStream(fake, 206));
        assertEquals(input, Api.bodyStream(fake, 302));
        assertEquals(error, Api.bodyStream(fake, 404));
        assertEquals(error, Api.bodyStream(fake, 500));
    }

    @Test
    public void syncJobStopCancelsFutureAndSuppressesLateFinish() {
        java.util.Map<Integer, SyncJob.RunningJob> active = new java.util.concurrent.ConcurrentHashMap<>();
        SyncJob.RunningJob job = new SyncJob.RunningJob();
        java.util.concurrent.atomic.AtomicBoolean cancelled = new java.util.concurrent.atomic.AtomicBoolean(false);
        job.future = new java.util.concurrent.FutureTask<Void>(() -> null) {
            @Override
            public boolean cancel(boolean mayInterruptIfRunning) {
                cancelled.set(mayInterruptIfRunning);
                return super.cancel(mayInterruptIfRunning);
            }
        };
        active.put(Jobs.GENERATE_GM, job);

        assertTrue(job.shouldContinue());
        assertTrue(SyncJob.cancelActiveJob(active, Jobs.GENERATE_GM));
        assertTrue(job.stopped.get());
        assertTrue(cancelled.get());
        assertFalse(job.shouldContinue());
        assertFalse(SyncJob.finishActiveJob(active, Jobs.GENERATE_GM, job));

        // Unstopped invocation finishes once and clears its map entry.
        SyncJob.RunningJob normal = new SyncJob.RunningJob();
        active.put(Jobs.REFRESH, normal);
        assertTrue(SyncJob.finishActiveJob(active, Jobs.REFRESH, normal));
        assertFalse(SyncJob.finishActiveJob(active, Jobs.REFRESH, normal));
    }
}
