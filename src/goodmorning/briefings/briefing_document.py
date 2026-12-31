"""Versioned browser-native briefing data: validate first, render without Markdown."""

import html
import json
import re
from datetime import date as Date
from datetime import timedelta
from pathlib import Path
from urllib.parse import urlsplit

from goodmorning.stocks import INDICES
from goodmorning.weather import (
    ALERT_TEXT,
    BRING_TEXT,
    COMPARE_TEXT,
    SKY_TEXT,
    WET_HOUR_PROB,
    frame_ahead,
    outlook_text,
)
from goodmorning.web import language as ui

from .briefing_layout import (
    category_icon,
    deal_visual,
    episode_visual,
    icon,
    news_visual,
)

MAX_BYTES = 150_000
TITLES = {
    "weather": "Weather",
    "news": "News",
    "schedule": "Schedule",
    "must-do": "Project steps",
    "nice-to-do": "Optional project steps",
    "reminders": "Reminders",
    "today": "Today",
    "still-open": "Still open",
    "tomorrow": "Tomorrow",
    "notes": "Notes",
    "tasks": "Tasks",
    "attention": "Reminders",
    "anime": "New episodes",
    "games": "Game sales",
    "stocks": "Stocks",
    "letter": "Weekly letter",
    "celebration": "Something to celebrate",
}
WEATHER = {
    "temperature": ("Temperature", "thermometer", "temperature cool"),
    "precipitation": ("Precipitation", "rain", "precipitation"),
    "warning": ("Extreme warning", "warning", "other"),
    "air": ("AQI", "leaf", "air"),
}
AGENDA_LABELS = ["Date", "Time", "Event", "Place", "Preparation"]
DATED_TITLE_RE = re.compile(r"^(.*)\s+—\s+(\d{4}-\d{2}-\d{2})$")


def split_dated_title(title):
    """Split a section title like 'News — 2026-10-12' into (base, iso_date|None)."""
    if not isinstance(title, str):
        return title, None
    match = DATED_TITLE_RE.match(title.strip())
    if not match:
        return title.strip(), None
    try:
        Date.fromisoformat(match.group(2))
    except ValueError:
        return title.strip(), None
    return match.group(1).strip(), match.group(2)


def humanize_iso_date(iso_date):
    """Short human date for display badges, e.g. '2026-10-12' -> 'Oct 12'."""
    try:
        value = Date.fromisoformat(iso_date)
    except (ValueError, TypeError):
        return iso_date
    return f"{value.strftime('%b')} {value.day}"


def weather_display(card, metric):
    """Normalize LLM-composed weather values for display; saved data is unchanged."""
    if metric is None:
        return None
    text = str(metric).strip()
    if not text:
        return text
    if card == "temperature":
        # 16C -> 16°C, 14.5-20.4C -> 14.5–20.4°C; leave existing °C alone.
        text = re.sub(r"(?<!°)(?<=\d)C\b", "°C", text)
        text = re.sub(r"(?<!°)(?<=\d)c\b", "°C", text)
        text = re.sub(r"(?<=\d)-(?=\d)", "–", text)
        text = re.sub(r"\s+-\s+", " – ", text)
    elif card == "precipitation":
        text = re.sub(r"\brain\s+yes\b", "Rain likely", text, flags=re.IGNORECASE)
        text = re.sub(r"\brain\s+no\b", "No rain", text, flags=re.IGNORECASE)
        text = re.sub(r"\brain\s+unknown\b", "Rain unknown", text, flags=re.IGNORECASE)
        text = re.sub(r"\s+-\s+", " – ", text)
        text = re.sub(r"(?<=\d)-(?=\d)", "–", text)
    elif card == "air":
        text = re.sub(r"^(?:US\s*AQI|EU\s*AQI|AQI)\s*", "", text, flags=re.IGNORECASE)
        text = re.sub(r"\s+-\s+", " – ", text)
        head, sep, tail = text.partition("–")
        if sep and tail.strip():
            tail = tail.strip()
            tail = tail[:1].upper() + tail[1:] if tail[:1].isalpha() else tail
            text = head.strip() + " – " + tail
    return text.strip() or text


FRAME_HOURS = 18
WET_HOUR_PROB = 50
AQI_LEVELS = (
    (50, "Good"),
    (100, "Moderate"),
    (150, "Unhealthy for sensitive groups"),
    (200, "Unhealthy"),
    (300, "Very unhealthy"),
    (float("inf"), "Hazardous"),
)


def air_source_name(url):
    if "goodairapp.com" in url:
        return "Good Air"
    if "open-meteo.com" in url:
        return "CAMS"
    return "WAQI"


def weather_frame(value, path):
    """The code-owned hourly frame weather.py attached to a weather block."""
    if not isinstance(value, dict) or set(value) - {"as_of", "air_now"} != {
        "start",
        "past",
        "hours",
        "sun",
        "night",
        "snow",
        "links",
    }:
        fail(path, "invalid weather frame")
    if "air_now" in value:
        now_air = value["air_now"]
        if (
            not isinstance(now_air, dict)
            or not set(now_air).issubset({"us", "cn"})
            or "us" not in now_air
            or type(now_air["us"]) is not int
            or not 0 <= now_air["us"] <= 999
            or (
                "cn" in now_air
                and (type(now_air["cn"]) is not int or not 0 <= now_air["cn"] <= 999)
            )
        ):
            fail(path + ".air_now", "invalid current AQI")
    if "as_of" in value:
        stamp = lambda v: (
            v is None
            or (
                isinstance(v, list)
                and len(v) == 2
                and isinstance(v[0], str)
                and re.fullmatch(r"\d{2}:\d{2}", v[0])
                and type(v[1]) is bool
            )
        )
        if (
            not isinstance(value["as_of"], dict)
            or set(value["as_of"]) != {"forecast", "air"}
            or not all(map(stamp, value["as_of"].values()))
        ):
            fail(path + ".as_of", "invalid as-of times")
    if not isinstance(value["start"], str) or not re.fullmatch(
        r"\d{4}-\d{2}-\d{2}T(06|18):00", value["start"]
    ):
        fail(path + ".start", "frame starts at 06:00 or 18:00")
    Date.fromisoformat(value["start"][:10])
    if type(value["past"]) is not int or not 0 <= value["past"] < FRAME_HOURS:
        fail(path + ".past", "invalid past hours")
    sequence(value["hours"], path + ".hours", FRAME_HOURS, FRAME_HOURS)
    real = lambda v: type(v) in (int, float) and abs(v) < 1000
    air = [
        row[2] if isinstance(row, list) and len(row) == 3 else 0
        for row in value["hours"]
    ]
    for row in value["hours"]:
        if (
            not isinstance(row, list)
            or len(row) != 3
            or not real(row[0])
            or type(row[1]) is not int
            or not 0 <= row[1] <= 100
            or not (row[2] is None or type(row[2]) is int and 0 <= row[2] <= 999)
        ):
            fail(path + ".hours", "invalid hourly values")
    if None in air and any(v is not None for v in air):
        fail(path + ".hours", "AQI is all hours or none")
    for kind, entries, size in (("sun", value["sun"], 2), ("night", value["night"], 2)):
        sequence(entries, f"{path}.{kind}", 0, 6)
        for entry in entries:
            sequence(entry, f"{path}.{kind}", size, size)
            numbers = entry[1:] if kind == "sun" else entry
            if (kind == "sun" and entry[0] not in ("sunrise", "sunset")) or not all(
                real(v) and 0 <= v <= FRAME_HOURS for v in numbers
            ):
                fail(f"{path}.{kind}", "invalid entry")
    if (
        type(value["snow"]) is not bool
        or not isinstance(value["links"], dict)
        or set(value["links"]) != {"forecast", "air"}
    ):
        fail(path, "invalid weather frame")
    sources(
        [["forecast", value["links"]["forecast"]], ["air", value["links"]["air"]]],
        path + ".links",
    )


def frame_clock(frame, offset):
    hour, minutes = divmod(int(frame["start"][11:13]) * 60 + round(offset * 60), 60)
    return (
        "24:00"
        if (hour, minutes) == (24, 0) and offset == FRAME_HOURS
        else f"{hour % 24:02d}:{minutes:02d}"
    )


def hours_ahead(frame):
    """The hours from now on; a frame read after its last hour still shows that hour rather than nothing."""
    return frame["hours"][min(frame["past"], FRAME_HOURS - 1) :]


def aqi_level(frame):
    """Index into AQI_LEVELS for the worst hour still ahead, or the live station reading."""
    values = [a for _, _, a in hours_ahead(frame) if a is not None]
    worst = max(values) if values else frame["air_now"]["us"]
    return next(index for index, (limit, _) in enumerate(AQI_LEVELS) if worst <= limit)


def weather_summary(card, frame, say=ui.ui):
    """Headline and its second line, judged only from the hours after the briefing was made.

    `say` renders interface text: markup for the page, ui.text for plain widget rows."""
    rows, now = hours_ahead(frame), min(frame["past"], FRAME_HOURS - 1)
    if card == "temperature":
        temps = [round(t) for t, _, _ in rows]
        return f"{max(temps)}°", say(
            "Today's high · low {low}°", low=max(min(temps), -99)
        )
    if card == "precipitation":
        peak = max(p for _, p, _ in rows)
        wet = [p >= WET_HOUR_PROB for _, p, _ in rows]
        snow = frame["snow"]
        if not any(wet):
            if peak <= 0:
                return say("Dry"), say(
                    "0% chance of snow" if snow else "0% chance of rain"
                )
            return say("Dry"), say(
                "Up to {peak}% chance of snow"
                if snow
                else "Up to {peak}% chance of rain",
                peak=peak,
            )
        first = wet.index(True)
        if first:
            return (
                say("Dry until {time}", time=frame_clock(frame, now + first)),
                say(
                    "Then snow likely · up to {peak}%"
                    if snow
                    else "Then rain likely · up to {peak}%",
                    peak=peak,
                ),
            )
        main = say("Snow likely" if snow else "Rain likely")
        if False in wet:
            return main, say(
                "Easing by {time} · up to {peak}%",
                time=frame_clock(frame, now + wet.index(False)),
                peak=peak,
            )
        return main, say(
            "Through {time} · up to {peak}%",
            time=frame_clock(frame, FRAME_HOURS),
            peak=peak,
        )
    if card == "air" and rows[0][2] is not None:
        values = [a for _, _, a in rows]
        level = AQI_LEVELS[aqi_level(frame)][1]
        late = frame["start"][11:13] == "18"
        span = (
            f"{min(values)}–{max(values)}"
            if min(values) != max(values)
            else str(values[0])
        )
        return say(level), say(
            "AQI {span} overnight" if late else "AQI {span} through the day", span=span
        )
    if card == "air" and frame.get("air_now"):
        now_air = frame["air_now"]
        level = AQI_LEVELS[aqi_level(frame)][1]
        if "cn" in now_air:
            return say(level), say(
                "US AQI {us} · China AQI {cn}", us=now_air["us"], cn=now_air["cn"]
            )
        return say(level), say("AQI {value} now", value=now_air["us"])
    return None


