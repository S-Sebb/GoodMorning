"""Structured client-ready JSON representations for GoodMorning's web UI views.

Every builder returns pure data without HTML fragments so a native/WASM client
(such as Rune) can render Morning/Evening briefings, offline snapshots, Schedule,
Letters, About me, and the app shell with zero HTML parsing.
"""

import hashlib
import json
import re
import sqlite3
from collections import Counter
from datetime import UTC, datetime, timedelta
from datetime import date as Date
from urllib.parse import parse_qs
from zoneinfo import ZoneInfo

from goodmorning import anime, games, stocks
from goodmorning.briefings import briefing_document as native
from goodmorning.briefings import briefing_glance as glance
from goodmorning.briefings.briefing_day import briefing_day
from goodmorning.briefings.briefing_document import is_life_category
from goodmorning.briefings.briefing_images import cached_previews
from goodmorning.briefings.briefing_stream import DEFAULT_PLANS
from goodmorning.briefings.briefing_stream import load as load_preview
from goodmorning.briefings.briefing_web import (
    KINDS,
    RANK,
    TOP_BANDS,
    loader_scene,
    one_line,
    visible_text,
)
from goodmorning.briefings.briefing_web import rows as section_rows
from goodmorning.calendar import public_holidays
from goodmorning.calendar.calendar_safety import clean_preparation
from goodmorning.calendar.calendar_store import endpoints
from goodmorning.records import celebrations
from goodmorning.records import letters as letter_records
from goodmorning.records import memory as memories
from goodmorning.runtime_files import (
    calendar_config,
    normalize_secretary_name,
)
from goodmorning.setup_flow import GENDERS
from goodmorning.stocks import INDICES
from goodmorning.weather import outlook_text

from . import about_me
from . import color_schemes as site_colors
from . import language as ui
from . import letters as letters_web
from . import models as site_models
from . import schedule as schedule_web
from .avatar_images import MAX_AVATAR_BYTES
from .briefing_chat import avatar_variant
from .briefing_resources import GEN_ICON_NAMES
from .chat_theme import clock_theme
from .chat_uploads import MAX_UPLOAD_BYTES
from .release import VERSION, release_info, version_number

SCHEMA_VERSION = 1
BOOTSTRAP_PAGES = frozenset(
    {"gm", "gn", "schedule", "chat", "letters", "about-me", "initialize"}
)
DUE_RE = re.compile(
    r"(Soft target|Due|弹性目标日期|截止)\s*[:：]\s*(\d{4}-\d{2}-\d{2})"
)
RAW_DEADLINE_RE = re.compile(
    r"deadline\s+(\d{4}-\d{2}-\d{2})(\s*\(soft\))?", re.IGNORECASE
)
WEEKDAY_SHORT = {
    "en": ("Mon", "Tue", "Wed", "Thu", "Fri", "Sat", "Sun"),
    "zh-CN": ("周一", "周二", "周三", "周四", "周五", "周六", "周日"),
}
OPTIONAL_MARKERS = frozenset({"optional", "可选", "nice-to-do"})
FLEXIBLE_MARKERS = frozenset({"flexible", "弹性", "to be scheduled", "待安排"})


def parse_format_param(query):
    """Validate optional ?format=json|html query parameter, returning 'json', 'html', or None."""
    if "format" not in query:
        return None
    values = query["format"]
    if len(values) != 1 or values[0] not in ("json", "html"):
        raise ValueError("Invalid format")
    return values[0]


def prefers_json(accept_header):
    """True when the HTTP Accept header prefers application/json over text/html.

    Resolves effective quality for both media types by RFC 9110 specificity
    (exact > type/* > */*) and keeps legacy HTML defaults on ties and bare */*.
    """
    if not accept_header or not isinstance(accept_header, str):
        return False
    json_best = (0, 0.0)
    html_best = (0, 0.0)
    for part in accept_header.split(","):
        piece = part.strip()
        if not piece:
            continue
        segments = [seg.strip() for seg in piece.split(";")]
        media = segments[0].lower()
        if "/" not in media:
            continue
        q = 1.0
        valid_q = True
        for param in segments[1:]:
            if param.lower().startswith("q="):
                try:
                    q = float(param[2:].strip())
                except ValueError:
                    valid_q = False
                    break
                if not (0.0 <= q <= 1.0):
                    valid_q = False
                    break
        if not valid_q:
            continue
        if media == "application/json" or (
            media.startswith("application/") and media.endswith("+json")
        ):
            if 3 > json_best[0] or (3 == json_best[0] and q > json_best[1]):
                json_best = (3, q)
        elif media == "application/*":
            if 2 > json_best[0] or (2 == json_best[0] and q > json_best[1]):
                json_best = (2, q)
        elif media == "text/html":
            if 3 > html_best[0] or (3 == html_best[0] and q > html_best[1]):
                html_best = (3, q)
        elif media == "text/*":
            if 2 > html_best[0] or (2 == html_best[0] and q > html_best[1]):
                html_best = (2, q)
        elif media == "*/*":
            if 1 > json_best[0] or (1 == json_best[0] and q > json_best[1]):
                json_best = (1, q)
            if 1 > html_best[0] or (1 == html_best[0] and q > html_best[1]):
                html_best = (1, q)
    return json_best[1] > html_best[1]


def wants_json(query_string, headers):
    """Determine whether a dual-format endpoint should emit structured JSON."""
    query = parse_qs(query_string, keep_blank_values=True)
    explicit = parse_format_param(query)
    if explicit is not None:
        return explicit == "json"
    accept = headers.get("Accept", "") if headers else ""
    return prefers_json(accept)


def _cached_image(url, images):
    if not url or not images:
        return None
    entry = images.get(url)
    if not entry:
        return None
    src = "/" + entry["src"].lstrip("/")
    result = {"src": src}
    if entry.get("small_src"):
        result["small_src"] = "/" + entry["small_src"].lstrip("/")
    if entry.get("small_width"):
        result["small_width"] = entry["small_width"]
    if entry.get("width"):
        result["width"] = entry["width"]
    if entry.get("height"):
        result["height"] = entry["height"]
    if entry.get("alt") is not None:
        result["alt"] = visible_text(entry["alt"])
    return result


def _as_of_entry(stamp):
    if not stamp:
        return None
    return {"time": stamp[0], "stale": bool(stamp[1])}


def _weather_hourly(frame):
    """Structured 18-hour weather/rain/AQI series matching briefing_glance.combined_chart."""
    hours = frame["hours"]
    past = frame["past"]
    temps = [round(row[0]) for row in hours]
    y_max, y_mid, y_min = glance.y_scale(temps)
    start_hour = int(frame["start"][11:13])
    if frame["start"][11:13] == "18":
        day = Date.fromisoformat(frame["start"][:10]) + timedelta(days=1)
        weekday = WEEKDAY_SHORT[ui.current()][day.weekday()]
        periods = [
            ui.text("This evening"),
            ui.text("Overnight"),
            ui.text("{day} morning", day=weekday),
        ]
    else:
        periods = [
            ui.text("This morning"),
            ui.text("This afternoon"),
            ui.text("This evening"),
        ]
    as_of = frame.get("as_of") or {}
    points = []
    for index, (temp, precip, aqi) in enumerate(hours):
        points.append(
            {
                "index": index,
                "time": f"{(start_hour + index) % 24:02d}:00",
                "past": index < past,
                "temperature_c": temp,
                "temperature_rounded": round(temp),
                "precip_prob_pct": precip,
                "wet": precip >= native.WET_HOUR_PROB,
                "aqi": aqi,
            }
        )
    return {
        "start": frame["start"],
        "past": past,
        "snow": bool(frame["snow"]),
        "wet_threshold_pct": native.WET_HOUR_PROB,
        "units": {"temperature": "°C", "precipitation": "%", "aqi": "US AQI"},
        "y_scale": {"max": y_max, "mid": y_mid, "min": y_min},
        "periods": periods,
        "sun": [
            {
                "kind": kind,
                "offset": at,
                "time": native.frame_clock(frame, at),
            }
            for kind, at in frame["sun"]
        ],
        "night": [{"start": start, "end": end} for start, end in frame["night"]],
        "links": dict(frame["links"]),
        "as_of": {
            "forecast": _as_of_entry(as_of.get("forecast")),
            "air": _as_of_entry(as_of.get("air")),
        },
        "air_now": dict(frame["air_now"]) if frame.get("air_now") else None,
        "points": points,
    }


def _weather_source(frame, card):
    if not frame or card == "warning":
        return None
    key = "air" if card == "air" else "forecast"
    has_air = bool(frame["hours"][0][2] is not None or frame.get("air_now"))
    stamp = (frame.get("as_of") or {}).get(key)
    if key == "air" and not has_air and not stamp:
        return None
    url = frame["links"][key]
    name = "Open-Meteo" if key == "forecast" else native.air_source_name(url)
    return {
        "name": name,
        "url": url,
        "as_of": stamp[0] if stamp else None,
        "stale": bool(stamp[1]) if stamp else False,
    }


def _weather_block(block):
    frame = block[2] if len(block) == 3 else None
    raw_cards = {row[0]: row for row in block[1]}
    cards = []
    for row in block[1]:
        kind, raw_metric, detail, *custom = row
        default_label, icon_name, style = native.WEATHER[kind]
        label = custom[0] if custom else ui.text(default_label)
        summary = native.weather_summary(kind, frame, ui.text) if frame else None
        if summary:
            main, sub = summary
        elif raw_metric is not None:
            main, sub = native.weather_parts(kind, raw_metric)
        else:
            main, sub = None, None
        has_air = bool(
            frame and (frame["hours"][0][2] is not None or frame.get("air_now"))
        )
        aqi_lvl = native.aqi_level(frame) if kind == "air" and has_air else None
        cards.append(
            {
                "kind": kind,
                "label": label,
                "icon": icon_name,
                "style": style,
                "value": main,
                "sub": sub,
                "raw_value": raw_metric,
                "detail": visible_text(detail),
                "aqi_level": aqi_lvl,
                "aqi_label": ui.text(native.AQI_LEVELS[aqi_lvl][1])
                if aqi_lvl is not None
                else None,
                "aqi_now": dict(frame["air_now"])
                if kind == "air" and frame and frame.get("air_now")
                else None,
                "source": _weather_source(frame, kind),
            }
        )
    tone = None
    if frame:
        high = max(round(t) for t, _, _ in native.hours_ahead(frame))
        tone = glance.tone(high)
    wear = glance.last_sentence(raw_cards.get("temperature", [None, None, ""])[2])
    warning_text = (
        visible_text(raw_cards["warning"][2]) if "warning" in raw_cards else None
    )
    return {
        "type": "weather",
        "has_frame": frame is not None,
        "tone": tone,
        "wear": visible_text(wear) if wear else "",
        "warning": warning_text,
        "cards": cards,
        "hourly": _weather_hourly(frame) if frame else None,
    }


