"""The Glance briefing page (#372): weather numbers first, a schedule timeline and news that fold, each section one card.

Saved editions are rendered as they are: every fact comes from the document, nothing is recomputed from live data."""

import re
from datetime import date as Date
from datetime import timedelta

from goodmorning.weather import outlook_text
from goodmorning.web import language as ui

from . import briefing_document as native
from .briefing_layout import category_icon, country_flag, icon, news_visual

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


def section_icon(layout, kind):
    name = (
        "evening"
        if layout == "weather" and kind == "gn"
        else SECTION_ICONS.get(layout, "idea")
    )
    return f'<span class="sec-icon icon-{name}" aria-hidden="true"></span>'


def calm(section, kind):
    """A section of only paragraphs: the day is empty or the source couldn't be read. The secretary's words, no alarm."""
    words = "".join(native.render_block(block, {}) for block in section[1])
    return f'<div class="calm">{section_icon(section[0], kind)}<div>{words}</div></div>'


# Weather


def ahead(frame):
    """The hours from now on; a frame read after its last hour still shows that hour rather than nothing."""
    return range(min(frame["past"], native.FRAME_HOURS - 1), native.FRAME_HOURS)


def clock(frame, index):
    return native.frame_clock(frame, index)


def rain_stat(frame):
    """Rain's big value and when: "Dry" and the peak chance, or the peak and the hours it is likely (50%+)."""
    hours = ahead(frame)
    chances = [frame["hours"][i][1] for i in hours]
    peak, wet = max(chances), [p >= native.WET_HOUR_PROB for p in chances]
    if not any(wet):
        return ui.ui("Dry"), ui.ui("Up to {peak}%", peak=peak)
    first = wet.index(True)
    stop = wet.index(False, first) if False in wet[first:] else None
    start, end = hours[first], stop is not None and hours[stop]
    if first == 0:
        when = (
            ui.ui("All day")
            if stop is None
            else ui.ui("Until {time}", time=clock(frame, end))
        )
    else:
        when = (
            ui.ui("From {time}", time=clock(frame, start))
            if stop is None
            else f"{clock(frame, start)}–{clock(frame, end)}"
        )
    return f"{peak}%", when


def air_stat(frame):
    values = [
        frame["hours"][i][2] for i in ahead(frame) if frame["hours"][i][2] is not None
    ]
    if not values:
        return stat("aqi", "leaf", "AQI", "–", ui.ui("Unavailable"), frame, "air")
    span = (
        f"{min(values)}–{max(values)}" if min(values) != max(values) else str(values[0])
    )
    level = native.aqi_level(frame)
    word = native.AQI_LEVELS[level][1]
    # A long level ("Unhealthy for sensitive groups") wraps in a smaller size rather than leaving its tile.
    return stat(
        f"aqi level-{min(level, 2)}{' long' if len(word) > 9 else ''}",
        "leaf",
        f'AQI<i class="aqi-dot aqi-{level}" aria-hidden="true"></i>',
        ui.ui(word),
        span,
        frame,
        "air",
    )


def tone(high):
    """Warm, or cool when the day stays below COOL_C: the temperature tile's and the chart's colour."""
    return "cool" if high < native.COOL_C else "warm"


def temp_stat(label, big, small, high, frame):
    return stat(f"temp {tone(high)}", "thermometer", label, big, small, frame)


def rain_tile(frame):
    """A sun on a dry day, a cloud with rain (or snow) when it is likely."""
    wet = any(frame["hours"][i][1] >= native.WET_HOUR_PROB for i in ahead(frame))
    symbol = "snow" if wet and frame["snow"] else "rain" if wet else "sun"
    label = ui.ui("Snow" if frame["snow"] else "Precipitation")
    return stat("rain", symbol, label, *rain_stat(frame), frame, stale=False)