def weather_values(read, say):
    """Each morning card's value, written by code from the weather read; the page's headlines when the read has a frame."""
    frame, aqi = read.get("frame"), read.get("aqi") or {}
    ahead = read.get("ahead") or {
        "temp_min_c": read.get("temp_min_c"),
        "temp_max_c": read.get("temp_max_c"),
    }

    def headline(card):
        parts = weather_summary(card, frame, say) if frame else None
        return parts and f"{parts[0]} – {parts[1]}"

    number, low, high = (
        lambda value: f"{round(value, 1):g}",
        ahead["temp_min_c"],
        ahead["temp_max_c"],
    )
    temperature = (
        None
        if read.get("temp_c") is None
        else f"{number(read['temp_c'])}°C"
        + ("" if None in (low, high) else f" ({number(low)}–{number(high)}°C)")
    )
    sky = (
        say("Snow likely")
        if read.get("snow")
        else say(
            {"yes": "Rain likely", "no": "Dry"}.get(read.get("rain"), "Rain unknown")
        )
    )
    chance = read.get("precip_prob_pct")
    us = aqi.get("us_aqi")
    air = (
        say("Unavailable")
        if us is None
        else f"{us} – " + say(next(name for limit, name in AQI_LEVELS if us <= limit))
    )
    return {
        "temperature": headline("temperature") or temperature,
        "precipitation": headline("precipitation")
        or (sky if chance is None else f"{chance:g}% – {sky}"),
        "warning": None,
        "air": headline("air") or air,
    }


def weather_chart(card, frame):
    """Hourly trend in the fixed frame: three named periods, night shaded, sunrise and sunset marked.

    The page CSP forbids inline styles, so shapes are SVG geometry stretched to the
    tile width and labels sit in equal-width flex rows aligned with the hours.
    """
    column = {"temperature": 0, "precipitation": 1, "air": 2}.get(card)
    hours = frame["hours"]
    if column is None or hours[0][column] is None:
        return ""
    count, past = FRAME_HOURS, frame["past"]
    values = [round(row[column]) for row in hours]
    sun = {
        min(int(at), count - 1): (kind, frame_clock(frame, at))
        for kind, at in frame["sun"]
    }
    near_sun = lambda i: any(abs(i - s) <= 2 for s in sun)
    row = lambda cells, kind: (
        f'<div class="wx-row {kind}" aria-hidden="true">' + "".join(cells) + "</div>"
    )
    cell = lambda i, content: (
        f"<span{' class="past"' if i < past else ''}>{content}</span>"
    )
    axis = row(
        [
            cell(i, icon("sun" if sun[i][0] == "sunrise" else "moon") + sun[i][1])
            if i in sun
            else cell(
                i,
                ""
                if near_sun(i) or i % 3
                else f"{(int(frame['start'][11:13]) + i) % 24:02d}",
            )
            for i in range(count)
        ],
        "wx-axis",
    )
    if frame["start"][11:13] == "18":
        day = Date.fromisoformat(frame["start"][:10]) + timedelta(days=1)
        weekday = (
            ["周一", "周二", "周三", "周四", "周五", "周六", "周日"][day.weekday()]
            if ui.current() == "zh-CN"
            else f"{day:%a}"
        )
        names = [
            ui.ui("This evening"),
            ui.ui("Overnight"),
            ui.ui("{day} morning", day=weekday),
        ]
    else:
        names = [ui.ui("This morning"), ui.ui("This afternoon"), ui.ui("This evening")]
    periods = row([f"<span>{name}</span>" for name in names], "wx-periods")
    night = "".join(
        f'<rect class="wx-night" x="{start * 10:g}" y="0" width="{(end - start) * 10:g}" height="100"/>'
        for start, end in frame["night"]
    )
    svg = f'<svg class="wx-plot" viewBox="0 0 {count * 10} 100" preserveAspectRatio="none" aria-hidden="true">{night}'
    if card == "precipitation":
        bars = "".join(
            f'<rect class="wx-bar{" wet" if p >= WET_HOUR_PROB else ""}{" past" if i < past else ""}" x="{i * 10 + 1.5:g}" '
            f'y="{100 - max(p, 2):g}" width="7" height="{max(p, 2):g}"/>'
            for i, p in enumerate(values)
        )
        # Name the wettest hours first, at least three hours apart, so labels never collide.
        marked = []
        for i in sorted(range(count), key=lambda i: (-values[i], i)):
            if values[i] >= 10 and all(abs(i - j) >= 3 for j in marked):
                marked.append(i)
        labels = row(
            [cell(i, f"{p}%" if i in marked else "") for i, p in enumerate(values)],
            "wx-values",
        )
        plot = (
            svg
            + f'<path class="wx-gridline" d="M0 50H{count * 10}"/>{bars}</svg>'
            + labels
        )
    else:
        high, low = max(values), min(values)
        span = max(high - low, 4 if card == "temperature" else 20)
        points = [
            ((i + 0.5) * 10, 14 + (high - v) / span * 70) for i, v in enumerate(values)
        ]
        line = lambda part: " ".join(f"{x:g},{y:.1f}" for x, y in part)
        unit = "°" if card == "temperature" else ""
        labels = row(
            [cell(i, f"{v}{unit}" if i % 3 == 0 else "") for i, v in enumerate(values)],
            "wx-values",
        )
        dots = "".join(
            f'<path class="wx-dot{" past" if i < past else ""}" d="M{x:g} {y:.1f}h0"/>'
            for i, (x, y) in enumerate(points)
            if i % 3 == 0
        )
        plot = (
            labels
            + svg
            + f'<polygon class="wx-area" points="5,100 {line(points)} {(count - 0.5) * 10:g},100"/>'
            + (
                f'<polyline class="wx-line past" points="{line(points[: past + 1])}"/>'
                if past
                else ""
            )
            + f'<polyline class="wx-line" points="{line(points[past:])}"/>{dots}</svg>'
        )
    return f'<figure class="wx-chart {card}">{plot}{axis}{periods}</figure>'


def weather_parts(card, metric):
    """Split a normalized weather value into (main, sub|None) for card display.

    Main stays prominent on its own line; sub moves to a smaller second line
    with no connecting dash, e.g. '15°C (14.5–20.4°C)' -> ('15°C', '(14.5–20.4°C)'),
    '65% – Rain likely' -> ('65%', 'Rain likely'), '27 – Good' -> ('27', 'Good').
    """
    display = weather_display(card, metric)
    if display is None:
        return None, None
    if card == "temperature" and "(" in display:
        main, _, rest = display.partition("(")
        main = main.strip()
        sub = ("(" + rest).strip()
        if main:
            return main, (sub or None)
        return display.strip(), None
    if "–" in display:
        main, _, sub = display.partition("–")
        main, sub = main.strip(), sub.strip()
        if main and sub:
            if sub[:1].isalpha():
                sub = sub[:1].upper() + sub[1:]
            return main, sub
    return display.strip(), None


def source_path(runtime, date, kind):
    if Date.fromisoformat(date).isoformat() != date or kind not in ("gm", "gn"):
        raise ValueError("Use an ISO briefing date and gm/gn edition")
    selected = Path(runtime) / "daily" / f"{date}.{kind}.json"
    if selected.is_symlink() or selected.resolve() != selected:
        raise ValueError("Refusing symlinked briefing source")
    if selected.is_file() and selected.stat().st_size > MAX_BYTES:
        raise ValueError("Saved briefing too large")
    return selected


def fail(path, message):
    raise ValueError(f"{path}: {message}")


def text(value, path, limit=5000, empty=False):
    if (
        not isinstance(value, str)
        or len(value) > limit
        or (not empty and not value.strip())
    ):
        fail(
            path,
            f"expected {'possibly empty ' if empty else 'nonempty '}text, at most {limit} characters",
        )
    try:
        value.encode("utf-8")
    except UnicodeError:
        fail(path, "invalid Unicode")
    if any(ord(c) < 32 and c not in "\n\t" for c in value):
        fail(path, "control characters are not allowed")


HEADLINE_LIMIT = {"en": 60, "zh-CN": 30}


# A headline opening like the hello ("Good morning, Sam.", "早上好") has the two lines swapped.
SALUTATION = re.compile(
    r"\s*(?:good\s+(?:morning|afternoon|evening|night)|hello|hi|hey)\b|\s*(?:早上好|早安|上午好|中午好|下午好|晚上好|晚安|你好)",
    re.IGNORECASE,
)


def headline(value, lang, name=None):
    """A new greeting is the page's one-line headline. Saved editions keep the 350-character read limit.

    The salutation and addressing the user belong to the hello, so a headline opening with either is the hello swapped in."""
    limit = HEADLINE_LIMIT.get(lang, HEADLINE_LIMIT["en"])
    text(value, "greeting", limit)
    if "\n" in value:
        fail("greeting", f"the headline is one line of at most {limit} characters")
    # Only a headline opening by addressing the user ("Sam, …", "小林，…"); "Sam's farewell at 18:00" names an event.
    if SALUTATION.match(value) or (
        name
        and re.match(
            r"\s*" + re.escape(name) + r"\s*[,，、!！\-\u2013\u2014]",
            value,
            re.IGNORECASE,
        )
    ):
        fail(
            "greeting",
            "the headline and the hello look swapped: put the greeting and the user's name in opening, and the day's "
            "main thing in greeting",
        )


HELLO_LIMIT = {"en": 280, "zh-CN": 140}


def hello(value, lang):
    """A new opening is the one-line hello above the headline."""
    limit = HELLO_LIMIT.get(lang, HELLO_LIMIT["en"])
    text(value, "opening", limit)
    if "\n" in value:
        fail("opening", f"the hello is one line of at most {limit} characters")


SECTION_NOTE_LIMIT = {"en": 200, "zh-CN": 100}
_SCHEDULE_FREE_CLAIM = re.compile(
    r"\b(?:free|wide open|open evening|clear evening|open day|clear day|evening is clear|tonight is clear|no meetings tonight)\b"
    r"|doesn['’]t need to work around|don['’]t need to work around|nothing to work around"
    r"|no meetings to (?:worry about|plan around)"
    r"|空出来|空闲|彻底空了|不用围绕|不需要围绕|今晚没会|晚上没有会议",
    re.IGNORECASE,
)


def section_note(value, lang, tag):
    """One short single-line secretary comment tucked under a briefing section."""
    limit = SECTION_NOTE_LIMIT.get(lang, SECTION_NOTE_LIMIT["en"])
    text(value, f"notes.{tag}", limit, empty=True)
    if "\n" in value:
        fail(
            f"notes.{tag}", f"a section note is one line of at most {limit} characters"
        )
    if tag == "schedule" and value and _SCHEDULE_FREE_CLAIM.search(value):
        fail(
            f"notes.{tag}",
            "never claim a day or evening is free or open, especially from canceled events (they may have replacement invites)",
        )


