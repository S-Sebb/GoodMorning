"""Render validated browser-native editions and cache authorized publisher images."""

import argparse
import hashlib
import html
import json
import re
import sqlite3
from datetime import date as Date
from pathlib import Path

from goodmorning.news.news_cache import feed_images
from goodmorning.paths import WEB_ASSETS
from goodmorning.runtime_files import cache_path
from goodmorning.web import language as ui
from goodmorning.web.briefing_resources import ICON_TYPES, favicon_links

from . import briefing_document as native
from . import briefing_glance as glance
from .briefing_images import cache_previews, cached_previews

ASSETS = WEB_ASSETS
KINDS = {"gm": "Morning", "gn": "Evening"}


def visible_text(source):
    """Hide bookkeeping tokens without changing saved data or link targets."""
    return re.sub(
        r"(?<![\w/])(?:ib_[0-9a-f]{16,64}|ses_[A-Za-z0-9]+|(?:task|todo)_[0-9a-f]{16,64})(?!\w)",
        "",
        source,
    )


def display_heading(title, translate=False):
    """Section heading with a subtle date badge instead of a raw ISO suffix."""
    base, iso = native.split_dated_title(title.strip())
    if not iso:
        return ui.ui(title.strip()) if translate else native.escaped(title.strip())
    human = native.humanize_iso_date(iso)
    badge = (
        f' <span class="section-date" data-date="{html.escape(iso, quote=True)}">'
        f'<span aria-hidden="true">· {html.escape(human)}</span>'
        f'<span class="visually-hidden"> ({html.escape(iso)})</span></span>'
    )
    if translate:
        return ui.ui(base) + badge
    return html.escape(base) + badge


# Deterministic Equal-Height Bento Bands (#455): Weather leads full-width, one-line notes sit as calm strips,
# the day's tasks pair flush beside schedule/reminders (or Today + Tomorrow beside Tasks in the evening),
# Stocks and News each take their own full-width band, and extra sections pair in stretched two-column rows.
# Phones stack every card in RANK order, so what is happening today comes before what to do about it.
TOP_BANDS = ("celebration", "weather")
DAY_TASKS = ("tasks", "must-do", "nice-to-do", "still-open")
DAY_PLANS = ("schedule", "tomorrow", "attention", "reminders", "notes")
NIGHT_LEFT = ("today", "schedule", "tomorrow")
NIGHT_RIGHT = (
    "tasks",
    "must-do",
    "nice-to-do",
    "still-open",
    "attention",
    "reminders",
    "notes",
)
RANK = {
    "celebration": 0,
    "weather": 1,
    "schedule": 2,
    "tomorrow": 2,
    "attention": 3,
    "reminders": 3,
    "today": 4,
    "tasks": 4,
    "must-do": 4,
    "nice-to-do": 4,
    "still-open": 4,
    "news": 5,
    "stocks": 6,
}


def section_markup(
    number, heading, content, layout, pending=False, kind="gm", count=""
):
    busy = ' data-pending="true" aria-busy="true"' if pending else ""
    badge = f'<small class="section-count">{count}</small>' if count else ""
    return (
        f'<section id="section-{number}" class="briefing-section {layout} rank-{RANK.get(layout, 6)}"{busy}><header><h2>{glance.section_icon(layout, kind)}'
        f'<span class="section-name">{heading}</span></h2>{badge}</header><div class="section-body">{content}</div></section>'
    )


def rows(section, tag):
    return [row for block in section[1] if block[0] == tag for row in block[1]]


def open_count(section, date):
    """Tasks still to do by the edition's day, as the Schedule counts them; heads-up rows are not tasks to do."""
    count = sum(
        1
        for row in rows(section, "actions")
        if row[4] in ("open", "partial")
        and row[3]
        and row[3] <= date
        and not any(
            row[6].startswith(ui.text(note, lang=lang))
            for note in native.HEADS_UP
            for lang in ("en", "zh-CN")
        )
    )
    return ui.ui("{count} open", count=count) if section[0] == "tasks" and count else ""