def stat(kind, symbol, label, big, small, frame=None, key="forecast", stale=True):
    """stale=False leaves the "couldn't refresh" note to the tile beside it that shares the source."""
    link, note = source(frame, key) if frame else ("", "")
    stale = note if stale else ""
    small = f'<span class="wx-status">{small}</span>' if small else ""
    return (
        f'<div class="wx-stat {kind}"><span class="wx-label">{icon(symbol)}{label}{link}</span>'
        f'<b class="wx-big">{big}</b>{small}{stale}</div>'
    )


SPAN = 6  # degrees: the least the temperature band covers
RAIN_SHOWN = 10  # percent: hours below this are dry and draw no bar


def smooth(points):
    """A monotone cubic path through the points (Fritsch–Carlson), so the curve never overshoots an hour's value.

    Returns one "C" segment per interval, so a part of the line can be drawn on its own."""
    n = len(points)
    slopes = [
        (points[i + 1][1] - points[i][1]) / (points[i + 1][0] - points[i][0])
        for i in range(n - 1)
    ]
    tangents = (
        [slopes[0]]
        + [0 if a * b <= 0 else (a + b) / 2 for a, b in zip(slopes, slopes[1:])]
        + [slopes[-1]]
    )
    for i, slope in enumerate(slopes):
        if slope == 0:
            tangents[i] = tangents[i + 1] = 0
            continue
        a, b = tangents[i] / slope, tangents[i + 1] / slope
        if a * a + b * b > 9:
            k = 3 / (a * a + b * b) ** 0.5
            tangents[i], tangents[i + 1] = k * a * slope, k * b * slope
    segments = []
    for i in range(n - 1):
        (x0, y0), (x1, y1), d = (
            points[i],
            points[i + 1],
            (points[i + 1][0] - points[i][0]) / 3,
        )
        segments.append(
            f"C{x0 + d:g} {y0 + tangents[i] * d:.1f} {x1 - d:g} {y1 - tangents[i + 1] * d:.1f} {x1:g} {y1:.1f}"
        )
    return segments


DUSK = 0.75  # hours: night shading fades in and out over this much either side of sunset and sunrise


def twilight(nights, count, name):
    """Night as one shaded band that fades at sunset and sunrise instead of ending in a hard edge mid-chart."""
    if not nights:
        return ""
    stops = []
    for a, b in nights:
        stops += [(a - DUSK, 0), (a + DUSK, 1)] if a > 0 else [(0, 1)]
        stops += [(b - DUSK, 1), (b + DUSK, 0)] if b < count else [(count, 1)]
    stops = [(0, 0)] * (stops[0][0] > 0) + stops + [(count, 0)] * (stops[-1][0] < count)
    gradient = "".join(
        f'<stop class="wx-night-stop" offset="{min(max(at / count, 0), 1):.3f}" stop-opacity="{dark}"/>'
        for at, dark in stops
    )
    return (
        f'<linearGradient id="{name}">{gradient}</linearGradient>'
        f'<rect class="wx-night" fill="url(#{name})" x="0" y="0" width="{count * 10}" height="100"/>'
    )