# Every weather word a headline or hello can use, by the claim it makes; one list serves every check. Only rain,
# snow, storm, dry, sunny, warm and cool can be checked against a card's data; ice and "other" count only when no
# weather was published.
WEATHER_CLAIMS = {
    "rain": r"\b(?:rain\w*|showers?|drizzle|wet|umbrella)\b|雨|伞",
    "snow": r"\bsnow\w*|雪",
    "storm": r"\b(?:storm\w*|thunder\w*)\b|雷",
    "dry": r"\bdry\b|干爽",
    "sunny": r"\b(?:sunny|sunshine)\b|晴|阳光",
    # "Keep warm", "stay warm", "wrap up warm", "warm coat/tea/wish", and "保暖/暖心" are advice or sentiment, not weather warmth.
    "warm": (
        r"(?<!\bkeep )(?<!\bstay )(?<!\bwrap up )\bwarm\b"
        r"(?!\s+(?:up|indoors|inside|coat|jacket|sweater|hoodie|cardigan|layer\w*|clothes|clothing|scarf|gloves|hat|boots|socks"
        r"|drink|tea|coffee|cocoa|soup|water|bath|shower|blanket|bed|hello|wish\w*|welcome|start|note"
        r"|smile|heart|hug|rest|sleep|evening|morning|night|vibe\w*|tone)\b)"
        r"|(?<!保)(?<!穿)(?<!捂)(?<!暖)暖(?!心|意|茶|饮|汤|水|衣|外套|毛衣|被|窝|呼呼|色|调|风格|风|暖|身|手|胃|一点|点|和点|和一点|和的(?:衣|外套|毛衣|被|鞋|袜))"
    ),
    "cool": r"\bcool\b|凉",
    "ice": r"\b(?:frost\w*|icy|freezing)\b|霜|结冰",
    "other": r"\b(?:aqi|air quality|heat|hot|cold|chilly|mild|temperatures?|(?:keep|stay|wrap up) warm)\b"
    r"|高温|降温|空气|温和|炎热|寒冷|气温|保暖",
}
# A "warm" claim needs a published high at or above WARM_C; a "cool" one a published low at or below COOL_C.
WARM_C, COOL_C = 20, 15
# Hyphens, dashes and the minus sign all read as "-" in a headline's temperatures.
DASHES = re.compile("[\u2010-\u2015\u2212\ufe63\uff0d]")
# The field holding each row's title: a title is a name, so "Submit Rain Garden proposal" or "春雪展" claims no weather.
TITLE_FIELD = {
    "tasks": 1,
    "flexible": 2,
    "actions": 5,
    "events": 4,
    "agenda": 2,
    "decisions": 2,
    "errands": 2,
}
# A claim is negated by a word just before it in the same clause ("no rain or snow", "not a drop of rain", 没有雷暴)
# or attached to it ("rain-free").
NEGATION_BEFORE = re.compile(
    r"(?:\b(?:no|not|without|never)\s+(?:\w+\s+){0,3}|(?:不|无|没)[^，。,.\s]{0,3})$",
    re.IGNORECASE,
)
NEGATION_AFTER = re.compile(r"-?free\b", re.IGNORECASE)
# What limits a claim to part of the day: a time, a period of the day, or until/before/after/for now. Bare numbers
# such as "a high of 15°" are not times.
QUALIFIER = re.compile(
    r"\d{1,2}:\d{2}|\b\d{1,2}\s*(?:am|pm)\b|(?:\d{1,2}|[一二三四五六七八九十两]{1,3})\s*点"
    r"|\b(?:morning|afternoon|evening|tonight|overnight|night|daytime|until|till|before|after|later|for now)\b"
    r"|[前后]|暂时|上午|中午|下午|午后|傍晚|晚上|早上|清晨|凌晨|白天|夜里|夜间|今晚",
    re.IGNORECASE,
)
PARTIAL = re.compile(r"\b(?:partly|partial|partially|some)\b|部分", re.IGNORECASE)
CLAUSE = re.compile(r"[,，.。;；!！?？\n]|\band\b|且", re.IGNORECASE)


def weather_claims(value):
    """Each weather word in a text: (kind, negated, qualified, partial).

    A claim is qualified by a time, period or until/before/after in its own clause (clauses split at punctuation,
    "and" and 且), and partial when that clause says partly, some or 部分."""
    value = re.sub(r"\bsnow\s+showers?\b", "snow", value, flags=re.IGNORECASE)
    found = []
    for kind, pattern in WEATHER_CLAIMS.items():
        for match in re.finditer(pattern, value, re.IGNORECASE):
            start, end = match.span()
            before = CLAUSE.split(value[:start])[-1]
            clause = before + value[start:end] + CLAUSE.split(value[end:])[0]
            found.append(
                (
                    kind,
                    bool(
                        NEGATION_BEFORE.search(before)
                        or NEGATION_AFTER.match(value, end)
                    ),
                    bool(QUALIFIER.search(clause)),
                    bool(PARTIAL.search(clause)),
                )
            )
    return found


def named_temperatures(value):
    """The temperatures a text names: both ends of a range ("4–12°", "7 到 12 度") and single values ("−4°C")."""
    number, unit = r"-?\d+(?:\.\d+)?", r"\s*(?:°C?|℃|度)"
    found = set()

    def take(match):
        found.update(round(float(v)) for v in match.groups())
        return " "

    value = re.sub(
        rf"({number})(?:{unit})?\s*(?:-|~|～|到|至|to)\s*({number}){unit}",
        take,
        DASHES.sub("-", value),
        flags=re.IGNORECASE,
    )
    re.sub(rf"({number}){unit}", take, value)
    return found


def card_frame(block):
    if block[0] == "weather" and len(block) > 2:
        return block[2]
    return block[8] if block[0] == "outlook" and len(block) > 8 else None


def card_facts(block):
    """What a weather card's data shows, never its wording ("Dry · up to 10% chance of rain"):
    wet: the precipitation its hours ahead (or its outlook sky) forecast, None when it doesn't say;
    temps: its rounded (low, high), None when it shows none; sky: "sunny", "partly" or "storm" from the outlook."""
    frame, wet, temps, sky = card_frame(block), None, None, set()
    if frame:
        ahead = frame_ahead(frame)
        wet = {"snow" if frame["snow"] else "rain"} if ahead["rain_from"] else set()
        temps = (round(ahead["temp_min_c"]), round(ahead["temp_max_c"]))
    if block[0] == "outlook":
        _, low, high, symbol, outlook, _, alert = block[:7]
        temps = (round(low), round(high))
        if outlook[0] not in ("dry", "unknown"):
            wet = (wet or set()) | {outlook[1]}
        elif not frame:
            wet = None if outlook[0] == "unknown" else set()
        sky = (
            {"sunny"}
            if symbol == "sun"
            else {"partly"}
            if symbol == "partly"
            else set()
        )
        sky |= {alert} & {"storm"}
    elif not frame:
        # A card saved without hours: the numbers in its temperature value, such as 12°C (10–14°C).
        found = [
            round(float(value))
            for row in block[1]
            if row[0] == "temperature"
            # A dash between numbers is a range; only a minus sign makes a number negative.
            for value in re.findall(
                r"(?<![\d.])-?\d+(?:\.\d+)?", re.sub("[\u2212\ufe63]", "-", str(row[1]))
            )
        ]
        temps = (min(found), max(found)) if found else None
    return {"wet": wet, "temps": temps, "sky": sky}


def titles(document):
    """Every row title outside the weather section, and every news headline."""
    for section in document["sections"]:
        for block in section[1] if section[0] != "weather" else ():
            if block[0] == "news":
                yield from (row[0] for row in block[2])
            elif block[0] in TITLE_FIELD:
                yield from (row[TITLE_FIELD[block[0]]] for row in block[1])


def headline_facts(document):
    """The headline and hello must not contradict the published weather.

    They are written last, so a fallback (a failed weather read) must not let them cite weather no card shows. Only
    clear contradictions are rejected; a claim the check can't read with confidence stands, since rejecting a correct
    headline does more harm than missing a subtle mismatch."""
    # A line break keeps "Good morning" in the hello from qualifying a claim in the headline.
    words = document["greeting"] + "\n" + document["opening"]
    for title in sorted({t.strip() for t in titles(document)}, key=len, reverse=True):
        if len(title) < 2:
            continue
        # Whole titles only: a Latin edge needs a word boundary, a Chinese one can't have one.
        edge = lambda char: r"\b" if char.isascii() and char.isalnum() else ""
        words = re.sub(
            edge(title[0]) + re.escape(title) + edge(title[-1]),
            " ",
            words,
            flags=re.IGNORECASE,
        )
    facts = [
        card_facts(block)
        for section in document["sections"]
        if section[0] == "weather"
        for block in section[1]
        if block[0] in ("weather", "outlook")
    ]
    found = weather_claims(words)
    named = named_temperatures(words)
    if not facts:
        if found or named:
            raise ValueError(
                "The headline or hello names weather, but no weather card was published; leave weather out when its "
                "read failed"
            )
        return
    # Negated storm, sun, warm or cool claims stand; negated rain and snow speak for the day unless qualified.
    claims = {kind for kind, negated, _, _ in found if not negated}
    whole_day = {
        f"no {kind}"
        for kind, negated, qualified, _ in found
        if negated and not qualified and kind in ("rain", "snow")
    }
    whole_day |= {
        "dry"
        for kind, negated, qualified, _ in found
        if kind == "dry" and not negated and not qualified
    }
    # "Dry today, rain tonight" contrasts two parts of the day: the dry part needs no time of its own.
    if any(
        kind in ("rain", "snow") and qualified and not negated
        for kind, negated, qualified, _ in found
    ):
        whole_day = set()
    partly = {kind for kind, negated, _, partial in found if partial and not negated}
    known = [fact["wet"] for fact in facts]
    wet = set().union(*filter(None, known))
    temps = [fact["temps"] for fact in facts if fact["temps"]]
    sky = set().union(*(fact["sky"] for fact in facts))
    has_outlook = any(
        block[0] == "outlook"
        for section in document["sections"]
        if section[0] == "weather"
        for block in section[1]
    )
    if "sunny" in partly and "partly" in sky:
        claims.discard("sunny")
    wrong = [
        *(
            f"{kind} (no hour ahead has {kind})"
            for kind in ("rain", "snow")
            if kind in claims and None not in known and kind not in wet
        ),
        *(
            f"{claim} all day (rain or snow is forecast)"
            for claim in sorted(whole_day)
            if (wet if claim == "dry" else {claim[3:]} & wet)
        ),
        *(
            f"{t}° (outside the published temperatures)"
            for t in sorted(named)
            if temps and not any(low - 1 <= t <= high + 1 for low, high in temps)
        ),
        *(
            f"{kind} (not in the outlook)"
            for kind in ("sunny", "storm")
            if kind in claims and kind not in sky and (kind != "sunny" or has_outlook)
        ),
        *(
            ["warm (no published high reaches 20°)"]
            if "warm" in claims and temps and max(h for _, h in temps) < WARM_C
            else []
        ),
        *(
            ["cool (no published low is 15° or below)"]
            if "cool" in claims and temps and min(l for l, _ in temps) > COOL_C
            else []
        ),
    ]
    if wrong:
        raise ValueError(
            "The headline or hello contradicts the published weather: "
            + "; ".join(wrong)
            + ". Use only the weather card's facts"
        )


def sequence(value, path, low, high):
    if not isinstance(value, list) or not low <= len(value) <= high:
        fail(path, f"expected array of {low}..{high} entries")


def sources(value, path):
    sequence(value, path, 1, 16)
    for index, pair in enumerate(value):
        here = f"{path}[{index}]"
        sequence(pair, here, 2, 2)
        text(pair[0], here + ".label", 200)
        text(pair[1], here + ".url", 2000)
        try:
            url = urlsplit(pair[1])
            valid = (
                url.scheme in ("https", "http")
                and url.hostname
                and not url.username
                and not url.password
            )
            url.port
        except ValueError:
            valid = False
        if not valid or any(c.isspace() for c in pair[1]) or "\\" in pair[1]:
            fail(here, "source requires an absolute HTTP(S) URL without credentials")