def section_body(section, document, images, date, kind):
    """One section's content, block by block; split event blocks render as one timeline."""
    blocks = section[1]
    if blocks and all(block[0] == "p" for block in blocks):
        return glance.calm(section, kind)
    if section[0] == "news":
        return glance.news(blocks, images)
    parts, timeline = [], False
    for block in blocks:
        if block[0] == "weather":
            parts.append(glance.weather(block))
        elif block[0] == "outlook":
            parts.append(glance.outlook(block))
        elif block[0] == "events":
            if not timeline:
                parts.append(
                    glance.timeline(
                        rows(section, "events"),
                        date,
                        kind,
                        glance.rain_from(document) if kind == "gm" else None,
                    )
                )
            timeline = True
        else:
            part = native.render_block(block, images, date)
            if section[0] == "today" and part.count('<div class="action-group">') == 1:
                # A single day group would only repeat the section's own "Today" title.
                part = re.sub(r'<h3 class="agenda-day">.*?</h3>', "", part, count=1)
            parts.append(part)
    return "".join(parts)


def one_line(section):
    """A line or two of content: a section of one short paragraph (an empty schedule) or a single short reminder."""
    blocks = section[1]
    if blocks and all(block[0] == "p" for block in blocks):
        words = " ".join(block[1] for block in blocks)
    elif len(blocks) == 1 and blocks[0][0] == "decisions" and len(blocks[0][1]) == 1:
        words = " ".join(blocks[0][1][0][2:])
    else:
        return False
    return len(words) <= 140


def estimated_height(content):
    """Approximate desktop column height in pixels for pairing balance in grid()."""
    if not content:
        return 120
    # Collapsed task project groups contribute only their summary row; open ones contribute their tasks too.
    collapsed = re.findall(
        r'<details class="task-project">(.*?)</details>', content, re.DOTALL
    )
    visible = re.sub(
        r'<details class="task-project">.*?</details>', "", content, flags=re.DOTALL
    )
    height = 110
    height += (
        len(re.findall(r'<li class="ev(?:"| )', visible))
        + visible.count('class="rain-card"')
    ) * 95
    height += visible.count('class="day-head"') * 34
    height += (
        visible.count('class="decision-card"') * 90
        + visible.count('class="decision-ask"') * 36
    )
    height += visible.count('class="task-card') * 68
    height += (
        visible.count('class="task-project" open')
        + visible.count('<div class="task-project">')
        + len(collapsed)
    ) * 48
    height += visible.count('class="episode-card"') * 124
    height += visible.count('class="deal-card"') * 112
    height += visible.count('class="holding-row"') * 72
    height += len(re.findall(r'class="story(?:"| )', visible)) * 120
    if height == 110:
        height += max(1, visible.count("<p") + visible.count("<li")) * 42
    return height


def _emit_column_group(parts, group):
    """Emit one day-section group as a full-width band (1 card) or a balanced two-column row (2+ cards)."""
    if len(group) == 1:
        parts.append(f'<div class="glance-band">{group[0]}</div>')
    elif len(group) > 1:
        mid = (len(group) + 1) // 2
        parts.append(
            '<div class="glance-row is-even">'
            f'<div class="glance-col">{"".join(group[:mid])}</div>'
            f'<div class="glance-col">{"".join(group[mid:])}</div>'
            "</div>"
        )