def _outlook_block(block):
    _, low, high, symbol, sky, compare, alert, bring = block[:8]
    frame = block[8] if len(block) == 9 else None
    words = outlook_text(block, ui.text)
    bring_items = [
        {
            "code": entry[0],
            **({"time": entry[1]} if len(entry) == 2 else {}),
            "text": text_line,
        }
        for entry, text_line in zip(bring, words["bring"])
    ]
    result = {
        "type": "outlook",
        "low_c": low,
        "high_c": high,
        "unit": "°C",
        "tone": glance.tone(high),
        "icon": symbol,
        "sky": list(sky),
        "sky_text": words["sky"],
        "compare": compare,
        "compare_text": words["compare"] or "",
        "alert": alert,
        "alert_text": words["alert"] or "",
        "bring": bring_items,
        "hourly": _weather_hourly(frame) if frame else None,
    }
    if frame:
        rain_main, rain_sub = native.weather_summary("precipitation", frame, ui.text)
        result["rain_summary"] = {"value": rain_main, "sub": rain_sub}
        air_sum = native.weather_summary("air", frame, ui.text)
        if air_sum:
            lvl = native.aqi_level(frame)
            result["air_summary"] = {
                "value": air_sum[0],
                "sub": air_sum[1],
                "aqi_level": lvl,
                "aqi_label": ui.text(native.AQI_LEVELS[lvl][1]),
            }
    return result


def _news_kind(category, country_code):
    if country_code or re.search(r"\bNational\s*(?:[—–:-]\s*)?[A-Z]{2}\s*$", category):
        return "national"
    if is_life_category(category):
        return "life"
    if re.search(r"(?<![a-z])ai(?![a-z])|人工智能", category.casefold()):
        return "ai"
    return "world"


def _news_block(block, images):
    category = block[1]
    country_code = block[3] if len(block) == 4 else None
    stories = []
    for headline, summary, refs in block[2]:
        image = next(
            (img for _, url in refs if (img := _cached_image(url, images)) is not None),
            None,
        )
        stories.append(
            {
                "headline": visible_text(headline),
                "summary": visible_text(summary),
                "sources": [
                    {"label": visible_text(label), "url": url} for label, url in refs
                ],
                "image": image,
            }
        )
    return {
        "type": "news",
        "kind": _news_kind(category, country_code),
        "category": visible_text(category),
        "country_code": country_code,
        "story_count": len(stories),
        "stories": stories,
    }


def _extract_task_flags(
    status, detail, section_type, date="", *, blank_date_is_flexible=False
):
    due_date, due_soft = None, False
    match = DUE_RE.search(detail or "")
    if match:
        due_date = match.group(2)
        due_soft = match.group(1) in ("Soft target", "弹性目标日期")
    else:
        raw = RAW_DEADLINE_RE.search(detail or "")
        if raw:
            due_date = raw.group(1)
            due_soft = bool(raw.group(2))
    parts = [
        p.strip().casefold() for p in re.split(r"[·|\n]+", detail or "") if p.strip()
    ]
    optional = section_type == "nice-to-do" or any(p in OPTIONAL_MARKERS for p in parts)
    flexible = (blank_date_is_flexible and not date) or any(
        p in FLEXIBLE_MARKERS for p in parts
    )
    heads_up = status == "open" and any(
        (detail or "").startswith(ui.text(note, lang=lang))
        for note in native.HEADS_UP
        for lang in ("en", "zh-CN")
    )
    return {
        "due_date": due_date,
        "due_soft": due_soft,
        "optional": optional,
        "flexible": flexible,
        "heads_up": heads_up,
    }


def _action_day_label(day, briefing_date):
    if not day:
        return ui.text("To be scheduled")
    if not re.fullmatch(r"\d{4}-\d{2}-\d{2}", day):
        return visible_text(day)
    if briefing_date and day < briefing_date:
        return ui.text("Still open") + " — " + ui.day_text(day)
    if native.later(day, briefing_date):
        return (
            ui.text("Coming up")
            + " — "
            + ui.day_text(day, full=True, reference=briefing_date)
        )
    if briefing_date:
        try:
            delta = (Date.fromisoformat(day) - Date.fromisoformat(briefing_date)).days
            if delta == 0:
                return ui.text("Today")
            if delta == 1:
                return ui.text("Tomorrow")
        except ValueError:
            pass
    return ui.day_text(day, full=True, reference=briefing_date)


def _group_action_rows(rows, briefing_date, section_type, collapse=True):
    """Group task rows by project, matching native._render_project_subgroups."""
    subgroups = {}
    for row in rows:
        # row: (id, revision, occurrence_id, date, status, title, detail)
        project = native._project_of(row[6])
        cleaned = native._detail_for_project_group(row[6], project, row[5])
        subgroups.setdefault(project, []).append((row, cleaned))

    def _urgency(entries):
        hard_dates, soft_dates = [], []
        for _, cleaned in entries:
            for match in DUE_RE.finditer(cleaned):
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
    collapsible = collapse and sum(len(entries) for _, entries in ordered) > 4
    projects = []
    for index, (project, entries) in enumerate(ordered):
        dates = set()
        for _, cleaned in entries:
            found = re.findall(
                r"(?:Soft target|Due|弹性目标日期|截止)\s*[:：]\s*(\d{4}-\d{2}-\d{2})",
                cleaned,
            )
            dates.add(found[0] if len(found) == 1 else "")
        shared_date = next(iter(dates)) if len(dates) == 1 and next(iter(dates)) else ""
        shared_due = ""
        if shared_date:
            hards = sum("Due" in c or "截止" in c for _, c in entries)
            at = next(
                (
                    re.search(r"(?:Due|截止)\s*[:：]\s*\S+", c)
                    for _, c in entries
                    if re.search(r"(?:Due|截止)\s*[:：]", c)
                ),
                None,
            )
            soft = next(
                (
                    re.search(r"(?:Soft target|弹性目标日期)\s*[:：]\s*\S+", c)
                    for _, c in entries
                    if re.search(r"(?:Soft target|弹性目标日期)\s*[:：]", c)
                ),
                None,
            )
            picked = (
                (at.group(0) if at else None)
                if hards
                else (soft.group(0) if soft else None)
            )
            shared_due = picked.strip() if picked else ""
        has_hard = _urgency(entries)[2]
        items = []
        for row, cleaned in entries:
            detail_display = cleaned
            if shared_due:
                detail_display = detail_display.replace(shared_due, "")
                parts = [
                    p.strip(" \t|·—-–:;,")
                    for p in re.split(r"[·\n]+", detail_display.replace("|", "·"))
                ]
                detail_display = " · ".join(p for p in parts if p).strip(" \t·|")
            flags = _extract_task_flags(
                row[4], row[6], section_type, row[3], blank_date_is_flexible=True
            )
            items.append(
                {
                    "id": row[0],
                    "revision": row[1],
                    "occurrence_id": row[2],
                    "date": row[3],
                    "status": row[4],
                    "done": row[4] == "done",
                    "title": visible_text(row[5]),
                    "detail": visible_text(
                        native._human_due(detail_display, briefing_date)
                    ),
                    "raw_detail": visible_text(row[6]),
                    "project": project,
                    **flags,
                }
            )
        projects.append(
            {
                "project": project,
                "label": project if project else ui.text("General"),
                "shared_due": visible_text(native._human_due(shared_due, briefing_date))
                if shared_due
                else "",
                "default_open": (not collapsible) or (index < 2) or has_hard,
                "items": items,
            }
        )
    return collapsible, projects


def _actions_block(block, briefing_date, section_type):
    grouped = {}
    for row in block[1]:
        grouped.setdefault(row[3], []).append(row)
    days = []
    for day, rows in grouped.items():
        collapsible, projects = _group_action_rows(
            rows, briefing_date, section_type, collapse=not day
        )
        days.append(
            {
                "date": day,
                "label": _action_day_label(day, briefing_date),
                "collapsible": collapsible,
                "projects": projects,
            }
        )
    return {"type": "actions", "days": days}


def _tasks_block(block, briefing_date, section_type):
    items = []
    for status, title, detail in block[1]:
        project = native._project_of(detail)
        flags = _extract_task_flags(status, detail, section_type)
        items.append(
            {
                "status": status,
                "done": status == "done",
                "title": visible_text(title),
                "detail": visible_text(native._human_due(detail, briefing_date)),
                "project": project,
                **flags,
            }
        )
    return {"type": "tasks", "items": items}


def _flexible_block(block, briefing_date):
    grouped = {}
    for day, status, title, detail in block[1]:
        grouped.setdefault(day, []).append((status, title, detail))
    days = []
    for day, rows in grouped.items():
        items = []
        for status, title, detail in rows:
            project = native._project_of(detail)
            flags = _extract_task_flags(status, detail, "flexible", day)
            flags["flexible"] = True
            items.append(
                {
                    "date": day,
                    "status": status,
                    "done": status == "done",
                    "title": visible_text(title),
                    "detail": visible_text(native._human_due(detail, briefing_date)),
                    "project": project,
                    **flags,
                }
            )
        days.append(
            {
                "date": day,
                "label": _action_day_label(day, briefing_date)
                if day
                else ui.text("No date assigned"),
                "items": items,
            }
        )
    return {"type": "flexible", "days": days}