def block(value, path):
    sequence(
        value, path, 1, 9
    )  # An outlook card carries tomorrow's frame as its ninth entry.
    tag = value[0]
    if tag != "outlook":
        sequence(value, path, 2, 4)
    if tag in ("actions", "events", "decisions"):
        sequence(value, path, 2, 2)
        sequence(value[1], path + ".items", 1, 200)
        width = {"actions": 7, "events": 7, "decisions": 4}[tag]
        for row in value[1]:
            sequence(row, path + ".row", width, width)
            pattern = {
                "actions": r"(?:task|cu)_[0-9a-f]{16}",
                "events": r"(?:[0-9a-f]{16}|draft_[0-9a-f]{16}(?:@\d{4}-\d{2}-\d{2})?|hd_[0-9a-f]{16})",
                "decisions": r"(?:[0-9a-f]{16}|(?:ib|draft)_[0-9a-f]{16})",
            }[tag]
            if (
                not isinstance(row[0], str)
                or not re.fullmatch(pattern, row[0])
                or type(row[1]) is not int
                or row[1] < 1
            ):
                fail(path, "source-linked rows need a durable ID and positive revision")
            for cell in row[2:]:
                text(cell, path + ".cell", empty=True)
            if tag == "actions":
                if row[2] and not re.fullmatch(
                    r"oc_[0-9a-f]{16}|cuoc_[0-9a-f]{16}_[0-9]{8}", row[2]
                ):
                    fail(path, "invalid occurrence ID")
                if row[3]:
                    try:
                        valid = Date.fromisoformat(row[3]).isoformat() == row[3]
                    except ValueError:
                        valid = False
                    if not valid:
                        fail(path, "invalid agreed action date")
                if row[4] not in ("open", "partial", "blocked", "done"):
                    fail(path, "invalid action status")
                text(row[5], path + ".title", 600)
            elif tag == "events":
                if row[2]:
                    try:
                        valid = Date.fromisoformat(row[2]).isoformat() == row[2]
                    except ValueError:
                        valid = False
                    if not valid:
                        fail(path, "invalid event date")
                text(row[4], path + ".title", 600)
            else:
                text(row[2], path + ".title", 600)
    elif tag == "errands":
        # [id, revision, title, finding, sources, note]: one saved errand done this morning.
        # finding is what the user sees ("" keeps the row hidden); note is the dated result the next morning reads.
        sequence(value, path, 2, 2)
        sequence(value[1], path + ".items", 1, 50)
        for row in value[1]:
            sequence(row, path + ".row", 6, 6)
            if (
                not isinstance(row[0], str)
                or not re.fullmatch(r"task_[0-9a-f]{16}", row[0])
                or type(row[1]) is not int
                or row[1] < 1
            ):
                fail(path, "source-linked rows need a durable ID and positive revision")
            text(row[2], path + ".title", 600)
            text(row[3], path + ".finding", 1000, empty=True)
            if row[4] != []:
                sources(row[4], path + ".sources")
            text(row[5], path + ".note", 1000)
    elif tag == "episodes":
        # [id, title, local_title, episode, episode_title, episode_local_title, aired, cover_url], copied from the anime read.
        sequence(value, path, 2, 2)
        sequence(value[1], path + ".items", 1, 50)
        for row in value[1]:
            sequence(row, path + ".row", 8, 8)
            if not isinstance(row[0], str) or not re.fullmatch(
                r"(?:anilist|bangumi):\d{1,9}", row[0]
            ):
                fail(path, "episode rows need a source title ID")
            text(row[1], path + ".title", 300)
            for cell in row[2:6]:
                text(cell, path + ".cell", 300, empty=True)
            if (
                not row[3].strip()
                or not isinstance(row[6], str)
                or not re.fullmatch(r"\d{4}-\d{2}-\d{2}(?:T\d{2}:\d{2})?", row[6])
            ):
                fail(path, "episode rows need an episode number and broadcast date")
            if row[7] and (
                not isinstance(row[7], str) or not row[7].startswith("https://")
            ):
                fail(path, "cover images require an HTTPS URL")
            text(row[7], path + ".cover", 2000, empty=True)
    elif tag == "deals":
        # [id, name, discount_percent, final_price, original_price, sale_ends, cover_url], copied from the games read.
        sequence(value, path, 2, 2)
        sequence(value[1], path + ".items", 1, 50)
        for row in value[1]:
            sequence(row, path + ".row", 7, 7)
            if not isinstance(row[0], str) or not re.fullmatch(
                r"steam:\d{1,9}", row[0]
            ):
                fail(path, "deal rows need a Steam app ID")
            if type(row[2]) is not int or not 1 <= row[2] <= 100:
                fail(path, "deal rows need a discount percent")
            text(row[1], path + ".name", 300)
            text(row[3], path + ".price", 40)
            text(row[4], path + ".original", 40, empty=True)
            if (
                not isinstance(row[5], str)
                or row[5]
                and not re.fullmatch(r"\d{4}-\d{2}-\d{2}T\d{2}:\d{2}", row[5])
            ):
                fail(path, "sale end must be a local date and time or empty")
            if row[6] and (
                not isinstance(row[6], str) or not row[6].startswith("https://")
            ):
                fail(path, "cover images require an HTTPS URL")
            text(row[6], path + ".cover", 2000, empty=True)
    elif tag == "letter":
        # [week, [finished, habits, ideas] or null when the letter could not be written]; code builds it.
        sequence(value, path, 3, 3)
        if (
            not isinstance(value[1], str)
            or not re.fullmatch(r"\d{4}-\d{2}-\d{2}", value[1])
            or value[2] is not None
            and (
                not isinstance(value[2], list)
                or len(value[2]) != 3
                or any(type(count) is not int or count < 0 for count in value[2])
            )
        ):
            fail(
                path,
                "letter blocks are code-owned; publish the letter position as its guide says",
            )
    elif tag == "celebration":
        # [[["birthday"] | ["holiday",key,[country]] | ["days",100,first] | ["years",n,first] | ["tasks",count,total], ...],
        #  wish, secretary name]; code builds it.
        from goodmorning.calendar.public_holidays import REGIONS
        from goodmorning.records.celebrations import FESTIVALS

        sequence(value, path, 4, 4)
        sequence(value[1], path + ".items", 1, 5)
        for item in value[1]:
            counted = (
                isinstance(item, list)
                and len(item) == 3
                and type(item[1]) is int
                and item[1] > 0
            )
            festival = (
                isinstance(item, list)
                and len(item) == 3
                and item[0] == "holiday"
                and item[1] in FESTIVALS
                and isinstance(item[2], list)
                and 0 < len(item[2]) <= 5
                and all(
                    name in {region["country"] for region in REGIONS.values()}
                    for name in item[2]
                )
            )
            if not (
                item == ["birthday"]
                or festival
                or counted
                and (
                    item[0] in ("days", "years")
                    and isinstance(item[2], str)
                    and re.fullmatch(r"\d{4}-\d{2}-\d{2}", item[2])
                    or item[0] == "tasks"
                    and type(item[2]) is int
                    and item[2] >= item[1]
                )
            ):
                fail(
                    path,
                    "celebration blocks are code-owned; publish the celebration position as its guide says",
                )
        text(value[2], path + ".wish", 200)
        text(value[3], path + ".signer", 30, empty=True)
    elif tag == "holdings":
        # [symbol, name, session_date, shares, close, previous_close, cost_or_null, currency,
        #  dividends_counted, dividend_today, shares_may_have_changed], copied from the stocks read.
        # Briefings saved before dividends were counted end at currency.
        # An optional third item, {currency: {"closed": date, "next": date or null}}, marks markets whose due session never happened;
        # it is null when an optional fourth item, the index overview as [code, session_date, close, previous_close] rows, follows.
        sequence(value, path, 2, 4)
        if len(value) == 4:
            sequence(value[3], path + ".indices", 1, len(INDICES))
            if len(
                {row[0] if isinstance(row, list) and row else None for row in value[3]}
            ) != len(value[3]) or any(
                not isinstance(row, list)
                or len(row) != 4
                or row[0] not in INDICES
                or not isinstance(row[1], str)
                or not re.fullmatch(r"\d{4}-\d{2}-\d{2}", row[1])
                or any(
                    type(cell) not in (int, float) or not 0 < cell < 1e9
                    for cell in row[2:]
                )
                for row in value[3]
            ):
                fail(
                    path,
                    "index rows need a known index, a session date and two positive closes, each index once",
                )
        if (
            len(value) > 2
            and not (len(value) == 4 and value[2] is None)
            and (
                not isinstance(value[2], dict)
                or not value[2]
                or any(
                    key not in ("CNY", "USD")
                    or not isinstance(entry, dict)
                    or set(entry) != {"closed", "next"}
                    or not isinstance(entry["closed"], str)
                    or not re.fullmatch(r"\d{4}-\d{2}-\d{2}", entry["closed"])
                    or entry["next"] is not None
                    and not (
                        isinstance(entry["next"], str)
                        and re.fullmatch(r"\d{4}-\d{2}-\d{2}", entry["next"])
                    )
                    for key, entry in value[2].items()
                )
            )
        ):
            fail(
                path,
                'closed markets map CNY or USD to {"closed": date, "next": date or null}',
            )
        sequence(value[1], path + ".items", 1, 50)
        for row in value[1]:
            sequence(row, path + ".row", 8, 11)
            if (
                len(row) not in (8, 11)
                or len(row) == 11
                and (
                    any(
                        type(cell) not in (int, float) or not 0 <= cell < 1e9
                        for cell in row[8:10]
                    )
                    or type(row[10]) is not bool
                )
            ):
                fail(path, "holding rows need dividend amounts and a share-change flag")
            if not isinstance(row[0], str) or not re.fullmatch(
                r"(?:sh|sz|bj)\d{6}|us[A-Z][A-Z0-9.-]{0,9}", row[0]
            ):
                fail(path, "holding rows need an A-share or US symbol")
            text(row[1], path + ".name", 100)
            if not isinstance(row[2], str) or not re.fullmatch(
                r"\d{4}-\d{2}-\d{2}", row[2]
            ):
                fail(path, "holding rows need a session date")
            if any(
                type(cell) not in (int, float) or not 0 < cell < 1e9
                for cell in row[3:6]
            ) or (
                row[6] is not None
                and (type(row[6]) not in (int, float) or not 0 < row[6] < 1e9)
            ):
                fail(
                    path,
                    "holding rows need positive shares, prices and an optional cost",
                )
            if row[7] not in ("CNY", "USD"):
                fail(path, "holding rows need CNY or USD")
    elif tag in ("p", "list"):
        sequence(value, path, 2, 3 if tag == "p" else 2)
        if tag == "p":
            text(value[1], path + ".text")
            if len(value) == 3:
                sources(value[2], path + ".sources")
        else:
            sequence(value[1], path + ".items", 1, 200)
            for item in value[1]:
                text(item, path + ".item")
    elif tag in ("tasks", "flexible"):
        sequence(value, path, 2, 2)
        sequence(value[1], path + ".items", 1, 200)
        for index, row in enumerate(value[1]):
            here = f"{path}.items[{index}]"
            sequence(
                row, here, 4 if tag == "flexible" else 3, 4 if tag == "flexible" else 3
            )
            if tag == "flexible":
                text(row[0], here + ".date", 10, empty=True)
                if row[0]:
                    try:
                        valid = Date.fromisoformat(row[0]).isoformat() == row[0]
                    except ValueError:
                        valid = False
                    if not valid:
                        fail(
                            here + ".date",
                            "use YYYY-MM-DD or an empty string for no assigned date",
                        )
                row = row[1:]
            if row[0] not in ("open", "done", "partial", "blocked"):
                fail(here, "status must be open/done/partial/blocked")
            text(row[1], here + ".title", 600)
            text(row[2], here + ".detail", empty=True)
    elif tag in ("table", "agenda"):
        sequence(value, path, 3 if tag == "table" else 2, 3)
        columns = (
            value[1]
            if tag == "table"
            else (value[2] if len(value) == 3 else AGENDA_LABELS)
        )
        rows = value[2] if tag == "table" else value[1]
        sequence(
            columns,
            path + ".columns",
            1 if tag == "table" else 5,
            16 if tag == "table" else 5,
        )
        for label in columns:
            text(label, path + ".label", 200)
        sequence(rows, path + ".rows", 1, 200)
        for index, row in enumerate(rows):
            sequence(row, f"{path}.rows[{index}]", len(columns), len(columns))
            for cell in row:
                text(cell, path + ".cell", empty=True)
            if tag == "agenda":
                text(row[1], path + ".time", 200)
                text(row[2], path + ".event", 600)
    elif tag == "weather":
        sequence(value, path, 2, 3)
        if len(value) == 3:
            weather_frame(value[2], path + ".frame")
        sequence(value[1], path + ".cards", 1, 4)
        order = []
        for index, row in enumerate(value[1]):
            here = f"{path}.cards[{index}]"
            sequence(row, here, 3, 4)
            if not isinstance(row[0], str) or row[0] not in WEATHER:
                fail(here, "unknown weather card type")
            order.append(list(WEATHER).index(row[0]))
            if row[1] is not None:
                text(row[1], here + ".value", 100)
            text(row[2], here + ".detail")
            if len(row) == 4:
                text(row[3], here + ".label", 200)
        if order != sorted(set(order)):
            fail(
                path,
                "weather order is temperature, precipitation, applicable warning, air; no duplicates",
            )
    elif tag == "outlook":
        # [outlook, low, high, icon, sky, compare, alert, bring, frame?]: the evening's card for tomorrow, filled by code from the weather read.
        # An optional ninth item is tomorrow's hourly frame; earlier cards have none and show the range only.
        if len(value) == 1:
            fail(
                path,
                "the weather read supplies this card; if the read failed, publish one paragraph saying so instead",
            )
        sequence(value, path, 8, 9)
        _, low, high, symbol, sky, compare, alert, bring = value[:8]
        if len(value) == 9:
            weather_frame(value[8], path + ".frame")
        clock = lambda v: (
            isinstance(v, str) and re.fullmatch(r"(0[6-9]|1\d|2[0-4]):00", v)
        )
        if (
            type(low) is not int
            or type(high) is not int
            or not -99 <= low <= high <= 99
            or symbol not in ("sun", "partly", "cloud", "rain", "snow", "storm")
            or compare not in (None, *COMPARE_TEXT)
            or alert not in (None, *ALERT_TEXT)
        ):
            fail(path, "invalid outlook card")
        sequence(sky, path + ".sky", 1, 4)
        shape = {
            "dry": 1,
            "unknown": 1,
            "likely": 2,
            "all": 2,
            "until": 3,
            "from": 3,
            "on-off": 3,
            "between": 4,
        }.get(sky[0])
        if (
            len(sky) != shape
            or (shape > 1 and sky[1] not in SKY_TEXT[sky[0]])
            or not all(clock(v) for v in sky[2:])
        ):
            fail(path + ".sky", "invalid outlook sky")
        sequence(bring, path + ".bring", 1, 6)
        for item in bring:
            sequence(item, path + ".bring", 1, 2)
            if (
                item[0] not in BRING_TEXT
                or (len(item) == 2) != (item[0] == "umbrella-after")
                or not all(clock(v) for v in item[1:])
            ):
                fail(path + ".bring", "invalid outlook item")
    elif tag == "news":
        sequence(value, path, 3, 4)
        text(value[1], path + ".category", 200)
        sequence(value[2], path + ".stories", 1, 200)
        for index, row in enumerate(value[2]):
            here = f"{path}.stories[{index}]"
            sequence(row, here, 3, 3)
            text(row[0], here + ".headline", 600)
            text(row[1], here + ".summary")
            sources(row[2], here + ".sources")
        if len(value) == 4 and (
            not isinstance(value[3], str) or not re.fullmatch("[A-Z]{2}", value[3])
        ):
            fail(path, "country flag requires a two-letter country code")
    else:
        fail(
            path,
            "unknown block type; use p/list/table/agenda/tasks/weather/news/flexible/episodes/deals/holdings/outlook/letter/celebration",
        )