def combined_chart(frame, tone="warm"):
    """The temperature curve over rain-chance bars, labelled only at the high, the low, now and the rain peak.

    Dry hours draw nothing; with no likely rain at all the temperature takes the whole plot. Temperatures are
    scaled over at least SPAN degrees, so a small swing reads as a gentle curve rather than a flat line.

    The page CSP forbids inline styles, so shapes are SVG geometry stretched to the card and labels sit in
    equal-width rows aligned with the hours, as in native.weather_chart."""
    hours, past, count = frame["hours"], frame["past"], native.FRAME_HOURS
    temps, rain, future = (
        [round(row[0]) for row in hours],
        [row[1] for row in hours],
        ahead(frame),
    )
    high, low = max(temps[i] for i in future), min(temps[i] for i in future)
    marks = {
        next(i for i in future if temps[i] == high): "hi",
        next(i for i in future if temps[i] == low): "lo",
    }
    if 0 < past < count and past not in marks:
        marks[past] = "now"
    showers = any(p >= RAIN_SHOWN for p in rain)
    # The temperature band leaves room for the dots at its edges and, with rain, the bars' band below.
    band_top, band_bottom = 8, 62 if showers else 92
    span = max(max(temps) - min(temps), SPAN)
    top = (max(temps) + min(temps) + span) / 2
    points = [
        ((i + 0.5) * 10, band_top + (top - v) / span * (band_bottom - band_top))
        for i, v in enumerate(temps)
    ]
    segments = smooth(points)
    curve = lambda start, end: (
        f"M{points[start][0]:g} {points[start][1]:.1f}" + "".join(segments[start:end])
    )
    row = lambda cells, kind, steps=(), mark="step": (
        f'<div class="wx-row {kind}" aria-hidden="true">'
        + "".join(
            f'<span class="{mark}">{c}</span>' if i in steps else f"<span>{c}</span>"
            for i, c in enumerate(cells)
        )
        + "</div>"
    )
    # Labels in neighbouring hours would touch on a phone's narrow chart: the second steps up a line.
    steps, last = set(), {False: -2, True: -2}
    for at in sorted(marks):
        up = at - last[False] < 2
        if up:
            steps.add(at)
        last[up] = at
    peak = max(future, key=lambda i: (rain[i], -i))
    fill = "wx-fill-" + re.sub(r"\D", "", frame["start"])
    night = twilight(frame["night"], count, fill + "-night")
    bars = "".join(
        f'<rect class="wx-bar{" wet" if p >= native.WET_HOUR_PROB else ""}{" past" if i < past else ""}" '
        f'x="{i * 10 + 2:g}" y="{100 - p * 0.3:g}" width="6" height="{p * 0.3:g}" rx="1"/>'
        for i, p in enumerate(rain)
        if p >= RAIN_SHOWN
    )
    dots = "".join(
        f'<path class="wx-mark {kind}" d="M{points[i][0]:g} {points[i][1]:.1f}h0"/>'
        for i, kind in marks.items()
    )
    sun = {
        min(int(at), count - 1): (kind, native.frame_clock(frame, at))
        for kind, at in frame["sun"]
    }
    axis = [
        icon("sun" if sun[i][0] == "sunrise" else "moon") + sun[i][1]
        if i in sun
        else ""
        if i % 3 or any(abs(i - s) <= 1 for s in sun)
        else f"{(int(frame['start'][11:13]) + i) % 24:02d}"
        for i in range(count)
    ]
    # Every third hour is labelled; one two hours from sunrise or sunset would touch its time on a phone, so it
    # shows only on wider charts.
    near = {
        i
        for i in range(count)
        if axis[i] and i not in sun and any(abs(i - s) <= 2 for s in sun)
    }
    now = min(past, count - 1)
    past_line = f'<path class="wx-line past" d="{curve(0, now)}"/>' if past else ""
    area = (
        f'<linearGradient id="{fill}" x1="0" y1="0" x2="0" y2="1"><stop class="wx-fill-top" offset="0"/>'
        f'<stop class="wx-fill-end" offset="1"/></linearGradient>'
        f'<path class="wx-area" fill="url(#{fill})" d="{curve(now, count - 1)}L{points[-1][0]:g} {band_bottom}L{points[now][0]:g} {band_bottom}Z"/>'
    )
    plot = (
        f'<svg class="wx-plot{" showers" if showers else ""}" viewBox="0 0 {count * 10} 100" preserveAspectRatio="none" aria-hidden="true">'
        f'{night}{area}{bars}{past_line}<path class="wx-line" d="{curve(now, count - 1)}"/>{dots}</svg>'
    )
    return (
        f'<figure class="wx-chart combined {tone}">'
        + row(
            [f"{temps[i]}°" if i in marks else "" for i in range(count)],
            "wx-values" + (" staggered" if steps else ""),
            steps,
        )
        + plot
        + row(
            [
                f"{rain[i]}%" if i == peak and rain[i] >= 10 else ""
                for i in range(count)
            ],
            "wx-rainrow",
        )
        + row(axis, "wx-axis", near, "near")
        + "</figure>"
    )