def _events_block(rows, briefing_date, kind, rain=None):
    grouped = {}
    for item_id, revision, day, time_text, title, place, prep in rows:
        match = glance.TIMED.match(time_text or "")
        start, end = (
            (match[1].zfill(5), match[2].zfill(5) if match[2] else "")
            if match
            else (time_text or "", "")
        )
        norm_time = (time_text or "").strip().casefold()
        all_day = norm_time in ("all day", "全天")
        grouped.setdefault(day, []).append(
            {
                "id": item_id,
                "revision": revision,
                "date": day,
                "time": time_text,
                "timed": bool(match),
                "all_day": all_day,
                "unknown_time": (not bool(match)) and not all_day,
                "start": start,
                "end": end,
                "title": visible_text(title),
                "place": visible_text(place),
                "preparation": visible_text(clean_preparation(prep)),
                "overlaps": [],
            }
        )
    days = []
    for day in sorted(grouped, key=lambda d: d or ""):
        events = [e for e in grouped[day] if not e["timed"]] + sorted(
            (e for e in grouped[day] if e["timed"]), key=lambda e: e["start"]
        )
        active = []
        for event in (e for e in events if e["timed"]):
            start = event["start"]
            end = event["end"] or start
            still_active = []
            for other in active:
                other_end = other["end"] or other["start"]
                if other_end > start:
                    if other["title"] not in event["overlaps"]:
                        event["overlaps"].append(other["title"])
                    if event["title"] not in other["overlaps"]:
                        other["overlaps"].append(event["title"])
                    still_active.append(other)
            if end > start:
                still_active.append(event)
            active = still_active
        days.append(
            {
                "date": day,
                "label": _action_day_label(day, briefing_date),
                "events": events,
            }
        )
    return {
        "type": "events",
        "rain_marker": {"date": rain[0], "time": rain[1]} if rain else None,
        "days": days,
    }


def _agenda_block(block, briefing_date):
    labels = (
        list(block[2])
        if len(block) == 3
        else [ui.text(lbl) for lbl in native.AGENDA_LABELS]
    )
    grouped = {}
    for day, time_text, event, place, prep in block[1]:
        grouped.setdefault(day, []).append(
            {
                "date": day,
                "time": visible_text(time_text),
                "event": visible_text(event),
                "place": visible_text(place),
                "preparation": visible_text(clean_preparation(prep)),
            }
        )
    return {
        "type": "agenda",
        "labels": labels,
        "days": [
            {
                "date": day,
                "label": _action_day_label(day, briefing_date) if day else "",
                "items": items,
            }
            for day, items in grouped.items()
        ],
    }


def _decisions_block(block, briefing_date):
    items = []
    for row in block[1]:
        entry_id, revision, raw_title, raw_detail = row
        disp_title, disp_detail = native._decision_display(
            raw_title, raw_detail, briefing_date
        )
        parts = disp_detail.split(" · ") if disp_detail else []
        short = [visible_text(p) for p in parts if len(p) <= 32]
        long_notes = [visible_text(p) for p in parts if len(p) > 32]
        is_calendar_notice = bool(re.fullmatch(r"[0-9a-f]{16}", entry_id))
        is_idea = bool(re.fullmatch(r"ib_[0-9a-f]{16}", entry_id))
        kind = (
            "calendar_change" if is_calendar_notice else "idea" if is_idea else "draft"
        )
        items.append(
            {
                "id": entry_id,
                "revision": revision,
                "kind": kind,
                "title": visible_text(disp_title),
                "detail": visible_text(disp_detail),
                "meta": short,
                "notes": long_notes,
                "reviewable": not is_calendar_notice,
                "idea_entry_id": entry_id if is_idea else None,
            }
        )
    return {"type": "decisions", "items": items}


def _errands_block(block):
    items = []
    for entry_id, revision, title, finding, links, _ in block[1]:
        if not finding:
            continue
        items.append(
            {
                "id": entry_id,
                "revision": revision,
                "title": visible_text(title),
                "finding": visible_text(finding),
                "sources": [
                    {"label": visible_text(label), "url": url} for label, url in links
                ],
            }
        )
    return {"type": "errands", "items": items}


def _holdings_block(block, briefing_date):
    rows = block[1]
    closed = (block[2] if len(block) > 2 else None) or {}
    indices = block[3] if len(block) > 3 else ()
    markets = []
    for currency, market_name in (("CNY", "A-shares"), ("USD", "US stocks")):
        group = [
            row + [0, 0, False][len(row) - 8 :] for row in rows if row[7] == currency
        ]
        if not group:
            continue
        symbol_char = "¥" if currency == "CNY" else "$"
        session = max(row[2] for row in group)
        market_value = sum(row[4] * row[3] for row in group)
        day_change = sum((row[4] - row[5]) * row[3] for row in group)
        before = sum(row[5] * row[3] for row in group)
        day_change_pct = (day_change / before * 100.0) if before else 0.0
        costed = [row for row in group if row[6]]
        total_gain = (
            sum((row[4] - row[6] + row[8]) * row[3] for row in costed)
            if costed
            else None
        )
        market_indices = [
            {
                "code": code,
                "name": ui.text(INDICES[code][0]),
                "session_date": day,
                "close": close,
                "previous_close": previous,
                "change": close - previous,
                "change_pct": (close - previous) / previous * 100.0,
            }
            for code, day, close, previous in indices
            if INDICES[code][1] == currency and day == session
        ]
        holdings = []
        for (
            sym,
            name,
            day,
            shares,
            close,
            previous,
            cost,
            _,
            counted,
            dividend_today,
            shares_changed,
        ) in group:
            move = (close - previous) * shares
            pct = (close - previous) / previous * 100.0
            gain_per_share = (close - cost + counted) if cost else None
            holdings.append(
                {
                    "symbol": sym,
                    "code": sym[2:],
                    "name": visible_text(name),
                    "session_date": day,
                    "shares": shares,
                    "close": close,
                    "previous_close": previous,
                    "cost": cost,
                    "currency": currency,
                    "currency_symbol": symbol_char,
                    "day_change": move,
                    "day_change_pct": pct,
                    "total_gain": gain_per_share * shares
                    if gain_per_share is not None
                    else None,
                    "total_gain_pct": gain_per_share / cost * 100.0
                    if gain_per_share is not None and cost
                    else None,
                    "dividends_counted": counted,
                    "dividend_today": dividend_today,
                    "shares_may_have_changed": bool(shares_changed),
                    "no_trading": day < session,
                }
            )
        closed_info = None
        if currency in closed:
            closed_info = {
                "closed_date": closed[currency]["closed"],
                "closed_today": closed[currency]["closed"] == briefing_date,
                "next_trading_day": closed[currency]["next"],
            }
        markets.append(
            {
                "currency": currency,
                "currency_symbol": symbol_char,
                "label": ui.text(market_name),
                "session_date": session,
                "closed": closed_info,
                "market_value": market_value,
                "day_change": day_change,
                "day_change_pct": day_change_pct,
                "total_gain": total_gain,
                "costed_count": len(costed),
                "holding_count": len(group),
                "indices": market_indices,
                "holdings": holdings,
            }
        )
    return {"type": "holdings", "markets": markets}


def _episodes_block(block, briefing_date, images):
    items = []
    for (
        ep_id,
        title,
        local,
        episode,
        episode_title,
        episode_local,
        aired,
        cover,
    ) in block[1]:
        day, _, clock = aired.partition("T")
        items.append(
            {
                "id": ep_id,
                "title": visible_text(title),
                "local_title": visible_text(local),
                "episode": episode,
                "episode_title": visible_text(episode_title),
                "episode_local_title": visible_text(episode_local),
                "aired": aired,
                "aired_date": day,
                "aired_time": clock,
                "aired_label": ui.day_text(day, reference=briefing_date)
                + (" " + clock if clock else ""),
                "cover_url": cover,
                "image": _cached_image(cover, images),
            }
        )
    return {"type": "episodes", "items": items}


def _deals_block(block, briefing_date, images):
    items = []
    for deal_id, name, discount, price, original, ends, cover in block[1]:
        day, _, clock = ends.partition("T") if ends else ("", "", "")
        items.append(
            {
                "id": deal_id,
                "name": visible_text(name),
                "discount_percent": discount,
                "price": visible_text(price),
                "original_price": visible_text(original),
                "sale_ends": ends,
                "sale_ends_date": day,
                "sale_ends_time": clock,
                "sale_ends_label": (
                    ui.day_text(day, reference=briefing_date)
                    + (" " + clock if clock else "")
                )
                if day
                else "",
                "cover_url": cover,
                "image": _cached_image(cover, images),
            }
        )
    return {"type": "deals", "items": items}


def _celebration_block(block):
    items = []
    for item in block[1]:
        headline, line = celebrations.words(item, ui.text, ui.current())
        items.append(
            {
                "kind": item[0],
                "headline": visible_text(headline),
                "line": visible_text(line) if line else "",
                "raw": list(item),
            }
        )
    return {
        "type": "celebration",
        "items": items,
        "wish": visible_text(block[2]),
        "signer": visible_text(block[3]),
    }


def _letter_block(block, briefing_date):
    week, counts = block[1], block[2]
    is_prev = bool(briefing_date and week != letter_records.week_of(briefing_date))
    return {
        "type": "letter",
        "week": week,
        "available": counts is not None,
        "is_previous_week": is_prev,
        "counts": {
            "finished": counts[0],
            "habits": counts[1],
            "ideas": counts[2],
        }
        if counts is not None
        else None,
        "href": "/letters/" + week,
    }


def _section_open_count(section, date, kind="gm"):
    if section[0] != "tasks":
        return 0
    cutoff = date
    if kind == "gn" and date:
        try:
            cutoff = (Date.fromisoformat(date) + timedelta(days=1)).isoformat()
        except ValueError:
            cutoff = date
    return sum(
        1
        for row in section_rows(section, "actions")
        if row[4] in ("open", "partial")
        and row[3]
        and row[3] <= cutoff
        and not any(
            row[6].startswith(ui.text(note, lang=lang))
            for note in native.HEADS_UP
            for lang in ("en", "zh-CN")
        )
    )