def validate(data, partial=False):
    required = {"v", "greeting", "opening", "sections"}
    if (
        not isinstance(data, dict)
        or not required <= data.keys()
        or data.keys() - required - {"closing", "lang"}
    ):
        fail(
            "document",
            "required keys v/greeting/opening/sections; optional closing/lang only",
        )
    if type(data["v"]) is not int or data["v"] not in (1, 2):
        fail("v", "unsupported version; preserve the original")
    for key in ("greeting", "opening"):
        # A morning preview leaves both empty until finish; a saved edition always has them.
        text(data[key], key, 350, empty=partial)
    if "closing" in data:
        text(data["closing"], "closing", 600)
    if "lang" in data and (
        not isinstance(data["lang"], str)
        or not re.fullmatch("[a-z]{2,3}(?:-[A-Za-z0-9]{2,8})*", data["lang"])
    ):
        fail("lang", "expected a language tag such as en or zh-CN")
    sequence(data["sections"], "sections", 0 if partial else 1, 80)
    for index, section in enumerate(data["sections"]):
        path = f"sections[{index}]"
        sequence(section, path, 2, 4)
        if not isinstance(section[0], str) or section[0] not in TITLES:
            fail(
                path,
                "unknown section type; use notes plus an explicit title for custom content",
            )
        sequence(section[1], path + ".blocks", 1, 100)
        flexible_seen = False
        for number, value in enumerate(section[1]):
            block(value, f"{path}.blocks[{number}]")
            if data["v"] == 1 and value[0] in (
                "actions",
                "events",
                "decisions",
                "errands",
            ):
                fail(path, "source-linked blocks require native v2")
            if data["v"] == 2:
                if section[0] in (
                    "must-do",
                    "nice-to-do",
                    "reminders",
                    "still-open",
                    "tomorrow",
                    "notes",
                ):
                    fail(path, "v2 uses Schedule, Tasks, Reminders and Today review")
                owner = {
                    "actions": ("tasks", "today"),
                    "events": ("schedule",),
                    "decisions": ("attention",),
                    "errands": ("tasks",),
                }
                if value[0] in ("tasks", "flexible", "agenda"):
                    fail(path, "v2 actions/events require source-linked blocks")
                if value[0] in owner and section[0] not in owner[value[0]]:
                    fail(path, "source-linked block has the wrong section owner")
            if value[0] == "outlook" and (
                section[0] != "weather" or len(section[1]) != 1
            ):
                fail(
                    path,
                    "the outlook card stands alone in the weather section; put any words in the note",
                )
            if (value[0] == "episodes") != (section[0] == "anime") and value[0] != "p":
                fail(
                    path,
                    "episodes blocks belong in the anime section, which holds only episodes and paragraphs",
                )
            if (value[0] == "deals") != (section[0] == "games") and value[0] != "p":
                fail(
                    path,
                    "deals blocks belong in the games section, which holds only deals and paragraphs",
                )
            if (value[0] == "holdings") != (section[0] == "stocks") and value[0] != "p":
                fail(
                    path,
                    "holdings blocks belong in the stocks section, which holds only holdings and paragraphs",
                )
            if (
                (value[0] == "letter") != (section[0] == "letter")
                or section[0] == "letter"
                and len(section[1]) != 1
            ):
                fail(path, "the weekly letter section holds exactly one letter block")
            if (
                (value[0] == "celebration") != (section[0] == "celebration")
                or section[0] == "celebration"
                and len(section[1]) != 1
            ):
                fail(
                    path, "the celebration section holds exactly one celebration block"
                )
            if value[0] == "flexible":
                if section[0] not in ("schedule", "tomorrow"):
                    fail(
                        path,
                        "flexible schedules belong in schedule or tomorrow, not reminders/notes",
                    )
                flexible_seen = True
            elif value[0] == "agenda" and flexible_seen:
                fail(path, "put timed agenda blocks before flexible schedules")
        if len(section) >= 3:
            text(section[2], path + ".note", 600, empty=True)
        if len(section) == 4:
            text(section[3], path + ".title", 200)
    return data


def parse(source, partial=False):
    try:
        if len(source.encode("utf-8")) > MAX_BYTES:
            fail("document", "exceeds 150000 bytes")
    except (AttributeError, UnicodeError) as error:
        raise ValueError("document: expected valid UTF-8 text") from error

    def pairs(entries):
        result = {}
        for key, value in entries:
            if key in result:
                fail("document", "duplicate object key")
            result[key] = value
        return result

    try:
        data = json.loads(
            source,
            object_pairs_hook=pairs,
            parse_constant=lambda _: fail(
                "document", "non-finite numbers are not allowed"
            ),
        )
        return validate(data, partial=partial)
    except (TypeError, RecursionError, UnicodeError) as error:
        raise ValueError("document: invalid structure or encoding") from error


def encode(data):
    source = (
        json.dumps(validate(data), ensure_ascii=False, separators=(",", ":")) + "\n"
    )
    if len(source.encode("utf-8")) > MAX_BYTES:
        fail("document", "canonical form exceeds 150000 bytes")
    return source


def validate_task_ownership(data):
    """Reject repeated task cards on write; historical documents remain readable."""
    seen = {}
    for index, section in enumerate(data["sections"]):
        for number, value in enumerate(section[1]):
            if value[0] not in ("tasks", "flexible"):
                continue
            for row_number, row in enumerate(value[1]):
                day = row[0] if value[0] == "flexible" else None
                title = " ".join(row[-2].split())
                path = f"sections[{index}].blocks[{number}].items[{row_number}]"
                previous = seen.setdefault(title, {})
                # Distinct dated occurrences of recurring work are not duplicates.
                if previous and (day is None or None in previous or day in previous):
                    fail(
                        path,
                        "duplicate task card; keep one section owner, already listed at "
                        + next(iter(previous.values())),
                    )
                previous[day] = path
    if data["v"] == 2:
        identities = set()
        for section in data["sections"]:
            for value in section[1]:
                if value[0] not in ("actions", "events", "decisions", "errands"):
                    continue
                for row in value[1]:
                    identity = (
                        value[0],
                        "outcome" if section[0] == "today" else "action",
                        row[0],
                        row[2] if value[0] == "actions" else "",
                    )
                    if identity in identities:
                        fail(
                            "sections",
                            "duplicate source card; keep one owner per occurrence",
                        )
                    identities.add(identity)
    return data