def source(frame, key):
    """A small link to where a tile's figures come from, named with the time they were current; a stale copy also
    says so beside the figures, since that must not hide behind an icon."""
    stamp, url = (frame.get("as_of") or {}).get(key), frame["links"][key]
    if key == "air" and not stamp and frame["hours"][0][2] is None:
        return "", ""
    name = (
        "Open-Meteo"
        if key == "forecast"
        else "CAMS"
        if "open-meteo.com" in url
        else "WAQI"
    )
    words = native.escaped(
        ui.text("Source: {name}", name=name) + (f" · {stamp[0]}" if stamp else "")
    )
    link = (
        f'<a class="wx-source" href="{native.escaped(url)}" target="_blank" rel="noopener noreferrer" '
        f'aria-label="{words}" title="{words}">{icon("external")}</a>'
    )
    stale = (
        f'<span class="stale">{ui.ui("Couldn't refresh · as of {time}", time=stamp[0])}</span>'
        if stamp and stamp[1]
        else ""
    )
    return link, stale


def alert(words):
    return (
        f'<p class="wx-alert">{icon("warning")}<span>{words}</span></p>'
        if words
        else ""
    )


def last_sentence(text):
    sentences = [
        s.strip() for s in re.findall(r"[^.。!！]+[.。!！]?", text or "") if s.strip()
    ]
    return sentences[-1] if sentences else ""


def weather(value):
    """The morning card: temperature, rain and air quality as three numbers, the chart, one line on what to wear."""
    if len(value) < 3:
        return native.render_block(
            value, {}
        )  # Older editions without an hourly frame keep their tiles.
    cards, frame = {row[0]: row for row in value[1]}, value[2]
    high = max(round(t) for t, _, _ in native.hours_ahead(frame))
    stats = temp_stat(
        ui.ui("Temperature"), *native.weather_summary("temperature", frame), high, frame
    )
    stats += rain_tile(frame)
    stats += air_stat(frame)
    wear = last_sentence(cards.get("temperature", [None, None, ""])[2])
    return (
        alert(native.escaped(cards["warning"][2]) if "warning" in cards else "")
        + f'<div class="wx-stats">{stats}</div>'
        + combined_chart(frame, tone(high))
        + (f'<p class="wx-wear">{native.escaped(wear)}</p>' if wear else "")
    )


def outlook(value):
    """The evening card for tomorrow: the range and rain as numbers over tomorrow's chart, then what to get ready."""
    low, high = value[1], value[2]
    words = outlook_text(value, ui.ui)
    degrees = lambda v: f"{v:d}°".replace("-", "−")
    ready = (
        f'<p class="wx-wear"><b>{ui.ui("Get ready tonight")}</b> '
        + " · ".join(words["bring"])
        + "</p>"
    )
    if len(value) < 9:
        # Saved before tomorrow's hours were kept, or the forecast had none: the range and the words stand in.
        compare = f"<span>{words['compare']}</span>" if words["compare"] else ""
        head = f'<p class="tomorrow-head"><b>{degrees(low)}–{degrees(high)}</b><span>{words["sky"]}</span>{compare}</p>'
        missing = f'<p class="wx-missing">{ui.ui("Hourly forecast for tomorrow isn’t available, so this shows the day’s range only.")}</p>'
        return alert(words["alert"]) + head + missing + ready
    frame = value[8]
    stats = temp_stat(
        ui.ui("Temperature"),
        f"{degrees(low)}–{degrees(high)}",
        words["compare"] or "",
        high,
        frame,
    )
    stats += rain_tile(frame)
    if any(hour[2] is not None for hour in frame["hours"]):
        stats += air_stat(frame)
    return (
        alert(words["alert"])
        + f'<div class="wx-stats">{stats}</div>'
        + combined_chart(frame, tone(high))
        + ready
    )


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