def serialize_section(section, document, images, date, kind, index):
    """Serialize one validated briefing section into structured client-ready JSON."""
    tag = section[0]
    raw_blocks = section[1]
    lang = document.get("lang", "en")
    title = visible_text(native.section_title(section, date, lang))
    title_base, title_date = native.split_dated_title(title)
    icon_name = (
        "evening"
        if tag == "weather" and kind == "gn"
        else glance.SECTION_ICONS.get(tag, "idea")
    )
    is_calm = bool(raw_blocks and all(block[0] == "p" for block in raw_blocks))
    has_chart = any(
        (b[0] == "weather" and len(b) == 3) or (b[0] == "outlook" and len(b) == 9)
        for b in raw_blocks
    )
    if tag in TOP_BANDS or has_chart:
        layout_hint = "band"
    elif one_line(section):
        layout_hint = "strip"
    else:
        layout_hint = "column"

    blocks = []
    timeline_emitted = False
    rain = glance.rain_from(document) if kind == "gm" else None
    for block in raw_blocks:
        btag = block[0]
        if btag == "weather":
            blocks.append(_weather_block(block))
        elif btag == "outlook":
            blocks.append(_outlook_block(block))
        elif btag == "news":
            blocks.append(_news_block(block, images))
        elif btag == "actions":
            blocks.append(_actions_block(block, date, tag))
        elif btag == "tasks":
            blocks.append(_tasks_block(block, date, tag))
        elif btag == "flexible":
            blocks.append(_flexible_block(block, date))
        elif btag == "events":
            if not timeline_emitted:
                blocks.append(
                    _events_block(section_rows(section, "events"), date, kind, rain)
                )
                timeline_emitted = True
        elif btag == "agenda":
            blocks.append(_agenda_block(block, date))
        elif btag == "decisions":
            blocks.append(_decisions_block(block, date))
        elif btag == "errands":
            blocks.append(_errands_block(block))
        elif btag == "holdings":
            blocks.append(_holdings_block(block, date))
        elif btag == "episodes":
            blocks.append(_episodes_block(block, date, images))
        elif btag == "deals":
            blocks.append(_deals_block(block, date, images))
        elif btag == "celebration":
            blocks.append(_celebration_block(block))
        elif btag == "letter":
            blocks.append(_letter_block(block, date))
        elif btag == "p":
            blocks.append(
                {
                    "type": "p",
                    "text": visible_text(block[1]),
                    "sources": [
                        {"label": visible_text(label), "url": url}
                        for label, url in (block[2] if len(block) == 3 else [])
                    ],
                }
            )
        elif btag == "list":
            blocks.append(
                {"type": "list", "items": [visible_text(item) for item in block[1]]}
            )
        elif btag == "table":
            blocks.append(
                {
                    "type": "table",
                    "columns": [visible_text(col) for col in block[1]],
                    "rows": [[visible_text(cell) for cell in row] for row in block[2]],
                }
            )

    open_cnt = _section_open_count(section, date, kind)
    return {
        "index": index,
        "number": index + 1,
        "id": f"section-{index + 1}",
        "type": tag,
        "title": title,
        "title_base": title_base,
        "title_date": title_date,
        "title_date_human": native.humanize_iso_date(title_date)
        if title_date
        else None,
        "icon": icon_name,
        "rank": RANK.get(tag, 6),
        "layout_hint": layout_hint,
        "calm": is_calm,
        "open_count": open_cnt,
        "open_count_label": ui.text("{count} open", count=open_cnt) if open_cnt else "",
        "note": visible_text(section[2]) if len(section) >= 3 else "",
        "blocks": blocks,
    }


def _briefing_images(app, date, document):
    images, _ = cached_previews(
        app.runtime / "browser-images" / date,
        native.image_urls(document),
        responsive=True,
    )
    return {
        url: {**entry, "src": "/" + entry["src"].lstrip("/")}
        for url, entry in images.items()
    }


def briefing_document_json(app, document, date, kind, *, images=None):
    """Canonical structured briefing document JSON used by preview, edition, and offline APIs."""
    resolved_images = (
        images if images is not None else _briefing_images(app, date, document)
    )
    doc_hash = hashlib.sha256(
        json.dumps(document, ensure_ascii=False, separators=(",", ":")).encode()
    ).hexdigest()[:12]
    sections = [
        serialize_section(section, document, resolved_images, date, kind, idx)
        for idx, section in enumerate(document["sections"])
    ]
    return {
        "schema_version": SCHEMA_VERSION,
        "v": document["v"],
        "date": date,
        "kind": kind,
        "lang": document.get("lang", "en"),
        "hash": doc_hash,
        "greeting": visible_text(document["greeting"]),
        "opening": visible_text(document["opening"]),
        "closing": visible_text(document.get("closing", "")),
        "sections": sections,
    }


def extract_checkin(job_id, status_payload):
    """Extract evening check-in state from a job status payload when waiting on check-in."""
    if not status_payload:
        return None
    for form in status_payload.get("forms") or ():
        if form.get("checkin"):
            return {
                "active": True,
                "job_id": job_id,
                "form_id": form["id"],
                "title": form.get("title", ""),
                "fields": form.get("fields", []),
                "already_done": list(form.get("already_done") or ()),
                "recovery": status_payload.get("recovery"),
                "recovery_action": status_payload.get("recovery_action"),
            }
    return None


def preview_json(app, identifier, after=-1):
    """Structured JSON version of GET /api/jobs/<id>/preview with zero HTML fragments."""
    job = app.job(identifier)
    status = app.status(identifier)
    checkin = extract_checkin(identifier, status)
    target = app.job_dir / (identifier + ".preview.json")
    checkpoint = load_preview(target)
    if not checkpoint:
        plan_entries = DEFAULT_PLANS.get(job["kind"], [])
        fallback_greeting = ui.text(
            "Preparing tonight’s briefing…"
            if job["kind"] == "gn"
            else "Preparing today’s briefing…"
        )
        result = {
            "schema_version": SCHEMA_VERSION,
            "date": job["date"],
            "kind": job["kind"],
            "revision": None,
            "image_revision": app.image_revision(job),
            "resolved": 0,
            "planned": len(plan_entries),
            "lang": job.get("language") or ui.current(),
            "greeting": fallback_greeting,
            "opening": "",
            "closing": "",
            "plan": [
                {
                    "index": idx,
                    "number": idx + 1,
                    "id": f"section-{idx + 1}",
                    "tag": tag,
                    "title": ui.text(title),
                    "state": "pending",
                    "icon": "evening"
                    if tag == "weather" and job["kind"] == "gn"
                    else glance.SECTION_ICONS.get(tag, "idea"),
                    "scene": loader_scene(tag),
                }
                for idx, (tag, title) in enumerate(plan_entries)
            ],
            "changes": [],
            "job": {"id": identifier, **status},
            "checkin": checkin,
        }
        if after < 0:
            result["sections"] = []
        return result
    plan, outcomes, document = (
        checkpoint[key] for key in ("plan", "outcomes", "document")
    )
    if not -1 <= after <= len(outcomes):
        raise ValueError("Invalid preview offset")
    # Capture image_revision before reading the manifest so we never advertise a
    # newer image_revision than the manifest snapshot serialized into sections.
    image_rev = app.image_revision(job)
    images = None
    changes = []
    ready_sections = []
    section_iter = iter(document["sections"])
    plan_items = []
    for index, (tag, title) in enumerate(plan):
        outcome = outcomes[index] if index < len(outcomes) else "pending"
        section_obj = None
        if outcome == "ready":
            raw_section = next(section_iter)
            if after < 0 or index >= after:
                if images is None:
                    images = _briefing_images(app, job["date"], document)
                section_obj = serialize_section(
                    raw_section, document, images, job["date"], job["kind"], index
                )
            if after < 0:
                ready_sections.append(section_obj)
        plan_items.append(
            {
                "index": index,
                "number": index + 1,
                "id": f"section-{index + 1}",
                "tag": tag,
                "title": visible_text(title),
                "state": outcome,
                "icon": "evening"
                if tag == "weather" and job["kind"] == "gn"
                else glance.SECTION_ICONS.get(tag, "idea"),
                "scene": loader_scene(tag),
            }
        )
        if index < len(outcomes) and index >= after:
            change = {"index": index, "state": outcome}
            if section_obj is not None:
                change["section"] = section_obj
                if section_obj["layout_hint"] == "strip" and section_obj[
                    "type"
                ] not in ("attention", "reminders", "notes"):
                    change["strip"] = True
            changes.append(change)
    lang = document.get("lang", "en")
    greeting = visible_text(document["greeting"]) or ui.text(
        "Preparing tonight’s briefing…"
        if job["kind"] == "gn"
        else "Preparing today’s briefing…",
        lang=lang,
    )
    result = {
        "schema_version": SCHEMA_VERSION,
        "v": document["v"],
        "date": job["date"],
        "kind": job["kind"],
        "revision": app.preview_revision(checkpoint, job),
        "image_revision": image_rev,
        "resolved": len(outcomes),
        "planned": len(plan),
        "lang": lang,
        "greeting": greeting,
        "opening": visible_text(document["opening"]),
        "closing": visible_text(document.get("closing", "")),
        "plan": plan_items,
        "changes": changes,
        "job": {"id": identifier, **status},
        "checkin": checkin,
    }
    if after < 0:
        result["sections"] = ready_sections
    return result


def _week_days(app, selected_date, kind, *, valid_dates=None, today=None):
    if kind not in KINDS:
        raise ValueError("Edition outside the seven-day window")
    if valid_dates is None:
        valid_dates = app.dates()
    if today is None:
        today = valid_dates[0] if valid_dates else app.today()
    days = []
    for day in reversed(valid_dates):
        days.append(
            {
                "date": day,
                "label": ui.day_text(day),
                "is_today": day == today,
                "selected": day == selected_date,
                "ready": native.source_path(app.runtime, day, kind).is_file(),
                "href": f"/{kind}" if day == today else f"/d/{day}/{kind}",
            }
        )
    return days


