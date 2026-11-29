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
        return stat("aqi", "AQI", "–", ui.ui("Unavailable"))
    span = (
        f"{min(values)}–{max(values)}" if min(values) != max(values) else str(values[0])
    )
    word = native.AQI_LEVELS[native.aqi_level(frame)][1]
    # A long level ("Unhealthy for sensitive groups") wraps in a smaller size rather than leaving its tile.
    return stat("aqi long" if len(word) > 9 else "aqi", "AQI", ui.ui(word), span)


def stat(kind, label, big, small):
    small = f'<span class="wx-status">{small}</span>' if small else ""
    return f'<div class="wx-stat {kind}"><span class="wx-label">{label}</span><b class="wx-big">{big}</b>{small}</div>'


def combined_chart(frame):
    """The temperature line over rain-chance bars, labelled only at the high, the low, now and the rain peak.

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
    top, span = max(temps), max(max(temps) - min(temps), 4)
    points = [((i + 0.5) * 10, 14 + (top - v) / span * 56) for i, v in enumerate(temps)]
    line = lambda part: " ".join(f"{x:g},{y:.1f}" for x, y in part)
    row = lambda cells, kind, steps=(): (
        f'<div class="wx-row {kind}" aria-hidden="true">'
        + "".join(
            f'<span class="step">{c}</span>' if i in steps else f"<span>{c}</span>"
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
    night = "".join(
        f'<rect class="wx-night" x="{a * 10:g}" y="0" width="{(b - a) * 10:g}" height="100"/>'
        for a, b in frame["night"]
    )
    bars = "".join(
        f'<rect class="wx-bar{" wet" if p >= native.WET_HOUR_PROB else ""}{" past" if i < past else ""}" '
        f'x="{i * 10 + 1.5:g}" y="{100 - max(p, 2) * 0.6:g}" width="7" height="{max(p, 2) * 0.6:g}"/>'
        for i, p in enumerate(rain)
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
        if i % 3 or any(abs(i - s) <= 2 for s in sun)
        else f"{(int(frame['start'][11:13]) + i) % 24:02d}"
        for i in range(count)
    ]
    past_line = (
        f'<polyline class="wx-line past" points="{line(points[: past + 1])}"/>'
        if past
        else ""
    )
    plot = (
        f'<svg class="wx-plot" viewBox="0 0 {count * 10} 100" preserveAspectRatio="none" aria-hidden="true">{night}{bars}'
        f'{past_line}<polyline class="wx-line" points="{line(points[min(past, count - 1) :])}"/>{dots}</svg>'
    )
    return (
        '<figure class="wx-chart combined">'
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
        + row(axis, "wx-axis")
        + "</figure>"
    )


def sources(frame):
    """Each source with the time its figures were current; a stale copy says it couldn't refresh."""
    stamps, parts = frame.get("as_of") or {}, []
    for key in ("forecast", "air"):
        stamp, url = stamps.get(key), frame["links"][key]
        if key == "air" and not stamp and frame["hours"][0][2] is None:
            continue
        name = (
            "Open-Meteo"
            if key == "forecast"
            else "CAMS"
            if "open-meteo.com" in url
            else "WAQI"
        )
        when = (
            ""
            if not stamp
            else f' <span class="stale">{ui.ui("Couldn't refresh · as of {time}", time=stamp[0])}</span>'
            if stamp[1]
            else f" <span>{stamp[0]}</span>"
        )
        parts.append(
            f'<span><a href="{native.escaped(url)}" target="_blank" rel="noopener noreferrer">{name}</a>{when}</span>'
        )
    return '<p class="wx-meta">' + " · ".join(parts) + "</p>"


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
    stats = stat(
        "temp", ui.ui("Temperature"), *native.weather_summary("temperature", frame)
    )
    stats += stat("rain", ui.ui("Snow" if frame["snow"] else "Rain"), *rain_stat(frame))
    stats += air_stat(frame)
    wear = last_sentence(cards.get("temperature", [None, None, ""])[2])
    return (
        alert(native.escaped(cards["warning"][2]) if "warning" in cards else "")
        + f'<div class="wx-stats">{stats}</div>'
        + combined_chart(frame)
        + (f'<p class="wx-wear">{native.escaped(wear)}</p>' if wear else "")
        + sources(frame)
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
    stats = stat(
        "temp",
        ui.ui("Temperature"),
        f"{degrees(low)}–{degrees(high)}",
        words["compare"] or "",
    )
    stats += stat("rain", ui.ui("Snow" if frame["snow"] else "Rain"), *rain_stat(frame))
    if any(hour[2] is not None for hour in frame["hours"]):
        stats += air_stat(frame)
    return (
        alert(words["alert"])
        + f'<div class="wx-stats">{stats}</div>'
        + combined_chart(frame)
        + ready
        + sources(frame)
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


def story(headline, summary, refs, category, flag, images):
    picture = news_visual(refs[0][1], native.escaped(refs[0][0]), images)
    more = (
        f'<details class="s-sum"><summary>{ui.ui("Summary")}</summary><p>{native.escaped(summary)}</p></details>'
        if summary
        else ""
    )
    return (
        f'<div class="story{" has-pic" if picture else ""}">{picture}<div class="copy"><span class="cat">{flag}{native.escaped(category)}</span>'
        f'<h3 class="s-head">{native.escaped(headline)}</h3>{more}<p class="srcs">{native.citations(refs)}</p></div></div>'
    )


def news(blocks, images):
    """One story from each category first, round robin; every story, grouped, behind Show all. Works without JavaScript."""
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
        story(*s, groups[n][0], groups[n][1], images) for n, s in order[:shown]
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
        f'<details class="news-all"><summary>{ui.ui("Show all {count} stories", count=total)}</summary>{library}</details></div>'
    )
