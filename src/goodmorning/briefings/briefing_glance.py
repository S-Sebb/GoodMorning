"""Pure-data helpers for GoodMorning briefing views (weather scaling, icons, schedule timing)."""

import re

from . import briefing_document as native

SECTION_ICONS = {
    "weather": "morning",
    "news": "letters",
    "schedule": "schedule",
    "tomorrow": "schedule",
    "tasks": "habit",
    "must-do": "habit",
    "nice-to-do": "habit",
    "today": "done",
    "attention": "notifications",
    "reminders": "notifications",
    "stocks": "stocks",
    "anime": "tv",
    "games": "tag",
    "letter": "letters",
    "celebration": "gift",
}


def ahead(frame):
    """The hours from now on; a frame read after its last hour still shows that hour rather than nothing."""
    return range(min(frame["past"], native.FRAME_HOURS - 1), native.FRAME_HOURS)


def clock(frame, index):
    return native.frame_clock(frame, index)


def tone(high):
    """Warm, or cool when the day stays below COOL_C: the temperature tile's and the chart's colour."""
    return "cool" if high < native.COOL_C else "warm"


MIN_SPAN = 4  # degrees: the least the temperature y-axis covers
Y_STEPS = (2, 3, 4, 5, 6, 8, 10, 12, 15, 20)


def y_scale(temps):
    """Three evenly spaced integer degree ticks (top, mid, bottom) covering every hour's temperature."""
    lo_t, hi_t = min(temps), max(temps)
    need = max(hi_t - lo_t, MIN_SPAN)
    step = next((s for s in Y_STEPS if 2 * s >= need), (need + 1) // 2)
    span = 2 * step
    y_min = (lo_t + hi_t - span) // 2
    y_min = min(y_min, lo_t)
    if y_min + span < hi_t:
        y_min = hi_t - span
    return y_min + span, y_min + step, y_min


def last_sentence(text):
    sentences = [
        s.strip() for s in re.findall(r"[^.。!！]+[.。!！]?", text or "") if s.strip()
    ]
    return sentences[-1] if sentences else ""


def rain_from(document):
    """When rain becomes likely in the hours after the morning briefing, for the schedule's rain card."""
    for section in document["sections"]:
        for block in section[1] if section[0] == "weather" else ():
            if block[0] == "weather" and len(block) > 2:
                frame = block[2]
                wet = next(
                    (
                        i
                        for i in ahead(frame)
                        if frame["hours"][i][1] >= native.WET_HOUR_PROB
                    ),
                    None,
                )
                return None if wet is None else (frame["start"][:10], clock(frame, wet))
    return None


TIMED = re.compile(r"^(\d{1,2}:\d{2})(?:\s*[–-]\s*(\d{1,2}:\d{2}))?$")