# Schedule

TIMED = re.compile(r"^(\d{1,2}:\d{2})(?:\s*[–-]\s*(\d{1,2}:\d{2}))?$")


def timeline(rows, briefing_date, kind, rain=None):
    """Events as one timeline: untimed ones first in their day, overlaps marked against the latest end so far.

    The morning's rain card sits where rain becomes likely; briefing.js marks the next event."""
    days = {}
    for _, _, day, time, title, place, prep in rows:
        match = TIMED.match(time or "")
        start, end = (
            (match[1].zfill(5), match[2].zfill(5) if match[2] else "")
            if match
            else (time, "")
        )
        days.setdefault(day, []).append(
            {
                "timed": bool(match),
                "start": start,
                "end": end,
                "title": title,
                "place": place,
                "prep": prep,
            }
        )
    # The day the edition is about needs no heading: today in the morning, tomorrow in the evening.
    main = (
        briefing_date
        if kind == "gm" or not briefing_date
        else (Date.fromisoformat(briefing_date) + timedelta(days=1)).isoformat()
    )
    out = []
    for day in sorted(days, key=lambda d: d or ""):
        events = [e for e in days[day] if not e["timed"]] + sorted(
            (e for e in days[day] if e["timed"]), key=lambda e: e["start"]
        )
        latest = None
        for event in (e for e in events if e["timed"]):
            if latest and event["start"] < (latest["end"] or latest["start"]):
                event["clash"] = latest
                latest.setdefault("clash", event)
            if not latest or (event["end"] or event["start"]) > (
                latest["end"] or latest["start"]
            ):
                latest = event
        if len(days) > 1 or day != main:
            label = (
                (ui.ui("Coming up") + " — " if native.later(day, briefing_date) else "")
                + ui.agenda_day(day, briefing_date)
                if day
                else ui.ui("To be scheduled")
            )
            out.append(f'<li class="day-head">{label}</li>')
        rained = not rain or day != rain[0]
        for event in events:
            if not rained and event["timed"] and event["start"] >= rain[1]:
                out.append(rain_card(rain[1]))
                rained = True
            out.append(event_row(day, event))
        if not rained:
            out.append(rain_card(rain[1]))
    return '<ol class="timeline">' + "".join(out) + "</ol>"


def event_row(day, event):
    other = event.get("clash")
    badge = (
        f'<span class="badge warn">{icon("warning")}{ui.ui("Overlaps {title}", title=native.escaped(other["title"]))}</span>'
        if other
        else ""
    )
    when = (
        f"<b>{event['start']}</b><span>{event['end']}</span>"
        if event["timed"]
        else f'<b class="word">{native.escaped(event["start"])}</b>'
    )
    start = f' data-start="{day}T{event["start"]}"' if event["timed"] and day else ""
    place = (
        f'<span class="place">{icon("pin")}{native.escaped(event["place"])}</span>'
        if event["place"]
        else ""
    )
    notes = (
        f'<span class="ev-notes">{native.escaped(event["prep"])}</span>'
        if event["prep"]
        else ""
    )
    classes = ("" if event["timed"] else " untimed") + (" clash" if other else "")
    return (
        f'<li class="ev{classes}"{start}><time>{when}</time><i class="node"></i>'
        f'<div class="what"><b class="ev-title">{native.escaped(event["title"])}</b>'
        f'<span class="ev-badges"><span class="badge next" hidden>{ui.ui("Up next")}</span>{badge}</span>{place}{notes}</div></li>'
    )


def rain_card(at):
    return f'<li class="rain-card"><time><b>{at}</b></time><span>{icon("umbrella")}{ui.ui("Rain likely")}</span></li>'


