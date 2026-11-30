package me.love765.goodmorning;

import static org.junit.Assert.assertEquals;

import org.junit.Test;
import org.w3c.dom.NodeList;

import java.io.File;
import java.time.LocalDateTime;
import java.util.ArrayList;
import java.util.List;
import java.util.Set;

import javax.xml.parsers.DocumentBuilderFactory;

public class WidgetsTest {
    // Views a widget can inflate on API 26 (minSdk); the launcher shows "Can't load widget" for any other.
    private static final Set<String> REMOTE_VIEWS = Set.of(
            "AdapterViewFlipper", "AnalogClock", "Button", "Chronometer", "FrameLayout", "GridLayout",
            "GridView", "ImageButton", "ImageView", "LinearLayout", "ListView", "ProgressBar",
            "RelativeLayout", "StackView", "TextClock", "TextView", "ViewFlipper", "include");

    @Test
    public void widgetLayoutsUseOnlyViewsAWidgetCanInflate() throws Exception {
        List<String> refused = new ArrayList<>();
        // Every widget_* and row_* layout is drawn through RemoteViews: widgets, their rows and previews.
        for (File layout : new File("src/main/res/layout").listFiles(
                (dir, name) -> name.startsWith("widget_") || name.startsWith("row_"))) {
            NodeList views = DocumentBuilderFactory.newInstance().newDocumentBuilder().parse(layout)
                    .getElementsByTagName("*");
            for (int i = 0; i < views.getLength(); i++) {
                String view = views.item(i).getNodeName();
                if (!REMOTE_VIEWS.contains(view)) refused.add(layout.getName() + ": " + view);
            }
        }
        assertEquals(List.of(), refused);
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