def grid(cards, kind="gm"):
    """Arrange (layout, markup, size, place) cards into deterministic equal-height Bento Bands (#455).

    Band 1: Weather (and celebrations) full-width, followed by any one-line calm strips.
    Band 2: Paired two-column Day Row stretched flush (Morning: Tasks | Schedule + Reminders; Evening: Today +
    Tomorrow | Tasks), splitting into stacked bands when one side is vastly taller and the shorter side has no
    collapsed project groups to expand into the slack.
    Band 3/4: Stocks and News each occupy their own full-width band.
    Extra sections (Anime, Game sales, custom) pair in stretched two-column rows only when sizes are comparable."""
    top_bands, strips, strip_decisions = [], [], []
    day_left, day_right = [], []
    stocks_bands, news_bands, extras = [], [], []
    for index, (layout, markup, size, place) in enumerate(cards):
        weight = max(1, size)
        if layout in TOP_BANDS or place == "band":
            order = TOP_BANDS.index(layout) if layout in TOP_BANDS else len(TOP_BANDS)
            top_bands.append((order, index, markup))
        elif place == "strip":
            if layout in ("attention", "reminders", "notes"):
                strip_decisions.append((layout, index, weight, markup))
            else:
                strips.append(markup)
        elif layout == "stocks":
            stocks_bands.append(markup)
        elif layout == "news":
            news_bands.append(markup)
        elif kind == "gn" and layout in NIGHT_LEFT:
            day_left.append((NIGHT_LEFT.index(layout), index, weight, markup))
        elif kind == "gn" and layout in NIGHT_RIGHT:
            day_right.append((NIGHT_RIGHT.index(layout), index, weight, markup))
        elif kind != "gn" and (layout in DAY_TASKS or layout == "today"):
            day_left.append((RANK.get(layout, 6), index, weight, markup))
        elif kind != "gn" and layout in DAY_PLANS:
            day_right.append((RANK.get(layout, 6), index, weight, markup))
        else:
            extras.append((weight, markup))

    # A single short reminder stays stacked under Schedule/Tomorrow when that sibling column already exists
    # (better height balance and matches preview_shell); otherwise it renders as a compact strip.
    for layout, index, weight, markup in strip_decisions:
        if kind != "gn" and day_right:
            day_right.append((RANK.get(layout, 6), index, weight, markup))
        elif kind == "gn" and day_right:
            day_right.append((NIGHT_RIGHT.index(layout), index, weight, markup))
        else:
            strips.append(markup)

    parts = []
    for _, _, markup in sorted(top_bands):
        parts.append(f'<div class="glance-band">{markup}</div>')
    if strips:
        parts.append(f'<div class="glance-strips">{"".join(strips)}</div>')

    left_sorted = sorted(day_left)
    right_sorted = sorted(day_right)
    left_cards = [markup for _, _, _, markup in left_sorted]
    right_cards = [markup for _, _, _, markup in right_sorted]
    if left_cards and right_cards:
        left_h = sum(w for _, _, w, _ in left_sorted) + 18 * max(
            0, len(left_sorted) - 1
        )
        right_h = sum(w for _, _, w, _ in right_sorted) + 18 * max(
            0, len(right_sorted) - 1
        )
        left_can_grow = '<details class="task-project">' in "".join(left_cards)
        right_can_grow = '<details class="task-project">' in "".join(right_cards)
        split_day = (
            left_h > right_h * 1.5 and left_h - right_h >= 260 and not right_can_grow
        ) or (right_h > left_h * 1.6 and right_h - left_h >= 300 and not left_can_grow)
        if split_day:
            # Time-anchored sections (Schedule/Reminders in gm, Today/Schedule in gn) sit compactly above Tasks.
            first, second = (
                (left_cards, right_cards) if kind == "gn" else (right_cards, left_cards)
            )
            _emit_column_group(parts, first)
            _emit_column_group(parts, second)
        else:
            row_class = "glance-row is-even" if kind == "gn" else "glance-row"
            parts.append(
                f'<div class="{row_class}">'
                f'<div class="glance-col">{"".join(left_cards)}</div>'
                f'<div class="glance-col">{"".join(right_cards)}</div>'
                "</div>"
            )
    elif left_cards or right_cards:
        _emit_column_group(parts, left_cards or right_cards)

    full_bands = (
        stocks_bands + news_bands if kind == "gn" else news_bands + stocks_bands
    )
    for markup in full_bands:
        parts.append(f'<div class="glance-band">{markup}</div>')

    # Pair adjacent optional secondary sections only when their content sizes are comparable;
    # mismatched pairs each get their own full-width band so neither stretches into an empty void.
    i = 0
    while i < len(extras):
        size_a, markup_a = extras[i]
        if i + 1 < len(extras):
            size_b, markup_b = extras[i + 1]
            if max(size_a, size_b) <= 1.5 * min(size_a, size_b) and (
                min(size_a, size_b) < 100 or abs(size_a - size_b) <= 220
            ):
                parts.append(
                    '<div class="glance-row is-even">'
                    f'<div class="glance-col">{markup_a}</div>'
                    f'<div class="glance-col">{markup_b}</div>'
                    "</div>"
                )
                i += 2
                continue
        parts.append(f'<div class="glance-band">{markup_a}</div>')
        i += 1

    return f'<div class="glance-grid">{"".join(parts)}</div>'


def keep_whole(text):
    """Hyphenated words and clock times never break across lines in the headline."""
    return re.sub(
        r"\d{1,2}:\d{2}|[^\W_]+(?:[-‑][^\W_]+)+",
        lambda match: f'<span class="whole">{match[0]}</span>',
        text,
    )