def edition_json(app, date, kind):
    """Structured JSON version of GET /api/edition/<date>/<kind>."""
    profile = app.profile()
    zone = profile.get("timezone")
    if not zone:
        raise ValueError("Initialize your profile timezone first")
    today = briefing_day(zone, app.now() if app.now else None)
    today_date = Date.fromisoformat(today)
    valid_dates = [(today_date - timedelta(days=i)).isoformat() for i in range(7)]
    if date not in valid_dates or kind not in KINDS:
        raise ValueError("Edition outside the seven-day window")
    source = native.source_path(app.runtime, date, kind)
    current_job = app.jobs.get(date + "." + kind)
    job_id = current_job["id"] if current_job else None
    job_status = app.status(job_id) if job_id else None
    confirmed = source.is_file()
    if confirmed and app.preflight and current_job and job_status["state"] != "ready":
        confirmed = False
    ready_profile = app.chat_settings()["defaultMode"] == "secretary"
    prepared_at = None
    prepared_time = None
    doc_payload = None
    if confirmed:
        document = native.parse(source.read_text(encoding="utf-8"))
        doc_payload = briefing_document_json(app, document, date, kind)
        prepared_dt = datetime.fromtimestamp(source.stat().st_mtime, ZoneInfo(zone))
        prepared_at = prepared_dt.isoformat(timespec="seconds")
        prepared_time = f"{prepared_dt:%H:%M}"
    state = "ready" if confirmed else (job_status["state"] if job_status else "missing")
    checkin = extract_checkin(job_id, job_status) if job_id else None
    result = {
        "schema_version": SCHEMA_VERSION,
        "date": date,
        "kind": kind,
        "today": today,
        "timezone": zone,
        "job": job_id,
        "regeneration_request": current_job.get("regeneration_request")
        if current_job
        else None,
        "state": state,
        "missing": not confirmed,
        "initialized": ready_profile,
        "can_generate": date == today and bool(app.chamber) and ready_profile,
        "can_regenerate": date == today and bool(app.chamber) and app.preflight,
        "prepared_at": prepared_at,
        "prepared_time": prepared_time,
        "week_days": _week_days(app, date, kind, valid_dates=valid_dates, today=today),
        "status": {"id": job_id, **job_status} if job_status else None,
        "checkin": checkin,
        "document": doc_payload,
    }
    if doc_payload is not None:
        result.update(
            {
                "v": doc_payload["v"],
                "lang": doc_payload["lang"],
                "hash": doc_payload["hash"],
                "greeting": doc_payload["greeting"],
                "opening": doc_payload["opening"],
                "closing": doc_payload["closing"],
                "sections": doc_payload["sections"],
            }
        )
    else:
        result.update(
            {
                "v": None,
                "lang": ui.current(),
                "hash": None,
                "greeting": ui.text(
                    "Your briefing awaits."
                    if date == today
                    else "No briefing was prepared for this day."
                ),
                "opening": ui.text(
                    "Generation is not connected. Ask your administrator to connect it."
                    if date == today and not app.chamber
                    else "Would you like your secretary to put it together?"
                    if date == today
                    else "Past briefings can’t be created afterwards. Your saved plans for this day are still in Schedule."
                ),
                "closing": "",
                "sections": [],
            }
        )
    return result


def offline_json(app, kind):
    """Account-scoped read-only offline JSON snapshot (no CSRF, no account controls)."""
    date = next((day for day in app.dates() if app.source(day, kind).is_file()), None)
    if date is None:
        raise ValueError("No saved edition")
    job = app.jobs.get(date + "." + kind)
    if app.preflight and job and app.status(job["id"])["state"] != "ready":
        return None
    source = app.source(date, kind)
    saved = datetime.fromtimestamp(source.stat().st_mtime, ZoneInfo(app.zone))
    document = native.parse(source.read_text(encoding="utf-8"))
    payload = briefing_document_json(app, document, date, kind)
    return {
        **payload,
        "offline": True,
        "timezone": app.zone,
        "saved_at": saved.isoformat(timespec="seconds"),
        "saved_time": f"{saved:%H:%M}",
        "saved_date": saved.date().isoformat(),
        "saved_day_label": ui.day_text(saved.date().isoformat()),
        "appearance": site_colors.current(),
    }


def _schedule_date_labels(day_iso):
    value = Date.fromisoformat(day_iso)
    zh = ui.current() == "zh-CN"
    wd = WEEKDAY_SHORT[ui.current()][value.weekday()]
    return {
        "day": str(value.day),
        "weekday": wd,
        "month": f"{value.year}年{value.month}月" if zh else value.strftime("%B %Y"),
        "short": f"{value.month}月{value.day}日" if zh else f"{value:%b} {value.day}",
        "dated": f"{value.year}年{value.month}月{value.day}日"
        if zh
        else f"{value:%b} {value.day}, {value.year}",
        "full": (
            f"{value.month}月{value.day}日星期" + "一二三四五六日"[value.weekday()]
            if zh
            else value.strftime("%A, %B ") + str(value.day)
        ),
        "weekday_date": (
            f"{value.month}月{value.day}日周" + "一二三四五六日"[value.weekday()]
            if zh
            else f"{value:%a}, {value:%b} {value.day}"
        ),
    }


def _schedule_range_label(first, last):
    same_year = first[:4] == last[:4]
    first_labels = _schedule_date_labels(first)
    last_labels = _schedule_date_labels(last)
    start_str = first_labels["short" if same_year else "dated"]
    if first[:7] == last[:7]:
        end_str = (
            f"{Date.fromisoformat(last).day}日"
            if ui.current() == "zh-CN"
            else str(Date.fromisoformat(last).day)
        )
    else:
        end_str = last_labels["short" if same_year else "dated"]
    return f"{start_str}–{end_str}"


def _schedule_event_json(
    event, day_iso, zone, now, day_items, *, tz=None, local=None, today_iso=None
):
    tz = tz or ZoneInfo(zone)
    if event.get("draft"):
        return (
            "",
            {
                "id": event["id"],
                "title": event["title"],
                "unknown_time": True,
                "all_day": False,
                "tbc": True,
                "start": "",
                "start_label": ui.text("TBC"),
                "end": "",
                "end_label": "",
                "starts_at": None,
                "ends_at": None,
                "continues": False,
                "state": "tbc",
                "overlaps": [],
                "place": event.get("location") or "",
                "notes": event.get("detail") or "",
                "source": "draft",
                "timezone": event.get("timezone") or zone,
            },
        )
    begins, ends = (point.astimezone(tz) for point in endpoints(event, tz))
    local = local or now.astimezone(tz)
    all_day = bool(event["all_day"])
    continues = (not all_day) and begins.date().isoformat() != day_iso
    if all_day:
        start, start_label, end, end_label, state, span, sort_key = (
            "",
            ui.text("All day"),
            "",
            "",
            "all-day",
            None,
            "",
        )
        starts_at, ends_at = None, None
    else:
        span = (begins.astimezone(UTC), ends.astimezone(UTC))
        sort_key = span[0].isoformat() if not continues else ""
        starts_at = begins.isoformat(timespec="seconds")
        ends_at = ends.isoformat(timespec="seconds")
        start = begins.strftime("%H:%M") if not continues else ""
        start_label = start if not continues else ui.text("Continues")
        end = ends.strftime("%H:%M")
        end_label = (
            end
            if ends.date().isoformat() == day_iso
            else ui.text(
                "{date} at {time}",
                date=ends.date().isoformat(),
                time=end,
            )
        )
        today_str = today_iso if today_iso is not None else briefing_day(zone, now)
        state = (
            ""
            if day_iso not in (local.date().isoformat(), today_str)
            else "past"
            if span[1] <= now
            else "now"
            if span[0] <= now
            else "next"
        )
    overlaps = []
    if span:
        for other in day_items:
            if (
                other["id"] != event["id"]
                and other["span"]
                and other["span"][0] < span[1]
                and span[0] < other["span"][1]
            ):
                overlaps.append(other["title"])
    return (
        sort_key,
        {
            "id": event["id"],
            "title": event["subject"],
            "unknown_time": False,
            "all_day": all_day,
            "tbc": False,
            "start": start,
            "start_label": start_label,
            "end": end,
            "end_label": end_label,
            "starts_at": starts_at,
            "ends_at": ends_at,
            "continues": continues,
            "state": state,
            "overlaps": overlaps,
            "place": event.get("location") or event.get("online") or "",
            "notes": clean_preparation(event.get("notes") or ""),
            "source": event.get("source") or "custom",
            "timezone": zone,
        },
    )


def _schedule_task_json(task, day_iso):
    kind = schedule_web.checklist_kind(task)
    icon_kind, icon_hint = schedule_web.task_kind(task)
    state = schedule_web.task_state(task)
    due_str = ""
    if task.get("due_date") and not (
        task.get("marker") == "due" and not task.get("due_at")
    ):
        due_str = ui.text(
            "Soft target: {date}" if task.get("due_soft") else "Due: {date}",
            date=ui.human_dates(task.get("due_at") or task["due_date"], day_iso),
        )
    tod = task.get("time_of_day") or ""
    tod_label = (
        ui.text(schedule_web.PART_LABELS[tod])
        if tod in schedule_web.PART_LABELS
        else tod
    )
    morning_before = (task.get("when") or {}).get("morning_before")
    task_tz = task.get("timezone") or None
    trigger_label = (
        ui.text(
            "Reminder trigger: you start the morning briefing before {time} ({zone})",
            time=morning_before,
            zone=task_tz or "",
        )
        if morning_before
        else ""
    )
    return {
        "id": task["id"],
        "task_id": task.get("task_id"),
        "revision": task.get("revision"),
        "title": task["text"],
        "status": state,
        "done": bool(task["done"]),
        "tickable": bool(task.get("tickable")),
        "kind": kind,
        "icon": icon_kind,
        "icon_hint": ui.text(icon_hint),
        "category": task.get("category"),
        "section": task["section"],
        "optional": task["section"] == "nice-to-do",
        "project": task.get("project") or "",
        "cadence": schedule_web.cadence(task.get("rhythm")),
        "time_of_day": tod,
        "time_label": tod_label,
        "timezone": task_tz,
        "when": {"morning_before": morning_before} if morning_before else None,
        "trigger_label": trigger_label,
        "due_date": task.get("due_date"),
        "due_at": task.get("due_at"),
        "due_soft": bool(task.get("due_soft")),
        "due_label": due_str,
        "marker": task.get("marker"),
        "closed": bool(task.get("closed")),
        "detail": task.get("detail") or "",
        "report_detail": task.get("report_detail") or "",
    }