def strings(value):
    """Decoded text for reply lint; JSON escapes must not hide routine boilerplate."""
    if isinstance(value, str):
        yield value
    elif isinstance(value, dict):
        for child in value.values():
            yield from strings(child)
    elif isinstance(value, list):
        for child in value:
            yield from strings(child)


def visible_text(value):
    from .briefing_web import visible_text as _visible_text

    return _visible_text(value)


def escaped(value):
    return html.escape(visible_text(value))


def citations(value):
    return " ".join(
        f'<a href="{html.escape(url, quote=True)}" target="_blank" rel="noopener noreferrer">{escaped(label)}</a>'
        for label, url in value
    )


def _project_of(detail):
    import re as _re

    if not detail or not isinstance(detail, str):
        return ""
    match = _re.search(r"(?:Project|项目)\s*[:：]\s*([^·|\n]+)", detail)
    return match.group(1).strip() if match else ""


def _detail_for_project_group(detail, project, title=""):
    import re as _re

    if not detail or not isinstance(detail, str):
        return ""
    text = detail.strip()
    if title:
        title_norm = " ".join(title.split())
        collapsed = " ".join(text.split())
        if collapsed == title_norm:
            text = ""
        elif collapsed.startswith(title_norm):
            remainder = collapsed[len(title_norm) :].lstrip()
            remainder = _re.sub(r"^[|·—\-–:;,.]+\s*", "", remainder)
            text = remainder
    if not text.strip():
        # Title-only duplication: nothing extra to show; structured badges follow.
        return ""
    text = _re.sub(
        r"\|\s*deadline\s+\d{4}-\d{2}-\d{2}(\s*\(soft\))?",
        "",
        text,
        flags=_re.IGNORECASE,
    )
    text = _re.sub(
        r"(?:^|[·|])\s*deadline\s+\d{4}-\d{2}-\d{2}(\s*\(soft\))?",
        "",
        text,
        flags=_re.IGNORECASE,
    )
    if project:
        text = _re.sub(r"(?:Project|项目)\s*[:：]\s*" + _re.escape(project), "", text)
    else:
        # Still drop any embedded project badge; the subgroup heading owns it.
        text = _re.sub(r"(?:Project|项目)\s*[:：]\s*[^·|\n]+", "", text)
    # Group heading already explains the date; drop the inline suffix.
    text = _re.sub(
        r"To be scheduled|No workday assigned|待安排|还没定在哪天做", "", text
    )
    parts = [
        p.strip(" \t|·—-–:;,") for p in _re.split(r"[·\n]+", text.replace("|", "·"))
    ]
    parts = [p for p in parts if p and p not in (".",)]
    return " · ".join(parts).strip(" \t·|")


def _humanize_iso_in_text(text, reference=None):
    return ui.human_dates(text, reference)


def _human_due(text, reference=None):
    # Labelled deadlines read like the page's other dates; free prose keeps its own wording.
    return re.sub(
        r"((?:Due|Soft target|截止|弹性目标日期)\s*[:：]\s*)(\d{4}-\d{2}-\d{2})\b",
        lambda match: match[1] + ui.day_text(match[2], reference=reference),
        text or "",
    )


def _decision_display(title, detail, reference=None):
    import re as _re

    clean_title = (
        _re.sub(
            r"^(?:Review calendar change|Calendar (?:change|update)|有日历变更等你确认)\s*[:：]\s*",
            "",
            (title or "").strip(),
            flags=_re.IGNORECASE,
        ).strip()
        or title
    )
    text = _humanize_iso_in_text(detail, reference)
    parts = [
        p.strip() for p in _re.split(r"[·\n]+", text.replace("|", "·")) if p.strip()
    ]
    # Bare default status adds noise; the card title already carries cancellations.
    parts = [
        p
        for p in parts
        if p.lower() not in ("confirmed", "cancelled", "已确认", "已取消")
    ]
    # Combine same-day pairs like "Fri 23 Oct 11:00 · Fri 23 Oct 12:00" into a range.
    if len(parts) >= 2:
        combined = []
        skip_next = False
        for index, part in enumerate(parts):
            if skip_next:
                skip_next = False
                continue
            nxt = parts[index + 1] if index + 1 < len(parts) else ""
            first = _re.match(r"^(.+) (\d{2}:\d{2})$", part)
            second = _re.match(r"^(.+) (\d{2}:\d{2})$", nxt)
            if first and second and first.group(1) == second.group(1):
                combined.append(f"{first.group(1)} {first.group(2)}–{second.group(2)}")
                skip_next = True
            else:
                combined.append(part)
        parts = combined
    return clean_title, " · ".join(parts)


def _render_project_subgroups(rows, images, briefing_date, collapse=True):
    import re as _re

    # rows: [[status, title, detail]] in code-owned relevance order; keep it inside groups.
    subgroups = {}
    for status, title, detail in rows:
        project = _project_of(detail)
        subgroups.setdefault(project, []).append(
            [status, title, _detail_for_project_group(detail, project, title)]
        )

    def _urgency(items):
        hard_dates, soft_dates = [], []
        for _, _, detail in items:
            for match in _re.finditer(
                r"(Soft target|Due|弹性目标日期|截止)\s*[:：]\s*(\d{4}-\d{2}-\d{2})",
                detail,
            ):
                (
                    hard_dates if match.group(1) in ("Due", "截止") else soft_dates
                ).append(match.group(2))
        if hard_dates:
            return (False, min(hard_dates), True)
        if soft_dates:
            return (True, min(soft_dates), False)
        return (True, "9999", False)

    ordered = sorted(
        subgroups.items(),
        key=lambda kv: (*_urgency(kv[1])[:2], kv[0] == "", -len(kv[1]), kv[0].lower()),
    )
    urgencies = {id(items): _urgency(items) for _, items in ordered}
    collapsible = collapse and sum(len(items) for _, items in ordered) > 4
    body = []
    for index, (project, items) in enumerate(ordered):
        # Lift a shared due date to the heading so it is not repeated per card.
        # Compare date tokens so mixed hard/soft labels on the same date still lift (hard wins).
        dates = set()
        for _, _, detail in items:
            found = _re.findall(
                r"(?:Soft target|Due|弹性目标日期|截止)\s*[:：]\s*(\d{4}-\d{2}-\d{2})",
                detail,
            )
            dates.add(found[0] if len(found) == 1 else "")
        shared_date = next(iter(dates)) if len(dates) == 1 and next(iter(dates)) else ""
        shared_due = ""
        if shared_date:
            hards = sum("Due" in d or "截止" in d for _, _, d in items)
            at = next(
                (
                    _re.search(r"(?:Due|截止)\s*[:：]\s*\S+", d)
                    for _, _, d in items
                    if _re.search(r"(?:Due|截止)\s*[:：]", d)
                ),
                None,
            )
            soft = next(
                (
                    _re.search(r"(?:Soft target|弹性目标日期)\s*[:：]\s*\S+", d)
                    for _, _, d in items
                    if _re.search(r"(?:Soft target|弹性目标日期)\s*[:：]", d)
                ),
                None,
            )
            picked = (
                (at.group(0) if at else None)
                if hards
                else (soft.group(0) if soft else None)
            )
            shared_due = picked.strip() if picked else ""
        display_items = []
        for status, title, detail in items:
            if shared_due:
                detail = detail.replace(shared_due, "")
                parts = [
                    p.strip(" \t|·—-–:;,")
                    for p in _re.split(r"[·\n]+", detail.replace("|", "·"))
                ]
                detail = " · ".join(p for p in parts if p).strip(" \t·|")
            display_items.append([status, title, detail])
        label = project if project else ui.ui("General")
        count = f'<span class="project-count">{len(display_items)}</span>'
        due_badge = (
            f' <span class="project-due">{escaped(_human_due(shared_due, briefing_date))}</span>'
            if shared_due
            else ""
        )
        heading = f'<span class="project-name" data-content>{escaped(project) if project else label}</span>{due_badge} {count}'
        task_list = render_block(["tasks", display_items], images, briefing_date)
        if len(ordered) == 1 and not project:
            body.append(task_list)
        elif collapsible:
            has_hard = urgencies[id(items)][2]
            open_attr = " open" if (index < 2 or has_hard) else ""
            body.append(
                f'<details class="task-project"{open_attr}><summary class="task-project-heading">{heading}</summary>{task_list}</details>'
            )
        else:
            body.append(
                f'<div class="task-project"><h4 class="task-project-heading">{heading}</h4>{task_list}</div>'
            )
    return "".join(body)


HEADS_UP = (
    "Heads-up only; nothing to tick off",
    "Heads-up: this can only be done on its day",
)


def later(day, briefing_date):
    """A day after tomorrow: shown early because the user asked for advance notice."""
    try:
        return bool(
            briefing_date
            and day
            and (Date.fromisoformat(day) - Date.fromisoformat(briefing_date)).days > 1
        )
    except ValueError:
        return False


def action_day(day, briefing_date):
    if not day:
        return ui.ui("To be scheduled")
    if briefing_date and day < briefing_date:
        return ui.ui("Still open") + " — " + ui.agenda_day(day)
    if later(day, briefing_date):
        return ui.ui("Coming up") + " — " + ui.agenda_day(day)
    return ui.agenda_day(day, briefing_date)