# Small monochrome scenes for a section being prepared; parts a1–a3 animate only while it is the working section.
LOADER_SCENES = {
    "weather": '<g class="a1"><path d="M46 22h4M42.5 30.5l2.8 2.8M34 34v4M25.5 30.5l-2.8 2.8M22 22h-4M25.5 13.5l-2.8-2.8M34 10V6M42.5 13.5l2.8-2.8"/></g>'
    '<circle class="wash" cx="34" cy="22" r="8"/><path class="a2 wash" d="M46 40h28a8 8 0 0 0 1-16 11 11 0 0 0-21-2 8 8 0 0 0-8 18Z"/>',
    "news": '<rect class="a2 wash" x="28" y="9" width="30" height="34" rx="3"/><rect class="wash" x="34" y="6" width="30" height="36" rx="3"/>'
    '<path d="M39 14h20M39 20h20M39 26h20M39 32h14"/><rect class="a1 mark" x="37" y="11" width="24" height="6" rx="2"/>',
    "schedule": '<rect class="wash" x="22" y="8" width="52" height="34" rx="4"/><path d="M22 16h52M34 5v6M62 5v6"/>'
    '<path class="cells" d="M28 21h8v7h-8ZM39 21h8v7h-8ZM50 21h8v7h-8ZM61 21h8v7h-8ZM28 31h8v7h-8ZM39 31h8v7h-8ZM50 31h8v7h-8ZM61 31h8v7h-8Z"/>'
    '<rect class="a1 mark" x="28" y="21" width="8" height="7" rx="1.5"/>',
    "tasks": '<rect class="wash" x="24" y="8" width="8" height="8" rx="2"/><rect class="wash" x="24" y="20" width="8" height="8" rx="2"/><rect class="wash" x="24" y="32" width="8" height="8" rx="2"/>'
    '<path d="M38 12h34M38 24h28M38 36h22"/><path class="a1 tick" d="M25.5 12l2 2 4-4.5"/><path class="a2 tick" d="M25.5 24l2 2 4-4.5"/><path class="a3 tick" d="M25.5 36l2 2 4-4.5"/>',
    "attention": '<g class="a1"><path class="wash" d="M40 32v-8a8 8 0 0 1 16 0v8l3 4H37Z"/><path d="M48 12v4"/><circle cx="48" cy="39" r="2"/></g>'
    '<path class="a2" d="M62 18a8 8 0 0 1 0 12M34 18a8 8 0 0 0 0 12"/>',
    "today": '<rect class="wash" x="26" y="6" width="40" height="36" rx="3"/><path d="M32 15h28M32 23h28"/>'
    '<path class="a2 ink" d="M32 31h28"/><path class="a1" d="M62 25l-8 8-3 1 1-3 8-8Z"/>',
    "anime": '<path d="M40 4l8 6 8-6"/><rect class="wash" x="28" y="10" width="40" height="28" rx="4"/>'
    '<rect class="a2 mark" x="31" y="13" width="4" height="22" rx="1"/><path class="a1 fill" d="M45 19v10l8-5Z"/>',
    "games": '<g class="a1"><path class="wash" d="M30 14h26l12 10-12 10H30Z"/><circle cx="60" cy="24" r="2"/><path d="M36 21h12M36 27h8"/></g>'
    '<path class="a2" d="M22 8v6M19 11h6"/><path class="a3" d="M76 34v6M73 37h6"/>',
    "stocks": '<path d="M22 40h54M22 8v32"/><path class="a1 ink" d="M24 34l10-6 8 4 10-12 8 4 12-12"/><circle class="a2 fill" cx="72" cy="12" r="2.5"/>',
    "letter": '<rect class="wash" x="28" y="12" width="40" height="28" rx="3"/><path class="a1" d="m29 14 19 13 19-13"/>'
    '<path class="a2 ink" d="M38 34h20"/>',
}
LOADER_LAYOUTS = {
    "tomorrow": "schedule",
    "reminders": "attention",
    "notes": "attention",
    "must-do": "tasks",
    "nice-to-do": "tasks",
    "still-open": "tasks",
}


def loader_scene(layout):
    return LOADER_LAYOUTS.get(layout, layout if layout in LOADER_SCENES else "tasks")