# News


def story(headline, summary, refs, category, flag, images, extra=""):
    picture = news_visual(refs[0][1], native.escaped(refs[0][0]), images)
    more = (
        f'<details class="s-sum"><summary>{ui.ui("Summary")}</summary><p>{native.escaped(summary)}</p></details>'
        if summary
        else ""
    )
    return (
        f'<div class="story{" has-pic" if picture else ""}"{extra}>{picture}<div class="copy"><span class="cat">{flag}{native.escaped(category)}</span>'
        f'<h3 class="s-head">{native.escaped(headline)}</h3>{more}<p class="srcs">{native.citations(refs)}</p></div></div>'
    )


KEEP_STORIES = (
    3  # the fewest stories the preview shows when briefing.js balances the columns
)


# A hollow chevron; it points up while the stories are open.
CHEVRON = (
    '<svg class="chevron" viewBox="0 0 16 16" fill="none" stroke="currentColor" stroke-width="1.6" stroke-linecap="round" '
    'stroke-linejoin="round" aria-hidden="true" focusable="false"><path d="m4 6 4 4 4-4"/></svg>'
)


def news(blocks, images):
    """One story from each category first, round robin; every story, grouped, behind Show all. Works without JavaScript.

    The preview holds every story in that order, those after the first few hidden; on wide screens briefing.js shows
    more or fewer of the ones marked data-fit so the two columns end together."""
    groups = [
        (
            block[1],
            country_flag(block[3]) if len(block) == 4 else category_icon(block[1]),
            block[2],
        )
        for block in blocks
        if block[0] == "news"
    ]
    words = "".join(
        native.render_block(block, images) for block in blocks if block[0] != "news"
    )
    total = sum(len(stories) for _, _, stories in groups)
    order = [
        (n, stories[turn])
        for turn in range(max((len(s) for _, _, s in groups), default=0))
        for n, (_, _, stories) in enumerate(groups)
        if turn < len(stories)
    ]
    shown = max(len(groups), min(4, total))
    preview = "".join(
        story(
            *s,
            groups[n][0],
            groups[n][1],
            images,
            # Only a story Show all can bring back may be hidden.
            (" data-fit" if KEEP_STORIES <= index and shown < total else "")
            + (" hidden" if index >= shown else ""),
        )
        for index, (n, s) in enumerate(order)
    )
    if total <= shown:
        return (
            words
            + f'<div class="news"><div class="news-preview stories">{preview}</div></div>'
        )
    library = "".join(
        f'<div class="news-group" data-group="{n}"><h3 class="news-cat">{flag}{native.escaped(category)}<i>{len(stories)}</i></h3>'
        '<div class="stories">'
        + "".join(story(*s, category, flag, images) for s in stories)
        + "</div></div>"
        for n, (category, flag, stories) in enumerate(groups)
    )
    hide = ui.ui("Hide {count} stories", count=total)
    filters = (
        ""
        if len(groups) < 2
        else (
            '<div class="filters" role="group" hidden>'
            f'<button type="button" aria-pressed="true" data-group="">{ui.ui("All")}<i>{total}</i></button>'
            + "".join(
                f'<button type="button" aria-pressed="false" data-group="{n}">{flag}{native.escaped(category)}<i>{len(stories)}</i></button>'
                for n, (category, flag, stories) in enumerate(groups)
            )
            + "</div>"
        )
    )
    return (
        words
        + f'<div class="news" data-news>{filters}<div class="news-preview stories">{preview}</div>'
        f'<details class="news-all"><summary aria-expanded="false"><span class="when-closed">{ui.ui("Show all {count} stories", count=total)}</span>'
        f'<span class="when-open">{hide}</span>{CHEVRON}</summary>{library}'
        # The list can push the summary far up; a second control collapses it from where the reader is.
        f'<button type="button" class="news-hide" hidden>{hide}{CHEVRON}</button></details></div>'
    )
