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
}