def loading_body(layout):
    scene = loader_scene(layout)
    loader = (
        f'<svg class="loader-scene loader-{scene}" viewBox="0 0 96 48" fill="none" stroke="currentColor" stroke-width="1.6" '
        f'stroke-linecap="round" stroke-linejoin="round" focusable="false">{LOADER_SCENES[scene]}</svg>'
    )
    return f'<div class="section-loading loading-{layout}"><div class="section-loader" aria-hidden="true">{loader}</div><p class="section-loading-label">{ui.ui("Waiting its turn")}</p><div class="skeleton-lines" aria-hidden="true"><i></i><i></i><i></i></div></div>'


# A phone showing the widgets: weather, schedule and news tiles over a few rows of the day.
PHONE_MOCK = (
    '<svg class="app-card-art" viewBox="0 0 64 112" aria-hidden="true" focusable="false">'
    '<rect class="frame" x="2" y="2" width="60" height="108" rx="11"/><rect class="screen" x="6" y="9" width="52" height="94" rx="7"/>'
    '<rect class="w1" x="10" y="16" width="14" height="16" rx="3"/><rect class="w2" x="25" y="16" width="14" height="16" rx="3"/>'
    '<rect class="w3" x="40" y="16" width="14" height="16" rx="3"/><rect class="row" x="10" y="37" width="44" height="22" rx="4"/>'
    '<path class="line" d="M14 44h18M14 50h28M14 55h12"/><rect class="row" x="10" y="63" width="44" height="14" rx="4"/>'
    '<path class="line" d="M14 70h22"/><circle class="dot" cx="16" cy="94" r="4"/><rect class="pill" x="23" y="90" width="31" height="8" rx="4"/></svg>'
)


def app_card():
    """The Android app's widgets, offered once; briefing.js shows it only on hosted pages until it is dismissed."""
    return (
        f'<aside class="app-card" hidden aria-labelledby="app-card-title">{PHONE_MOCK}'
        f'<div><p class="app-card-eyebrow">{ui.ui("Widgets · Android")}</p><h2 id="app-card-title">{ui.ui("Your briefing on your home screen")}</h2>'
        f"<p>{ui.ui('The Android app adds home screen widgets: weather, today’s schedule, news and your secretary, without opening a browser.')}</p>"
        f'<p class="app-card-actions"><a class="app-card-download" href="/app/download">{ui.ui("Download the Android app")}</a>'
        f'<button type="button" class="app-card-dismiss">{ui.ui("Don’t show again")}</button></p>'
        f'<p class="app-card-note">{ui.ui("Already installed? In the app, open Link this phone, then enter its code under Phones.")}</p></div></aside>'
    )


def plan_chips(plan, ui_titles, kind):
    """What the briefing being prepared will include; browser.js marks each chip as its section arrives."""
    chips = "".join(
        f'<li data-section="section-{n}">{glance.section_icon(tag, kind)}{display_heading(title, translate=ui_titles)}</li>'
        for n, (tag, title) in enumerate(plan, 1)
    )
    return f'<div class="plan-chips"><p>{ui.ui("It will include")}</p><ul>{chips}</ul></div>'


def preview_shell(plan, ui_titles=False, kind="gm"):
    return grid(
        [
            (
                tag,
                section_markup(
                    n,
                    display_heading(title, translate=ui_titles),
                    loading_body(tag),
                    tag,
                    pending=True,
                    kind=kind,
                ),
                1,
                "band" if tag in TOP_BANDS else "",
            )
            for n, (tag, title) in enumerate(plan, 1)
        ],
        kind=kind,
    )