def schedule_json(app, offset, mode="week"):
    """Structured JSON version of GET /api/schedule (Week & Day views)."""
    profile = app.profile()
    zone = profile.get("timezone")
    if not zone:
        return {
            "schema_version": SCHEMA_VERSION,
            "ready": False,
            "mode": mode,
            "offset": offset,
            "week": 0,
            "today": None,
            "start": None,
            "end": None,
            "timezone": None,
            "theme": clock_theme(None, app.now() if app.now else None)["theme"],
            "checked": None,
            "revision": None,
            "days": [],
            "warnings": [],
            "calendar_error": False,
            "unlisted_holidays": [],
            "totals": {"events": 0, "tasks": 0, "done": 0},
        }
    now = app.now() if app.now else datetime.now(UTC)
    data = (schedule_web.saved_day if mode == "day" else schedule_web.saved_week)(
        app.runtime,
        zone,
        now,
        offset,
        holiday_countries=profile.get("holiday_countries"),
    )
    tz = ZoneInfo(zone)
    local = now.astimezone(tz)
    checked = local.strftime("%H:%M")
    days_out = []
    states_for_rev = []
    for day in data["days"]:
        day_iso = day["date"]
        # Precompute spans for overlap detection.
        spans = []
        for ev in day["events"]:
            if ev.get("draft") or ev.get("all_day"):
                spans.append(
                    {
                        "id": ev["id"],
                        "title": ev.get("title") or ev.get("subject"),
                        "span": None,
                    }
                )
            else:
                b, e = (p.astimezone(tz) for p in endpoints(ev, tz))
                spans.append(
                    {
                        "id": ev["id"],
                        "title": ev["subject"],
                        "span": (b.astimezone(UTC), e.astimezone(UTC)),
                    }
                )
        event_pairs = [
            _schedule_event_json(
                ev,
                day_iso,
                zone,
                now,
                spans,
                tz=tz,
                local=local,
                today_iso=data["today"],
            )
            for ev in day["events"]
        ]
        if mode == "day":
            event_pairs.sort(key=lambda pair: pair[0])
            events_out = [item for _, item in event_pairs]
            states_for_rev = [item["state"] for item in events_out]
        else:
            events_out = [item for _, item in event_pairs]
        day_tasks = list(day["tasks"])
        if mode == "day":
            day_tasks.sort(
                key=lambda task: schedule_web.checklist_order(
                    (task, schedule_web.checklist_kind(task))
                )
            )
        tasks_out = [_schedule_task_json(task, day_iso) for task in day_tasks]
        days_out.append(
            {
                "date": day_iso,
                "is_today": day_iso == data["today"],
                "is_past": day_iso < data["today"],
                "is_future": day_iso > data["today"],
                "labels": _schedule_date_labels(day_iso),
                "plan_error": day["plan_error"],
                "holidays": [dict(h) for h in day["holidays"]],
                "events": events_out,
                "tasks": tasks_out,
            }
        )
    revision = hashlib.sha256(
        json.dumps([data, ui.current(), mode, states_for_rev], sort_keys=True).encode()
    ).hexdigest()
    first_iso = data["days"][0]["date"]
    last_iso = data["days"][-1]["date"]
    if mode == "day":
        heading = _schedule_date_labels(first_iso)["full"]
        relative = {
            -1: ui.text("Yesterday"),
            0: ui.text("Today"),
            1: ui.text("Tomorrow"),
        }.get(offset) or ui.text(
            "In {count} days" if offset > 0 else "{count} days ago", count=abs(offset)
        )
        min_off, max_off = -schedule_web.DAY_RANGE, schedule_web.DAY_RANGE
    else:
        heading = _schedule_date_labels(first_iso)["month"]
        rel_key = {0: "This week", -1: "Last week", 1: "Next week"}.get(
            offset, "{count} weeks earlier" if offset < 0 else "{count} weeks ahead"
        )
        relative = ui.text(rel_key, count=abs(offset))
        min_off, max_off = -3, 3
    total_events = len({ev["id"] for d in data["days"] for ev in d["events"]})
    total_tasks = sum(len(d["tasks"]) for d in data["days"])
    total_done = sum(1 for d in data["days"] for t in d["tasks"] if t["done"])
    return {
        "schema_version": SCHEMA_VERSION,
        "ready": True,
        "mode": mode,
        "offset": offset,
        "week": data.get("week", offset),
        "today": data["today"],
        "start": first_iso,
        "end": last_iso,
        "timezone": zone,
        "theme": clock_theme(zone, now)["theme"],
        "checked": checked,
        "revision": revision,
        "heading": heading,
        "range_label": _schedule_range_label(first_iso, last_iso),
        "relative_label": relative,
        "navigation": {
            "prev_offset": offset - 1 if offset > min_off else None,
            "next_offset": offset + 1 if offset < max_off else None,
            "min_offset": min_off,
            "max_offset": max_off,
        },
        "warnings": [ui.text(w) for w in data["warnings"]],
        "calendar_error": bool(data.get("calendar_error")),
        "unlisted_holidays": [
            {"year": year, "regions": names}
            for year, names in data["unlisted_holidays"]
        ],
        "totals": {
            "events": total_events,
            "tasks": total_tasks,
            "done": total_done,
        },
        "days": days_out,
    }


def _letter_summary_entry(week, number, latest, today):
    en_name = letters_web.week_name(week, today, "en")
    zh_name = letters_web.week_name(week, today, "zh-CN")
    en_range = letters_web.week_range(week, "en")
    zh_range = letters_web.week_range(week, "zh-CN")
    lang = ui.current()
    return {
        "week": week,
        "number": number,
        "latest": latest,
        "name": zh_name if lang == "zh-CN" else en_name,
        "names": {"en": en_name, "zh-CN": zh_name},
        "range": zh_range if lang == "zh-CN" else en_range,
        "ranges": {"en": en_range, "zh-CN": zh_range},
    }


def _serialize_letter(letter, number, today, signature):
    finished_count, habit_count, idea_count = letter_records.counts(letter)
    finished = [
        {
            "project": project,
            "label": project if project else ui.text("Other tasks"),
            "items": [{"title": title, "count": cnt} for title, cnt in items],
        }
        for project, items in letter["finished"]
    ]
    habits = [
        {"title": title, "times": times, "streak_weeks": run}
        for title, times, run in letter["habits"]
    ]
    upcoming = letter["next"]
    next_items = []
    for day, clock, title in upcoming["events"]:
        if re.match(r"^\s*(?:cancel(?:l)?ed\s*:|已取消\s*[:：])", title, re.IGNORECASE):
            continue
        d = Date.fromisoformat(day)
        next_items.append(
            {
                "date": day,
                "weekday": WEEKDAY_SHORT[ui.current()][d.weekday()],
                "day": d.day,
                "day_text": ui.day_text(day),
                "kind": "event",
                "time": clock or None,
                "time_label": ui.text("TBC")
                if clock is None
                else ui.text("All day")
                if not clock
                else clock,
                "all_day": clock == "",
                "tbc": clock is None,
                "title": title,
            }
        )
    for day, title in upcoming["deadlines"]:
        d = Date.fromisoformat(day)
        next_items.append(
            {
                "date": day,
                "weekday": WEEKDAY_SHORT[ui.current()][d.weekday()],
                "day": d.day,
                "day_text": ui.day_text(day),
                "kind": "deadline",
                "time": None,
                "time_label": ui.text("Due"),
                "all_day": False,
                "tbc": False,
                "title": title,
            }
        )
    next_items.sort(key=lambda item: item["date"])
    summary = _letter_summary_entry(letter["week"], number, False, today)
    return {
        "week": letter["week"],
        "number": number,
        "lang": letter["lang"],
        "name": summary["name"],
        "names": summary["names"],
        "range": summary["range"],
        "ranges": summary["ranges"],
        "opening": letter["opening"],
        "signoff": letter["signoff"],
        "signature": signature,
        "counts": {
            "finished": finished_count,
            "habits": habit_count,
            "ideas": idea_count,
        },
        "finished": finished,
        "habits": habits,
        "ideas": list(letter["ideas"]),
        "next": {
            "complete": bool(upcoming["complete"]),
            "planned": upcoming["planned"],
            "items": next_items,
        },
    }


def letters_json(app, week=None):
    """Structured JSON for GET /api/letters and GET /api/letters/<week>."""
    profile = app.profile()
    zone = profile.get("timezone")
    now = app.now() if app.now else datetime.now(UTC)
    today = briefing_day(zone or "UTC", now)
    theme = clock_theme(zone, now)["theme"]
    try:
        letter_records.catch_up(app.runtime, today, ui.current())
    except (ValueError, OSError, KeyError, sqlite3.Error):
        pass
    saved = letter_records.weeks(app.runtime)
    selected = week or (saved[0] if saved else None)
    if selected and selected not in saved:
        raise ValueError("No letter for that week")
    avatar = app.avatar_sources().get(app.avatar()) or {}
    sec_name = normalize_secretary_name(profile.get("secretary_name", ""))
    signature = {
        "name": sec_name,
        "portrait": avatar.get("profile") or avatar.get(avatar_variant(theme)) or "",
    }
    weeks_list = [
        _letter_summary_entry(each, len(saved) - idx, idx == 0, today)
        for idx, each in enumerate(saved)
    ]
    letter_obj = (
        _serialize_letter(
            letter_records.load(app.runtime, selected),
            len(saved) - saved.index(selected),
            today,
            signature,
        )
        if selected
        else None
    )
    return {
        "schema_version": SCHEMA_VERSION,
        "enabled": letter_records.enabled(app.runtime),
        "today": today,
        "timezone": zone,
        "theme": theme,
        "latest_week": saved[0] if saved else None,
        "signature": signature,
        "weeks": weeks_list,
        "letter": letter_obj,
    }