def holdings_markup(rows, briefing_date, closed=None, indices=()):
    """Each market's latest closed session: totals and its main indices first, then every holding's day and total gain/loss.

    closed marks markets whose due session never happened (weekends, holidays); such a market leads with that fact and
    its next trading day when known, keeps the last session as a short recap, and folds its holdings away."""
    closed = closed or {}

    def signed(amount, symbol="", suffix=""):
        sign = "+" if amount > 0.005 else "−" if amount < -0.005 else ""
        return f"{sign}{symbol}{abs(amount):,.2f}{suffix}"

    def trend(amount):
        return (
            "is-up" if amount > 0.005 else "is-down" if amount < -0.005 else "is-flat"
        )

    def price(amount):
        # At least two decimals; dividends may need four (¥2.5797).
        text = f"{amount:,.4f}".rstrip("0")
        return text + "0" * (2 - len(text.partition(".")[2]))

    def count(amount):
        return (
            f"{amount:,}"
            if type(amount) is int
            else f"{amount:,.4f}".rstrip("0").rstrip(".")
        )

    markets = []
    for currency, market in (("CNY", "A-shares"), ("USD", "US stocks")):
        group = [
            row + [0, 0, False][len(row) - 8 :] for row in rows if row[7] == currency
        ]
        if not group:
            continue
        money = "¥" if currency == "CNY" else "$"
        session = max(row[2] for row in group)
        change = sum((row[4] - row[5]) * row[3] for row in group)
        before = sum(row[5] * row[3] for row in group)
        costed = [row for row in group if row[6]]
        meta = (
            ui.ui("Market value")
            + f" {money}{sum(row[4] * row[3] for row in group):,.2f}"
        )
        if costed:
            total = sum((row[4] - row[6] + row[8]) * row[3] for row in costed)
            label = (
                ui.ui("Total gain/loss")
                if len(costed) == len(group)
                else ui.ui("Total gain/loss ({count} with a cost)", count=len(costed))
            )
            meta += (
                f' · {label} <span class="{trend(total)}">{signed(total, money)}</span>'
            )
        # Indices from another session would compare different days, so only the market's own session shows.
        tiles = [
            f'<li><span class="holding-index-name">{ui.ui(INDICES[code][0])}</span> <span class="holding-index-level">{close:,.2f}</span> '
            f'<span class="{trend(close - previous)}">{signed((close - previous) / previous * 100, suffix="%")}</span></li>'
            for code, day, close, previous in indices
            if INDICES[code][1] == currency and day == session
        ]
        strip = f'<ul class="holding-indices">{"".join(tiles)}</ul>' if tiles else ""
        items = []
        for (
            symbol,
            name,
            day,
            shares,
            close,
            previous,
            cost,
            _,
            counted,
            today,
            changed,
        ) in group:
            move = (close - previous) * shares
            # The day's move leads on the right; total gain/loss, then shares × close, are the detail.
            detail = []
            if cost:
                gain = close - cost + counted
                detail.append(
                    f'<span>{ui.ui("Total")} <span class="{trend(gain)}">{signed(gain * shares, money)} '
                    f"({signed(gain / cost * 100, suffix='%')})</span></span>"
                )
            detail.append(f"<span>{count(shares)} × {money}{price(close)}</span>")
            if day < session:
                detail.append(
                    f'<span class="holding-paused">{ui.ui("No trading")}</span>'
                )
            notes = []
            if today:
                notes.append(
                    ui.ui(
                        "Ex-dividend {amount}/share, counted in Total"
                        if cost and counted >= today
                        else "Ex-dividend {amount}/share",
                        amount=money + price(today),
                    )
                )
            if changed:
                notes.append(
                    ui.ui(
                        "Bonus or transfer shares may have changed your share count; tell your secretary your current shares"
                    )
                )
            items.append(
                f'<li class="holding-row"><div class="holding-copy"><div class="holding-title"><h4 class="holding-name" data-content>'
                f'{escaped(name)}</h4><span class="holding-code">{escaped(symbol[2:])}</span></div>'
                f'<p class="holding-detail">{"".join(detail)}</p>{"".join(f'<p class="holding-note">{note}</p>' for note in notes)}</div><div class="holding-change {trend(move)}">'
                f'<span class="holding-amount">{signed(move, money)}</span>'
                f'<span class="holding-percent">{signed((close - previous) / previous * 100, suffix="%")}</span></div></li>'
            )
        result = (
            f'<p class="holding-total {trend(change)}"><span class="holding-amount">{signed(change, money)}</span>'
            f'<span class="holding-percent">{signed(change / before * 100, suffix="%")}</span></p>'
        )
        listing = f'<ul class="holding-list">{"".join(items)}</ul>'
        if currency in closed:
            moves = sorted(group, key=lambda row: (row[4] - row[5]) / row[5])
            movers = [
                ui.ui(
                    "{up} up · {down} down",
                    up=sum(row[4] > row[5] for row in group),
                    down=sum(row[4] < row[5] for row in group),
                )
            ]
            for label, row in (("Top gainer", moves[-1]), ("Top loser", moves[0])):
                if (row[4] > row[5]) if label == "Top gainer" else (row[4] < row[5]):
                    movers.append(
                        f"<span>{ui.ui(label)} <span data-content>{escaped(row[1])}</span> "
                        f'<span class="{trend(row[4] - row[5])}">{signed((row[4] - row[5]) / row[5] * 100, suffix="%")}</span></span>'
                    )
            # Exchange dates: for a user far from New York the closed US day is often not the briefing day.
            day, upcoming = closed[currency]["closed"], closed[currency]["next"]
            status = (
                ui.ui("Closed today")
                if day == briefing_date
                else f"{ui.day_label(day, reference=briefing_date)} · {ui.ui('Closed')}"
            )
            following = (
                f'<p class="holding-status">{ui.ui("Next trading day")} {ui.day_label(upcoming, reference=briefing_date)}</p>'
                if upcoming
                else ""
            )
            markets.append(
                f'<div class="holding-market is-closed"><div class="holding-summary">'
                f"<h3>{ui.ui(market)} · {status}</h3>{following}"
                f'<div class="holding-recap"><p class="holding-recap-label">{ui.ui("Last trading day")} · '
                f'{ui.day_label(session, reference=briefing_date)}</p>{result}<p class="holding-movers">{" · ".join(movers)}</p></div>'
                f'<p class="holding-meta">{meta}</p>{strip}</div>'
                f'<details class="holding-details"><summary>{ui.ui("All {count} holdings", count=len(group))}</summary>{listing}</details></div>'
            )
            continue
        markets.append(
            f'<div class="holding-market"><div class="holding-summary"><h3>{ui.ui(market)} · {ui.day_label(session, reference=briefing_date)}</h3>'
            f'{result}<p class="holding-meta">{meta}</p>{strip}</div>{listing}</div>'
        )
    return '<div class="holdings">' + "".join(markets) + "</div>"


def letter_counts(counts):
    """Things finished, habits kept going and new ideas, leaving out the ones with none."""
    parts = [
        ui.ui(single if count == 1 else many, count=count)
        for count, single, many in zip(
            counts,
            ("1 thing finished", "1 habit kept going", "1 new idea"),
            (
                "{count} things finished",
                "{count} habits kept going",
                "{count} new ideas",
            ),
        )
        if count
    ]
    return '<p class="letter-counts">' + " · ".join(parts) + "</p>" if parts else ""


