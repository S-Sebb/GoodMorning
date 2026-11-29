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


def section_markup(
    number, heading, content, layout, pending=False, kind="gm", count=""
):
    busy = ' data-pending="true" aria-busy="true"' if pending else ""
    badge = f'<small class="section-count">{count}</small>' if count else ""
    return (
        f'<section id="section-{number}" class="briefing-section {layout}"{busy}><header><h2>{glance.section_icon(layout, kind)}'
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


def weight(section):
    return (
        sum(len(rows(section, tag)) for tag in ("events", "actions", "errands"))
        + 2 * len(rows(section, "decisions"))
        or 1
    )


def boards(cards):
    """Schedule beside Tasks (or Today) on wide screens when their lengths are close; a much longer task list takes
    the Reminders under the schedule instead of leaving a gap. Phones stack every card."""
    out, index = [], 0
    while index < len(cards):
        (section, markup), following = cards[index], cards[index + 1 : index + 3]
        if (
            section[0] == "schedule"
            and following
            and following[0][0][0] in ("tasks", "today")
        ):
            a, b = weight(section), weight(following[0][0])
            if b > 1.5 * a and len(following) > 1 and following[1][0][0] == "attention":
                out.append(
                    f'<div class="board stack">{markup}{following[0][1]}{following[1][1]}</div>'
                )
                index += 3
                continue
            if max(a, b) <= 3 * min(a, b):
                lean = (
                    " lean-left"
                    if a > 1.5 * b
                    else " lean-right"
                    if b > 1.5 * a
                    else ""
                )
                out.append(f'<div class="board{lean}">{markup}{following[0][1]}</div>')
                index += 2
                continue
        out.append(markup)
        index += 1
    return "".join(out)


def keep_whole(text):
    """Hyphenated words and clock times never break across lines in the headline."""
    return re.sub(
        r"\d{1,2}:\d{2}|[^\W_]+(?:[-‑][^\W_]+)+",
        lambda match: f'<span class="whole">{match[0]}</span>',
        text,
    )


# Small scenes for a section being prepared; parts a1–a3 animate only while it is the working section.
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
}


def loading_body(layout):
    scene = LOADER_LAYOUTS.get(layout, layout if layout in LOADER_SCENES else "tasks")
    loader = (
        f'<svg class="loader-scene loader-{scene}" viewBox="0 0 96 48" fill="none" stroke="currentColor" stroke-width="1.6" '
        f'stroke-linecap="round" stroke-linejoin="round" focusable="false">{LOADER_SCENES[scene]}</svg>'
    )
    return f'<div class="section-loading loading-{layout}"><div class="section-loader" aria-hidden="true">{loader}</div><p class="section-loading-label">{ui.ui("Waiting its turn")}</p><div class="skeleton-lines" aria-hidden="true"><i></i><i></i><i></i></div></div>'


def preview_shell(plan, ui_titles=False, kind="gm"):
    return "".join(
        section_markup(
            n,
            display_heading(title, translate=ui_titles),
            loading_body(tag),
            tag,
            pending=True,
            kind=kind,
        )
        for n, (tag, title) in enumerate(plan, 1)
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
                section,
                section_markup(
                    number,
                    display_heading(title),
                    content,
                    section[0],
                    kind=kind,
                    count=open_count(section, date),
                ),
            )
        )
    sections = [boards(cards)]
    if preview_plan is not None:
        sections = [preview_shell(preview_plan, ui_titles=ui_intro, kind=kind)]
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