def _say_text(fields, template):
    name = about_me.saved_name(fields)
    return ui.text(template, name=name) if name else ui.text(about_me.UNNAMED[template])


def _extras_json(runtime, fields):
    on = {
        key: fields.get(key, "").casefold() == "true"
        for key in ("anime_updates", "game_sales", "stock_report")
    }
    on["weekly_letter"] = letter_records.enabled(runtime)

    anime_info = {
        "enabled": on["anime_updates"],
        "configured": False,
        "source": None,
        "source_label": None,
        "has_account": False,
        "titles_count": 0,
        "details": [],
    }
    try:
        chosen = anime.settings(runtime)
        listed = bool(chosen["account"])
        shows = len(chosen["titles"])
        if listed or shows:
            detail_line = (
                ui.text(
                    "Your watching list and 1 more show"
                    if shows == 1
                    else "Your watching list and {count} more shows",
                    count=shows,
                )
                if listed and shows
                else ui.text("Your watching list")
                if listed
                else ui.text("1 show" if shows == 1 else "{count} shows", count=shows)
            )
            anime_info.update(
                {
                    "configured": True,
                    "source": chosen["source"],
                    "source_label": about_me.SOURCES[chosen["source"]],
                    "has_account": listed,
                    "titles_count": shows,
                    "details": [about_me.SOURCES[chosen["source"]], detail_line],
                }
            )
    except anime.AnimeError:
        pass

    games_info = {
        "enabled": on["game_sales"],
        "configured": False,
        "country": None,
        "threshold": None,
        "has_account": False,
        "titles_count": 0,
        "details": [],
    }
    try:
        chosen = games.settings(runtime)
        listed = bool(chosen["account"])
        titles = len(chosen["titles"])
        if listed or titles:
            detail_line = (
                ui.text(
                    "Your wishlist and 1 more game"
                    if titles == 1
                    else "Your wishlist and {count} more games",
                    count=titles,
                )
                if listed and titles
                else ui.text("Your wishlist")
                if listed
                else ui.text("1 game" if titles == 1 else "{count} games", count=titles)
            )
            games_info.update(
                {
                    "configured": True,
                    "country": chosen["country"],
                    "threshold": chosen["threshold"],
                    "has_account": listed,
                    "titles_count": titles,
                    "details": [
                        ui.text("{region} store", region=chosen["country"]),
                        ui.text("{percent}% off or more", percent=chosen["threshold"]),
                        detail_line,
                    ],
                }
            )
    except games.GameError:
        pass

    stocks_info = {
        "enabled": on["stock_report"],
        "configured": False,
        "shown_limit": about_me.SHOWN_HOLDINGS,
        "holdings": [],
    }
    try:
        held = stocks.holdings(fields.get("stock_holdings", ""))
        names = stocks.saved_names(runtime)
        holdings_list = []
        for sym, (shares, cost, _) in held.items():
            currency = "USD" if sym.startswith("us") else "CNY"
            holdings_list.append(
                {
                    "symbol": sym,
                    "code": sym[2:],
                    "name": names.get(sym) or "",
                    "shares": shares,
                    "cost": cost,
                    "currency": currency,
                    "currency_symbol": "$" if currency == "USD" else "¥",
                }
            )
        stocks_info.update({"configured": True, "holdings": holdings_list})
    except stocks.StockError:
        pass

    letter_info = {
        "enabled": on["weekly_letter"],
        "configured": True,
        "details": [ui.text("Written with Sunday’s evening briefing")],
    }
    return {
        "anime_updates": anime_info,
        "game_sales": games_info,
        "stock_report": stocks_info,
        "weekly_letter": letter_info,
    }


def about_me_json(app):
    """Structured JSON for GET /api/about-me matching POST /api/about-me contracts."""
    fields = app.profile()
    ready = (app.runtime / "profile.md").is_file()
    zone = fields.get("timezone")
    now = app.now() if app.now else datetime.now(UTC)
    theme = clock_theme(zone, now)["theme"]
    sec_name = about_me.saved_name(fields)
    user_name = about_me.saved_name(fields, "user_name")
    picture = about_me.portrait(app)
    if not ready:
        greeting = ui.text(
            "Hi! I don’t know much about you yet. Once we finish setting up in chat, what I remember will show up here."
        )
    elif user_name:
        greeting = ui.text(
            "Hi {user}! You can edit these details here, or just tell me what’s changed.",
            user=user_name,
        )
    else:
        greeting = ui.text(
            "Hi! You can edit these details here, or just tell me what’s changed."
        )

    # Birthday
    raw_bday = fields.get("birthday", "")
    try:
        known_bday = celebrations.birthday(raw_bday)
    except ValueError:
        known_bday = ""
    if known_bday:
        month, day_num = map(int, known_bday.split("-"))
        bday_label = (
            f"{month}月{day_num}日"
            if ui.current() == "zh-CN"
            else f"{Date(2000, month, 1):%B} {day_num}"
        )
    else:
        bday_label = raw_bday

    # Gender
    raw_gender = fields.get("gender", "")
    person_icon = raw_gender if raw_gender in ("woman", "man") else "neutral"
    gender_options = [
        {"value": code, "label": ui.text(lbl)} for code, lbl in GENDERS.items()
    ]

    # News countries
    news_codes = [
        fields.get("news_country", ""),
        *re.split(r"[\s,;]+", fields.get("news_additional_countries", "")),
    ]
    news_codes = list(
        dict.fromkeys(
            code.upper() for code in news_codes if re.fullmatch(r"[A-Za-z]{2}", code)
        )
    )

    # Holiday regions
    saved_holidays = fields.get("holiday_countries", "")
    try:
        holiday_codes = public_holidays.regions(saved_holidays)
    except ValueError:
        holiday_codes, saved_holidays = [], ""
    holiday_labels = [
        public_holidays.choice(code, ui.current()) for code in holiday_codes
    ]

    # Memory & projects
    mem_data = memories.load(app.runtime)
    today = briefing_day(zone or "UTC", now)
    todos = about_me.open_todos(app.runtime) if mem_data["projects"] else Counter()
    memory_parts = [
        {
            "field": "memory:" + part,
            "key": part,
            "label": ui.text(lbl),
            "value": mem_data["note"][part],
        }
        for part, lbl in about_me.PARTS.items()
    ]
    memory_projects = [
        {
            "field": "project:" + entry["name"],
            "name": entry["name"],
            "note": entry["note"],
            "updated": entry.get("updated"),
            "updated_label": ui.text(
                "Updated {date}",
                date=ui.day_text(entry["updated"], reference=today),
            )
            if entry.get("updated")
            else "",
            "open_todos": todos[memories.key(entry["name"])],
        }
        for entry in mem_data["projects"]
    ]

    extras_data = _extras_json(app.runtime, fields)
    calendar_linked = bool(calendar_config(app.runtime).get("ics_url"))

    # Editable field definitions matching POST /api/about-me
    field_defs = []
    section_map = {
        "secretary_name": "names",
        "user_name": "names",
        "work_days": "day",
        "work_hours": "day",
        "sleep_time": "day",
        "secretary_tone": "talk",
        "special_needs": "talk",
        "occupations": "work",
        "expertise_fields": "work",
        "industry": "work",
        "project_scope": "work",
        "knowledge_area": "work",
    }
    for key, (lbl, limit) in about_me.TEXT.items():
        field_defs.append(
            {
                "field": key,
                "section": section_map[key],
                "label": _say_text(fields, lbl)
                if lbl in about_me.UNNAMED
                else ui.text(lbl),
                "kind": "text",
                "editable": ready,
                "max_length": limit,
                "value": fields.get(key, ""),
                "requires_revision": False,
                "chat_starter": None,
            }
        )
    field_defs.extend(
        [
            {
                "field": "birthday",
                "section": "names",
                "label": ui.text("Birthday"),
                "kind": "birthday",
                "editable": ready,
                "max_length": None,
                "value": known_bday,
                "requires_revision": False,
                "chat_starter": None,
            },
            {
                "field": "gender",
                "section": "names",
                "label": ui.text("Gender"),
                "kind": "gender",
                "editable": ready,
                "max_length": None,
                "value": raw_gender,
                "requires_revision": False,
                "chat_starter": None,
            },
            {
                "field": "city",
                "section": "day",
                "label": ui.text("City"),
                "kind": "chat_only",
                "editable": False,
                "max_length": None,
                "value": fields.get("city", ""),
                "requires_revision": False,
                "chat_starter": "I’d like to change my location.",
            },
            {
                "field": "timezone",
                "section": "day",
                "label": ui.text("Time zone"),
                "kind": "chat_only",
                "editable": False,
                "max_length": None,
                "value": fields.get("timezone", ""),
                "requires_revision": False,
                "chat_starter": "I’d like to change my location.",
            },
            {
                "field": "memory",
                "section": "memory",
                "label": ui.text("Remember things about me"),
                "kind": "switch",
                "editable": ready,
                "max_length": None,
                "value": "true" if mem_data["enabled"] else "false",
                "requires_revision": True,
                "chat_starter": None,
            },
        ]
    )
    for part in memory_parts:
        field_defs.append(
            {
                "field": part["field"],
                "section": "memory",
                "label": part["label"],
                "kind": "multiline",
                "editable": ready,
                "max_length": memories.LENGTH,
                "value": part["value"],
                "requires_revision": True,
                "chat_starter": None,
            }
        )
    for proj in memory_projects:
        field_defs.append(
            {
                "field": proj["field"],
                "section": "memory",
                "label": ui.text("Project: {name}", name=proj["name"]),
                "kind": "multiline",
                "editable": ready,
                "max_length": memories.PROJECT,
                "value": proj["note"],
                "requires_revision": True,
                "forgettable": True,
                "chat_starter": None,
            }
        )
    for key, lbl, starter in (
        ("anime_updates", "New episodes", "I’d like to change my new-episode updates."),
        ("game_sales", "Game sales", "I’d like to change my game-sale updates."),
        ("stock_report", "Stocks", "I’d like to update my stocks."),
        ("weekly_letter", "Weekly letter", None),
    ):
        field_defs.append(
            {
                "field": key,
                "section": "extras",
                "label": ui.text(lbl),
                "kind": "switch",
                "editable": ready and extras_data[key]["configured"],
                "max_length": None,
                "value": "true" if extras_data[key]["enabled"] else "false",
                "requires_revision": False,
                "chat_starter": starter,
            }
        )
    field_defs.append(
        {
            "field": "holiday_countries",
            "section": "calendar",
            "label": ui.text("Public holidays"),
            "kind": "holidays",
            "editable": ready,
            "max_length": None,
            "value": ", ".join(holiday_codes),
            "requires_revision": False,
            "chat_starter": None,
        }
    )

    return {
        "schema_version": SCHEMA_VERSION,
        "ready": ready,
        "readonly": not ready,
        "theme": theme,
        "secretary": {
            "name": sec_name,
            "portrait": picture,
            "user_name": user_name,
            "heading": _say_text(fields, "{name}’s notes about you"),
            "greeting": greeting,
        },
        "profile": {
            "secretary_name": fields.get("secretary_name", ""),
            "user_name": fields.get("user_name", ""),
            "birthday": {
                "value": known_bday,
                "label": bday_label,
                "raw": raw_bday,
            },
            "gender": {
                "value": raw_gender,
                "label": ui.text(GENDERS[raw_gender]) if raw_gender in GENDERS else "",
                "person_icon": person_icon,
                "options": gender_options,
            },
            "city": fields.get("city", ""),
            "timezone": fields.get("timezone", ""),
            "work_days": fields.get("work_days", ""),
            "work_hours": fields.get("work_hours", ""),
            "sleep_time": fields.get("sleep_time", ""),
            "secretary_tone": fields.get("secretary_tone", ""),
            "special_needs": fields.get("special_needs", ""),
            "occupations": fields.get("occupations", ""),
            "expertise_fields": fields.get("expertise_fields", ""),
            "industry": fields.get("industry", ""),
            "project_scope": fields.get("project_scope", ""),
            "knowledge_area": fields.get("knowledge_area", ""),
        },
        "memory": {
            "enabled": bool(mem_data["enabled"]),
            "revision": mem_data["revision"],
            "max_note_length": memories.LENGTH,
            "max_project_length": memories.PROJECT,
            "parts": memory_parts,
            "projects": memory_projects,
        },
        "news": {
            "countries": news_codes,
        },
        "extras": extras_data,
        "calendar": {
            "linked": calendar_linked,
            "holiday_countries": {
                "codes": holiday_codes,
                "raw": saved_holidays,
                "declined": bool(saved_holidays and not holiday_codes),
                "labels": holiday_labels,
            },
            "holiday_regions": about_me.holiday_regions(),
        },
        "fields": field_defs,
    }