def edition(
    document, date, kind, available, images=None, preview_plan=None, ui_intro=False
):
    native.validate(document, partial=preview_plan is not None)
    cards = []
    for number, section in enumerate(document["sections"], 1):
        title = visible_text(
            native.section_title(section, date, document.get("lang", "en"))
        )
        # Section notes and the closing line are no longer shown (#372); older editions keep them in their data.
        content = section_body(section, document, images or {}, date, kind)
        cards.append(
            (
                section[0],
                section_markup(
                    number,
                    display_heading(title),
                    content,
                    section[0],
                    kind=kind,
                    count=open_count(section, date),
                ),
                estimated_height(content),
                "band"
                if section[0] in TOP_BANDS or "wx-chart" in content
                else "strip"
                if one_line(section)
                else "",
            )
        )
    sections = [] if preview_plan is not None else [grid(cards, kind=kind)]
    switches = []
    for other, label in KINDS.items():
        if other in available:
            selected = " selected" if other == kind else ""
            current = ' aria-current="page"' if other == kind else ""
            switches.append(
                f'<a class="edition-link{selected}" href="{other}.html"{current}>{label}</a>'
            )
        else:
            switches.append(
                f'<span class="edition-unavailable" aria-label="{label} briefing not available yet"><span>{label}</span><small>Not yet</small></span>'
            )
    template = (ASSETS / "edition.html").read_text(encoding="utf-8")
    values = {
        "KIND": kind,
        "DATE": date,
        "EDITION": KINDS[kind],
        "ARTICLELABEL": ui.text(KINDS[kind] + " briefing"),
        "SWITCHES": "".join(switches),
        "SECTIONS": "".join(sections),
        "STAGE": ""
        if preview_plan is None
        else plan_chips(preview_plan, ui_intro, kind),
        # Last in the page in every state, below the sections and any band, never beside the prompt (#428).
        "CLOSING": app_card(),
        "HASH": hashlib.sha256(
            json.dumps(document, ensure_ascii=False, separators=(",", ":")).encode()
        ).hexdigest()[:12],
        "TITLE": ui.ui(document["greeting"])
        if ui_intro
        else keep_whole(native.escaped(document["greeting"])),
        "SUBTITLE": ui.ui(document["opening"])
        if ui_intro
        else native.escaped(document["opening"]),
        "LANG": ui.current() if ui_intro else document.get("lang", "en"),
        "SOURCE": kind + ".json",
        "SOURCELABEL": "View saved data",
        "ICONS": favicon_links(""),
    }
    output = re.sub(r"\{\{([A-Z]+)\}\}", lambda match: values[match[1]], template)
    return (
        output.replace("data-content lang=", "data-ui-language lang=")
        if ui_intro
        else output
    )


def build(runtime, date, fetch_images=False, include_assets=True, kind=None):
    if Date.fromisoformat(date).isoformat() != date:
        raise ValueError("Use an ISO YYYY-MM-DD date")
    if kind is not None and kind not in KINDS:
        raise ValueError("Unknown edition kind")
    sources = {}
    for selected in [kind] if kind else KINDS:
        path = native.source_path(runtime, date, selected)
        if path.is_file():
            sources[selected] = path.read_bytes()
    if not sources:
        raise ValueError("No saved morning or evening briefing for this date")
    documents = {
        kind: native.parse(source.decode("utf-8")) for kind, source in sources.items()
    }
    urls = list(
        dict.fromkeys(
            url for document in documents.values() for url in native.news_urls(document)
        )
    )[:32]
    covers = [
        url for document in documents.values() for url in native.cover_urls(document)
    ]
    cache = runtime / "browser-images" / date
    if fetch_images and urls:
        try:
            hints = feed_images(str(cache_path()), urls)
        except (ValueError, sqlite3.Error):
            hints = {}  # The archive only adds a fallback; previews still work without it.
        cache_previews(urls, cache, runtime / "browser-images" / "objects", hints)
    images, image_files = cached_previews(
        cache, urls + covers, responsive=not include_assets
    )
    files = dict(image_files)
    for kind, document in documents.items():
        files[f"{kind}.html"] = edition(
            document, date, kind, documents, images
        ).encode()
        files[kind + ".json"] = sources[kind]
    if include_assets:
        for name in (
            "briefing.css",
            "briefing.js",
            "fonts/lora-italic.woff2",
            "fonts/OFL.txt",
            *ICON_TYPES,
        ):
            files[name] = (ASSETS / name).read_bytes()
    files["index.html"] = files["gm.html" if "gm" in documents else "gn.html"]
    return files


def main():
    parser = argparse.ArgumentParser(
        description="Cache publisher previews for saved native editions; never export webpages."
    )
    parser.add_argument("--secretary-dir", type=Path, required=True)
    parser.add_argument("--date", required=True)
    parser.add_argument(
        "--fetch-images",
        action="store_true",
        required=True,
        help="Explicitly authorize public publisher-image requests",
    )
    args = parser.parse_args()
    files = build(
        args.secretary_dir.expanduser().resolve(),
        args.date,
        fetch_images=True,
        include_assets=False,
    )
    print(
        json.dumps(
            {
                "date": args.date,
                "publisher_images": sum(name.startswith("media/") for name in files),
                "exported": False,
            }
        ),
        flush=True,
    )


if __name__ == "__main__":
    main()