def render_block(value, images, briefing_date=None):
    tag = value[0]
    if tag == "actions":
        groups = {}
        for row in value[1]:
            groups.setdefault(row[3], []).append([row[4], row[5], row[6]])
        # Only the undated backlog folds away; everything on a dated day stays visible.
        return "".join(
            '<div class="action-group"><h3 class="agenda-day">'
            + action_day(day, briefing_date)
            + "</h3>"
            + _render_project_subgroups(rows, images, briefing_date, collapse=not day)
            + "</div>"
            for day, rows in groups.items()
        )
    if tag == "errands":
        items = []
        for _, _, title, finding, links, _ in value[1]:
            if not finding:
                continue  # Checked, but nothing the user asked to hear.
            cited = " " + citations(links) if links else ""
            items.append(
                f'<li class="task-card task"><div class="task-title"><span class="check is-note" aria-hidden="true"></span>{escaped(title)}</div>'
                f'<div class="task-detail">{escaped(finding)}{cited}</div></li>'
            )
        return (
            (
                '<div class="action-group"><h3 class="agenda-day">'
                + ui.ui("Checked for you this morning")
                + "</h3>"
                '<ul class="task-list">' + "".join(items) + "</ul></div>"
            )
            if items
            else ""
        )
    if tag == "events":
        return render_block(
            ["agenda", [r[2:] for r in value[1]]], images, briefing_date
        )
    if tag == "decisions":
        items = []
        for row in value[1]:
            disp_title, disp_detail = _decision_display(row[2], row[3], briefing_date)
            # Short facts (source, time, place) share a line; each longer explanation gets its own.
            parts = disp_detail.split(" · ") if disp_detail else []
            short, long = (
                [p for p in parts if len(p) <= 32],
                [p for p in parts if len(p) > 32],
            )
            detail = (
                f'<div class="decision-meta">{escaped(" · ".join(short))}</div>'
                if short
                else ""
            ) + "".join(
                f'<div class="decision-detail">{escaped(p)}</div>' for p in long
            )
            # A bare event ID is a calendar change that already applied: a notice, nothing to review.
            ask = (
                ""
                if re.fullmatch("[0-9a-f]{16}", row[0])
                else (
                    f'<a class="decision-ask" href="/chat" data-quick-ask="Let’s look at “{{title}}” together." data-quick-ask-title="{escaped(disp_title)}">'
                    + ui.ui("Review with your secretary")
                    + "</a>"
                )
            )
            # The page asks which inbox entries are ideas and adds their Done button.
            entry = (
                f' data-entry="{row[0]}"'
                if re.fullmatch("ib_[0-9a-f]{16}", row[0])
                else ""
            )
            items.append(
                f'<li class="decision-card"{entry}><div class="decision-title">'
                + escaped(disp_title)
                + "</div>"
                + detail
                + ask
                + "</li>"
            )
        return '<ul class="decision-list">' + "".join(items) + "</ul>"
    if tag == "p":
        return (
            "<p>"
            + escaped(value[1])
            + (" " + citations(value[2]) if len(value) == 3 else "")
            + "</p>"
        )
    if tag == "list":
        return (
            "<ul>"
            + "".join("<li>" + escaped(item) + "</li>" for item in value[1])
            + "</ul>"
        )
    if tag == "tasks":
        items = []
        for status, title, detail in value[1]:
            status_label = "Completed" if status == "done" else "Not completed"
            tick = (
                '<svg viewBox="0 0 24 24" fill="none" stroke="currentColor" stroke-width="3" stroke-linecap="round" stroke-linejoin="round" aria-hidden="true" focusable="false"><path d="m5 12.5 4.5 4.5L19 7"/></svg>'
                if status == "done"
                else ""
            )
            # A read-only status dot; nothing here looks like a checkbox to tick.
            mark = (
                '<span class="check'
                + (" is-" + status if status in ("done", "partial", "blocked") else "")
                + '" role="img" data-ui-aria-label="'
                + status_label
                + '" aria-label="'
                + ui.text(status_label)
                + '">'
                + tick
                + "</span>"
            )
            if status == "open" and any(
                detail.startswith(ui.text(note, lang=lang))
                for note in HEADS_UP
                for lang in ("en", "zh-CN")
            ):
                mark = '<span class="check is-note" aria-hidden="true"></span>'  # Same circle, but no "Not completed" status to announce.
            label = (
                '<span class="task-status">' + ui.ui(status.capitalize()) + "</span> "
                if status in ("partial", "blocked")
                else ""
            )
            detail_html = (
                f'<div class="task-detail">{label}{escaped(_human_due(detail, briefing_date))}</div>'
                if (detail or label)
                else ""
            )
            items.append(
                f'<li class="task-card task"><div class="task-title">{mark}{escaped(title)}</div>{detail_html}</li>'
            )
        return '<ul class="task-list">' + "".join(items) + "</ul>"
    if tag == "flexible":
        groups = {}
        for date, status, title, detail in value[1]:
            groups.setdefault(date, []).append([status, title, detail])
        body = "".join(
            '<div class="flexible-group"><h4 class="agenda-day">'
            + (
                ui.agenda_day(date, briefing_date)
                if date
                else ui.ui("No date assigned")
            )
            + "</h4>"
            + render_block(["tasks", rows], images, briefing_date)
            + "</div>"
            for date, rows in groups.items()
        )
        return (
            '<div class="flexible-schedule"><h3 class="flexible-title">'
            + ui.ui("Flexible schedule")
            + "</h3>"
            + body
            + "</div>"
        )
    if tag == "table":
        columns, rows = value[1:]
        headers = "".join("<th>" + escaped(label) + "</th>" for label in columns)
        body = "".join(
            "<tr>" + "".join("<td>" + escaped(cell) + "</td>" for cell in row) + "</tr>"
            for row in rows
        )
        return f'<div class="table-scroll" tabindex="0" role="region" data-ui-aria-label="Briefing table; scroll horizontally if needed" aria-label="{ui.text("Briefing table; scroll horizontally if needed")}"><table><thead><tr>{headers}</tr></thead><tbody>{body}</tbody></table></div>'
    if tag == "agenda":
        labels = value[2] if len(value) == 3 else AGENDA_LABELS
        groups, previous = [], None
        for date, time, event, place, prep in value[1]:
            if date != previous:
                if groups:
                    groups.append("</ol></div>")
                heading = (
                    '<h3 class="agenda-day">'
                    + icon("calendar")
                    + (ui.ui("Coming up") + " — " if later(date, briefing_date) else "")
                    + ui.agenda_day(date, briefing_date)
                    + "</h3>"
                    if date
                    else ""
                )
                groups.append(
                    '<div class="agenda-group">'
                    + heading
                    + '<ol class="agenda-events">'
                )
                previous = date
            # The day heading already names the date, so cards don't repeat it.
            fields = (
                [(labels[3], place, "pin"), (labels[4], prep, "list")]
                if date
                else [
                    (labels[0], date, "calendar"),
                    (labels[3], place, "pin"),
                    (labels[4], prep, "list"),
                ]
            )
            # The pin and list icons stand in for the Place and Preparation labels; screen readers still hear them.
            detail = "".join(
                f'<div class="event-detail">{icon(symbol)}<div><span class="visually-hidden">{escaped(label) if len(value) == 3 else ui.ui(label)}: </span>{escaped(content)}</div></div>'
                for label, content, symbol in fields
                if content
            )
            groups.append(
                f'<li class="agenda-event"><div class="event-time">{icon("clock")}<span>{escaped(time)}</span></div><div class="event-copy"><h4>{escaped(event)}</h4>{detail}</div></li>'
            )
        return '<div class="agenda">' + "".join(groups) + "</ol></div></div>"
    if tag == "weather":
        cards = []
        frame = value[2] if len(value) == 3 else None
        for row in value[1]:
            card, metric, detail, *custom = row
            label, symbol, style = WEATHER[card]
            summary = weather_summary(card, frame) if frame else None
            if summary:
                main, sub = summary
            else:
                main, sub = (
                    weather_parts(card, metric) if metric is not None else (None, None)
                )
                main, sub = (
                    escaped(main) if main else main,
                    escaped(sub) if sub else sub,
                )
            if main is None:
                metric = ""
            elif sub:
                metric = f'<p class="weather-value"><span class="weather-main">{main}</span><span class="weather-sub">{sub}</span></p>'
            else:
                metric = f'<p class="weather-value"><span class="weather-main">{main}</span></p>'
            source, stamp = (
                "",
                (frame.get("as_of") or {}).get("air" if card == "air" else "forecast")
                if frame and card != "warning"
                else None,
            )
            if stamp:
                words = (
                    "Couldn't refresh · as of {time}" if stamp[1] else "As of {time}"
                )
                metric += f'<p class="weather-asof{" stale" if stamp[1] else ""}">{ui.ui(words, time=stamp[0])}</p>'
            has_air = bool(
                frame and (frame["hours"][0][2] is not None or frame.get("air_now"))
            )
            if (
                frame
                and card in ("temperature", "precipitation", "air")
                and (card != "air" or has_air or stamp)
            ):
                url = frame["links"]["air" if card == "air" else "forecast"]
                name = "Open-Meteo" if card != "air" else air_source_name(url)
                purpose = ui.text(
                    "Air quality source: {name}"
                    if card == "air"
                    else "Forecast source: {name}",
                    name=name,
                )
                source = (
                    f'<a class="weather-tile-source" href="{escaped(url)}" target="_blank" rel="noopener noreferrer" '
                    f'aria-label="{escaped(purpose)}" title="{escaped(purpose)}">{name}<span aria-hidden="true"> ↗</span></a>'
                )
            chart = weather_chart(card, frame) if frame else ""
            # A dot in the usual AQI colour; the level word beside it says the same thing.
            dot = (
                f'<span class="aqi-dot aqi-{aqi_level(frame)}" aria-hidden="true"></span>'
                if card == "air" and has_air
                else ""
            )
            cards.append(
                f'<div class="weather-tile {style}"><div class="weather-label">{icon(symbol)}<h3>{escaped(custom[0]) if custom else ui.ui(label)}</h3>{dot}{source}</div>{metric}<div class="weather-detail"><p>{escaped(detail)}</p></div>{chart}</div>'
            )
        return (
            f'<div class="weather-tiles{" charted" if frame else ""}">'
            + "".join(cards)
            + "</div>"
        )
    if tag == "outlook":
        _, low, high, symbol, *_ = value
        words = outlook_text(value, ui.ui)
        compare = (
            f'<p class="outlook-compare">{words["compare"]}</p>'
            if words["compare"]
            else ""
        )
        alert = (
            f'<p class="outlook-alert">{icon("warning")}<span>{words["alert"]}</span></p>'
            if words["alert"]
            else ""
        )
        degrees = lambda v: f"{v:d}°".replace("-", "−")
        items = "".join(f"<li>{item}</li>" for item in words["bring"])
        return (
            f'<div class="outlook-card"><div class="outlook-top"><span class="outlook-icon">{icon(symbol)}</span><div>'
            f'<p class="outlook-range">{degrees(low)}–{degrees(high)}</p><p class="outlook-sky">{words["sky"]}</p>{compare}</div></div>'
            f'{alert}<div class="outlook-ready"><h4>{ui.ui("Get ready tonight")}</h4><ul>{items}</ul></div></div>'
        )
    if tag == "episodes":
        cards = []
        for (
            _,
            title,
            local,
            episode,
            episode_title,
            episode_local,
            aired,
            cover,
        ) in value[1]:
            # The original name leads; the website-language name follows as a small notation.
            names = f'<h4 class="episode-show" data-content>{escaped(title)}</h4>'
            if local:
                names += (
                    f'<p class="episode-show-local" data-content>{escaped(local)}</p>'
                )
            line = f'<span class="episode-number">{ui.ui("Episode {number}", number=episode)}</span>'
            if episode_title:
                line += f'<span class="episode-name" data-content>{escaped(episode_title)}</span>'
            if episode_local:
                line += f'<span class="episode-name-local" data-content>{escaped(episode_local)}</span>'
            day, _, clock = aired.partition("T")
            when = ui.day_label(day, reference=briefing_date) + (
                " " + clock if clock else ""
            )
            cards.append(
                f'<li class="episode-card">{episode_visual(cover, title, images)}<div class="episode-copy">{names}'
                f'<p class="episode-line">{line}</p><p class="episode-aired">{icon("clock")}<span>{when}</span></p></div></li>'
            )
        return '<ul class="episode-list">' + "".join(cards) + "</ul>"
    if tag == "deals":
        cards = []
        for _, name, discount, price, original, ends, cover in value[1]:
            prices = f'<span class="deal-discount">−{discount}%</span><span class="deal-price">{escaped(price)}</span>'
            if original:
                prices += f'<s class="deal-original">{escaped(original)}</s>'
            when = ""
            if ends:
                day, _, clock = ends.partition("T")
                when = (
                    f'<p class="deal-ends">{icon("clock")}<span>{ui.ui("Sale ends")} '
                    f"{ui.day_label(day, reference=briefing_date)} {clock}</span></p>"
                )
            cards.append(
                f'<li class="deal-card">{deal_visual(cover, name, images)}<div class="deal-copy">'
                f'<h4 class="deal-name" data-content>{escaped(name)}</h4><p class="deal-line">{prices}</p>{when}</div></li>'
            )
        return '<ul class="deal-list">' + "".join(cards) + "</ul>"
    if tag == "letter":
        from goodmorning.records.letters import week_of

        last = briefing_date and value[1] != week_of(
            briefing_date
        )  # A missed week, carried by a later briefing.
        if value[2] is None:
            return (
                '<p class="letter-card is-unavailable">'
                + ui.ui(
                    "Last week’s letter couldn’t be written this time."
                    if last
                    else "This week’s letter couldn’t be written this time."
                )
                + "</p>"
            )
        return (
            '<div class="letter-card"><p>'
            + ui.ui(
                "Last week’s letter is in your book."
                if last
                else "This week’s letter is in your book."
            )
            + "</p>"
            + letter_counts(value[2])
            + f'<a class="letter-open" href="/letters/{value[1]}">'
            + ui.ui("Open letter")
            + "</a></div>"
        )
    if tag == "celebration":
        from goodmorning.records.celebrations import words

        rows = "".join(
            f"<li><h4>{headline}</h4>" + (f"<p>{line}</p>" if line else "") + "</li>"
            for headline, line in (
                words(item, ui.ui, ui.current()) for item in value[1]
            )
        )
        signer = (
            f'<p class="celebration-signer" data-content>— {escaped(value[3])}</p>'
            if value[3]
            else ""
        )
        return (
            f'<div class="celebration-card"><ul class="celebration-list">{rows}</ul>'
            f'<p class="celebration-wish" data-content>{escaped(value[2])}</p>{signer}</div>'
        )
    if tag == "holdings":
        return holdings_markup(
            value[1],
            briefing_date,
            value[2] if len(value) > 2 else None,
            value[3] if len(value) > 3 else (),
        )
    if tag == "news":
        from .briefing_layout import country_flag

        category = value[1]
        symbol = country_flag(value[3]) if len(value) == 4 else category_icon(category)
        cards = []
        for headline, summary, refs in value[2]:
            picture = next(
                (
                    pic
                    for label, url in refs
                    if (pic := news_visual(url, escaped(label), images))
                ),
                "",
            )
            cards.append(
                f'<li class="news-card{"" if picture else " text-only"}">{picture}<div class="news-copy"><h4>{escaped(headline)}</h4><div class="news-summary"><p>{escaped(summary)}</p></div><div class="news-source">{citations(refs)}</div></div></li>'
            )
        return (
            f'<h3 class="news-category">{symbol}{escaped(category)}</h3><ul class="news-grid">'
            + "".join(cards)
            + "</ul>"
        )
    raise ValueError("Validate blocks before rendering")


def section_title(section, date, language="en"):
    if len(section) == 4:
        return section[3]
    return ui.text(
        TITLES[section[0]], lang=language if language in ui.LANGUAGES else "en"
    ) + (
        " — " + (Date.fromisoformat(date) - timedelta(days=1)).isoformat()
        if section[0] == "news"
        else ""
    )


def news_urls(data):
    return list(
        dict.fromkeys(
            url
            for section in data["sections"]
            for value in section[1]
            if value[0] == "news"
            for row in value[2]
            for _, url in row[2]
            if url.startswith("https://")
        )
    )[:32]


def cover_urls(data):
    """Anime and game covers, which are images themselves rather than pages to preview."""
    cell = {"episodes": 7, "deals": 6}
    return list(
        dict.fromkeys(
            row[cell[value[0]]]
            for section in data["sections"]
            for value in section[1]
            if value[0] in cell
            for row in value[1]
            if row[cell[value[0]]]
        )
    )[:32]


def image_urls(data):
    """Every image a rendered edition may show: publisher previews and anime and game covers."""
    return news_urls(data) + cover_urls(data)