def _release_status(seen_version, seen_enabled, *, version=VERSION):
    info = release_info()
    latest = info.get("release")
    has_unseen = False
    if seen_enabled and latest:
        if not seen_version:
            has_unseen = True
        else:
            try:
                has_unseen = version_number(latest) > version_number(seen_version)
            except ValueError:
                has_unseen = seen_version != latest
    return {
        "version": version,
        "latest": latest,
        "seen": seen_version,
        "seen_enabled": seen_enabled,
        "has_unseen": has_unseen,
    }


def local_owner_tag(runtime):
    return hashlib.sha256(("offline-owner:local:" + str(runtime)).encode()).hexdigest()[
        :32
    ]


def bootstrap_json(app, page=None):
    """Unified app-shell bootstrap JSON replacing HTML dataset.config payloads."""
    if page is not None and page not in BOOTSTRAP_PAGES:
        raise ValueError("Invalid bootstrap page")
    profile = app.profile()
    chat_cfg = app.chat_settings()
    ready = chat_cfg["defaultMode"] == "secretary"
    zone = profile.get("timezone")
    now = app.now() if app.now else None
    clock = clock_theme(zone, now)
    today = None
    if zone:
        try:
            today = briefing_day(zone, now)
        except (ValueError, KeyError, Exception):
            zone, today = None, None
    valid_dates = (
        [(Date.fromisoformat(today) - timedelta(days=i)).isoformat() for i in range(7)]
        if today
        else []
    )
    model_id = site_models.current()
    schemes = site_colors.current()
    appearance_options = {
        group: [
            {"code": code, "label": label, "localized_label": ui.text(label)}
            for code, label in choices.items()
        ]
        for group, choices in site_colors.OPTIONS.items()
    }
    raw_gender = profile.get("gender", "")
    person_icon = raw_gender if raw_gender in ("woman", "man") else "neutral"

    editions_state = {}
    if today:
        tz = ZoneInfo(zone)
        for kind in KINDS:
            source = native.source_path(app.runtime, today, kind)
            with app.lock:
                raw_job = app.jobs.get(today + "." + kind)
                job = dict(raw_job) if raw_job else None
            job_id = job["id"] if job else None
            saved_job_state = job.get("state") if job else None
            has_source = source.is_file()
            confirmed = has_source and not (
                app.preflight and job and saved_job_state != "complete"
            )
            prepared_time = None
            if confirmed:
                prepared_dt = datetime.fromtimestamp(source.stat().st_mtime, tz)
                prepared_time = f"{prepared_dt:%H:%M}"
            editions_state[kind] = {
                "date": today,
                "kind": kind,
                "state": "ready" if confirmed else (saved_job_state or "missing"),
                "missing": not confirmed,
                "job": job_id,
                "job_state": saved_job_state,
                "regeneration_request": job.get("regeneration_request")
                if job
                else None,
                "can_generate": bool(app.chamber) and ready,
                "can_regenerate": bool(app.chamber) and app.preflight,
                "prepared_time": prepared_time,
            }

    page_context = None
    if page in ("gm", "gn"):
        page_context = {
            "kind": page,
            "edition": editions_state.get(page),
            "week_days": _week_days(
                app, today, page, valid_dates=valid_dates, today=today
            )
            if today
            else [],
        }
    elif page == "schedule":
        page_context = {"ready": bool(zone), "today": today, "default_mode": "week"}
    elif page == "about-me":
        page_context = {
            "ready": (app.runtime / "profile.md").is_file(),
            "readonly": not (app.runtime / "profile.md").is_file(),
        }
    elif page == "letters":
        saved_weeks = letter_records.weeks(app.runtime)
        page_context = {
            "enabled": letter_records.enabled(app.runtime),
            "latest_week": saved_weeks[0] if saved_weeks else None,
        }
    elif page in ("chat", "initialize"):
        page_context = {
            "default_mode": "initialize"
            if page == "initialize"
            else chat_cfg["defaultMode"],
            "connected": bool(app.chamber),
        }

    return {
        "schema_version": SCHEMA_VERSION,
        "page": page,
        "csrf": app.csrf,
        "workspace_scope": hashlib.sha256(
            ("chat-workspace:" + app.csrf).encode()
        ).hexdigest(),
        "language": ui.current(),
        "languages": [
            {"code": "en", "label": "English"},
            {"code": "zh-CN", "label": "简体中文"},
        ],
        "appearance": {
            **schemes,
            "defaults": dict(site_colors.DEFAULT),
            "options": appearance_options,
        },
        "initialized": ready,
        "default_mode": chat_cfg["defaultMode"],
        "connected": bool(app.chamber),
        "max_upload_bytes": MAX_UPLOAD_BYTES,
        "max_avatar_bytes": MAX_AVATAR_BYTES,
        "today": today,
        "timezone": zone,
        "location": app.location_settings(),
        "secretary": {
            "name": chat_cfg.get("secretary_name"),
            "tone": profile.get("secretary_tone", ""),
            "gender": raw_gender,
            "person_icon": person_icon,
            "avatar": chat_cfg["avatar"],
            "avatars": chat_cfg["avatars"],
            "theme": clock["theme"],
            "scene": "night" if clock["theme"] == "gn" else "day",
        },
        "model": {"id": model_id, **site_models.MODELS[model_id]},
        "release": _release_status(app.release_seen(), True),
        "gen_icons": {
            name: app.resources.urls[f"icons/gen-{name}.png"] for name in GEN_ICON_NAMES
        },
        "briefings": {
            "today": today,
            "editions": editions_state,
        },
        "owner": {
            "authenticated": True,
            "owner_tag": local_owner_tag(app.runtime),
            "username": None,
            "account_mode": "local",
        },
        "gateway": {
            "hosted": False,
            "hosts": [],
            "push": {"enabled": False, "public_key": None},
            "app_link_id": None,
            "can_change_password": False,
            "can_logout": False,
        },
        "page_context": page_context,
    }


def enrich_bootstrap_for_gateway(
    payload,
    *,
    session,
    owner_tag,
    hosts,
    vapid_public_key,
    app_link_id,
    release_seen,
    version=VERSION,
):
    """Apply gateway-owned session CSRF, owner metadata, push key, and release seen state."""
    csrf = session["csrf"]
    return {
        **payload,
        "csrf": csrf,
        "workspace_scope": hashlib.sha256(
            ("chat-workspace:" + csrf).encode()
        ).hexdigest(),
        "release": _release_status(
            release_seen, bool(session.get("user_id")), version=version
        ),
        "owner": {
            "authenticated": bool(session.get("user_id")),
            "owner_tag": owner_tag,
            "username": session.get("name"),
            "account_mode": "hosted",
        },
        "gateway": {
            "hosted": True,
            "hosts": ["https://" + h for h in hosts],
            "push": {
                "enabled": bool(vapid_public_key),
                "public_key": vapid_public_key,
            },
            "app_link_id": app_link_id,
            "can_change_password": True,
            "can_logout": True,
        },
    }
